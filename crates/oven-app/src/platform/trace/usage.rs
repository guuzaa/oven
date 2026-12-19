use super::{TRACE_FORMAT_VERSION, TraceError, history, io, list_traces, trace_path};
use crate::AppError;
use oven_plugin::{Host, Request, Runtime};
use oven_proto::{AgentEvent, AgentEventEnvelope, TurnEvent};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};
use tokio::{
    fs::File,
    io::{AsyncBufReadExt, BufReader},
};

const DAY: u64 = 86_400_000;

// Disjoint age buckets keep the JS payload proportional to the number of models.
type Totals = BTreeMap<String, [Bucket; 4]>;

#[derive(Default, Serialize)]
struct Bucket {
    input: u64,
    output: u64,
    cached: Option<u64>,
    missing_cache: bool,
}

async fn collect(path: &Path, now: u64, totals: &mut Totals) -> Result<(), TraceError> {
    let file = match File::open(path).await {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io(path, e)),
    };
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    let mut models = HashMap::new();
    let mut runs = HashMap::new();
    let mut run = 0;
    loop {
        line.clear();
        if reader
            .read_until(b'\n', &mut line)
            .await
            .map_err(|e| io(path, e))?
            == 0
        {
            break;
        }
        if let Some(header) = history::header(&line) {
            if header.version() > TRACE_FORMAT_VERSION {
                return Err(TraceError::NewerFormat {
                    path: path.into(),
                    version: header.version(),
                });
            }
            let next = runs.len() + 1;
            run = *runs.entry(header.id().to_owned()).or_insert(next);
            continue;
        }
        let Ok(event) = serde_json::from_slice::<AgentEventEnvelope>(&line) else {
            continue;
        };
        let key = (run, event.agent_id, event.turn_id);
        let usage = match event.event {
            AgentEvent::Turn(
                TurnEvent::Context { model, .. }
                | TurnEvent::StepStarted {
                    model: Some(model), ..
                },
            ) => {
                models.insert(key, model);
                continue;
            }
            AgentEvent::Usage { usage }
            | AgentEvent::Turn(TurnEvent::StepRejected {
                usage: Some(usage), ..
            }) => usage,
            _ => continue,
        };
        let Some(age) = now.checked_sub(event.at) else {
            continue;
        };
        let bucket = [7, 30, 365].partition_point(|days| age > days * DAY);
        let model = models.get(&key).map_or("unknown", String::as_str);
        let counts = &mut totals.entry(model.to_owned()).or_default()[bucket];
        counts.input += u64::from(usage.input_tokens);
        counts.output += u64::from(usage.output_tokens);
        if let Some(cached) = usage.cache_read_tokens {
            *counts.cached.get_or_insert(0) += u64::from(cached);
        } else if usage.input_tokens > 0 {
            counts.missing_cache = true;
        }
    }
    Ok(())
}

pub(crate) async fn usage_context(dir: Option<&Path>, now: u64) -> Result<Value, AppError> {
    let dir = dir.ok_or_else(|| AppError::Runtime("No trace directory available".into()))?;
    let mut totals = Totals::new();
    for root in [dir, &dir.join("runs")] {
        for file in list_traces(root).await? {
            collect(&trace_path(root, &file.id), now, &mut totals).await?;
        }
    }
    Ok(json!({"usage": totals}))
}

struct NoHost;

#[async_trait::async_trait]
impl Host for NoHost {
    async fn request(&self, _: Request) -> oven_plugin::Result<Value> {
        Err("Host requests unavailable in usage reports".into())
    }
}

/// Run the same bundled report from the CLI without opening a conversation.
pub async fn usage_report(period: &str) -> Result<String, AppError> {
    let ctx = usage_context(crate::dirs::traces_dir().as_deref(), oven_host::now_ms()).await?;
    render(ctx, period).await.map_err(AppError::Runtime)
}

async fn render(ctx: Value, period: &str) -> Result<String, String> {
    invoke(ctx, period).await?["content"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "Missing usage report".into())
}

#[derive(Deserialize, Default)]
pub struct UsageSummary {
    pub input: u64,
    pub output: u64,
    pub cached: Option<u64>,
    pub missing_cache: bool,
    pub rows: Vec<ModelUsage>,
}

#[derive(Deserialize)]
pub struct ModelUsage {
    pub model: String,
    pub sent: u64,
    pub received: u64,
    pub cached: Option<u64>,
    pub missing_cache: bool,
}

/// A single snapshot for the 7, 30, 365 day and all-time views, in that order.
pub async fn usage_summaries() -> Result<[UsageSummary; 4], AppError> {
    let mut ctx = usage_context(crate::dirs::traces_dir().as_deref(), oven_host::now_ms()).await?;
    ctx["structured"] = json!(true);
    let result = invoke(ctx, "").await.map_err(AppError::Runtime)?;
    serde_json::from_value(result).map_err(|e| AppError::Runtime(e.to_string()))
}

async fn invoke(ctx: Value, period: &str) -> Result<Value, String> {
    let source = oven_js::command_source("usage").ok_or("Missing usage command")?;
    let plugin = oven_js::JsRuntime
        .load(source.into(), Box::new(|_| {}))
        .await?;
    plugin
        .invoke("command:usage", ctx, json!(period), &NoHost)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use oven_llm::Usage;
    use oven_proto::{AgentError, AgentId, TurnId};
    use std::fs;

    #[tokio::test]
    async fn usage_counts_responses_by_model_across_retained_files() {
        let tmp = tempdir::TempDir::new("usage").unwrap();
        let dir = tmp.path();
        let now = 500 * DAY;
        let usage = Usage {
            input_tokens: 900,
            output_tokens: 100,
            ..Default::default()
        };
        let event = |agent, days, event| {
            serde_json::to_string(&AgentEventEnvelope {
                agent_id: AgentId(agent),
                turn_id: TurnId(1),
                at: now - days * DAY,
                elapsed_ms: 0,
                event,
            })
            .unwrap()
        };
        let context = |agent, model: &str| {
            event(
                agent,
                400,
                AgentEvent::Turn(TurnEvent::Context {
                    model: model.into(),
                    session_id: None,
                    parent: None,
                }),
            )
        };
        let response = |agent, days| {
            event(
                agent,
                days,
                AgentEvent::Usage {
                    usage: Usage {
                        cache_read_tokens: match agent {
                            1 => Some(600),
                            _ if days == 30 => Some(0),
                            _ => None,
                        },
                        ..usage
                    },
                },
            )
        };
        let switched = [
            context(1, "alpha"),
            response(1, 1),
            event(
                1,
                1,
                AgentEvent::Turn(TurnEvent::StepStarted {
                    index: 2,
                    model: Some("beta".into()),
                }),
            ),
            response(1, 1),
        ];
        let path = dir.join("session.jsonl");
        fs::write(&path, switched.join("\n")).unwrap();
        let switched = usage_context(Some(dir), now).await.unwrap();
        for model in ["alpha", "beta"] {
            assert_eq!(switched["usage"][model][0]["input"], 900);
        }
        let header = serde_json::to_string(&super::super::start(Some("session"))).unwrap();
        let lines = [
            header.clone(),
            context(1, "alpha"),
            context(2, "beta"),
            response(1, 365),
            response(2, 30),
            header,
            response(1, 7),
            event(
                1,
                7,
                AgentEvent::Turn(TurnEvent::Completed {
                    usage,
                    duration_ms: 0,
                }),
            ),
            event(
                2,
                1,
                AgentEvent::Turn(TurnEvent::StepRejected {
                    index: 1,
                    error: AgentError::from("rejected"),
                    stop_reason: None,
                    blocks: 0,
                    usage: Some(usage),
                    provider_ms: 0,
                }),
            ),
        ];
        fs::write(dir.join("session.jsonl"), lines.join("\n")).unwrap();
        fs::create_dir(dir.join("runs")).unwrap();
        fs::write(
            dir.join("runs/temp.jsonl"),
            [context(1, "beta"), response(1, 366)].join("\n"),
        )
        .unwrap();
        let ctx = usage_context(Some(dir), now).await.unwrap();
        for (period, count) in [("week", 2), ("month", 3), ("year", 4), ("all", 5), ("", 5)] {
            let report = render(ctx.clone(), period).await.unwrap();
            assert!(
                report.contains(&format!("Total  {count},000 tokens")),
                "{report}"
            );
            if period == "all" {
                assert!(report.contains("alpha  2,000 tokens  (1,800 in, 200 out) · 1,200 cached"));
                assert!(report.contains("beta  3,000 tokens  (2,700 in, 300 out) · ≥600 cached"));
            } else if period == "week" {
                assert!(report.contains("beta  1,000 tokens  (900 in, 100 out) · — cached"));
            }
        }
        let mut data = ctx.clone();
        data["structured"] = json!(true);
        let summaries: [UsageSummary; 4] =
            serde_json::from_value(invoke(data, "").await.unwrap()).unwrap();
        assert_eq!(summaries[3].rows[0].model, "beta");
        assert_eq!(
            summaries.each_ref().map(|s| s.cached),
            [Some(600), Some(600), Some(1200), Some(1800)]
        );
        assert!(summaries[3].missing_cache);
        let beta = |period: usize| {
            summaries[period]
                .rows
                .iter()
                .find(|r| r.model == "beta")
                .unwrap()
        };
        assert_eq!(beta(0).cached, None);
        assert_eq!(beta(1).cached, Some(0));
        assert_eq!(beta(3).cached, Some(600));
        assert!(beta(3).missing_cache);
        let alpha = summaries[3]
            .rows
            .iter()
            .find(|r| r.model == "alpha")
            .unwrap();
        assert_eq!(alpha.cached, Some(1200));
        assert!(!alpha.missing_cache);
        assert_eq!(
            summaries.map(|s| s.input + s.output),
            [2000, 3000, 4000, 5000]
        );
        assert!(render(ctx, "today").await.unwrap_err().contains("Usage:"));
    }
}
