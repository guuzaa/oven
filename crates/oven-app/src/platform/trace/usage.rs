use super::{TRACE_FORMAT_VERSION, TraceError, history, io, list_traces, trace_path};
use crate::AppError;
use oven_plugin::{Host, Request, Runtime};
use oven_proto::{AgentEvent, AgentEventEnvelope, TurnEvent};
use oven_store::{index, store_root};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};
use std::{
    fs::File,
    io::{BufRead, BufReader},
};

const DAY: u64 = 86_400_000;

// Disjoint age buckets keep the JS payload proportional to the number of models.
#[derive(Default)]
struct Totals {
    models: BTreeMap<String, [Bucket; 4]>,
    daily: BTreeMap<u64, u64>,
}

#[derive(Default, Serialize)]
struct Bucket {
    input: u64,
    output: u64,
    cached: Option<u64>,
    missing_cache: bool,
}

fn collect(
    path: &Path,
    mut emit: impl FnMut(u64, &str, oven_llm::Usage) -> Result<(), TraceError>,
) -> Result<(), TraceError> {
    let file = match File::open(path) {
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
            AgentEvent::Usage { usage, .. }
            | AgentEvent::Turn(TurnEvent::StepRejected {
                usage: Some(usage), ..
            }) => usage,
            _ => continue,
        };
        emit(
            event.at,
            models.get(&key).map_or("unknown", String::as_str),
            usage,
        )?;
    }
    Ok(())
}

impl Totals {
    fn add(&mut self, day: u64, model: String, usage: Bucket) {
        let bucket = [7, 30, 365].partition_point(|days| day >= *days);
        let counts = &mut self.models.entry(model).or_default()[bucket];
        let tokens = usage.input + usage.output;
        if tokens > 0 {
            *self.daily.entry(day).or_default() += tokens;
        }
        counts.input += usage.input;
        counts.output += usage.output;
        if let Some(cached) = usage.cached {
            *counts.cached.get_or_insert(0) += cached;
        }
        counts.missing_cache |= usage.missing_cache;
    }
}

fn indexed(dir: &Path, now: u64) -> oven_store::Result<Totals> {
    index::query(store_root(dir, "traces"), |tx| {
        let mut insert = tx.prepare("INSERT INTO usage_events VALUES(?1,?2,?3,?4,?5,?6)")?;
        for (kind, root) in [("usage", dir), ("temporary", &dir.join("runs"))] {
            index::refresh(tx, root, kind, |source, _, path, _| {
                collect(path, |at, model, u| {
                    insert
                        .execute((
                            source,
                            at as i64,
                            model,
                            u.input_tokens,
                            u.output_tokens,
                            u.cache_read_tokens,
                        ))
                        .map_err(|e| io(path, std::io::Error::other(e)))?;
                    Ok(())
                })
                .map_err(std::io::Error::other)?;
                Ok(())
            })?;
        }
        // Periods include an event exactly N days old. Never cache relative ages.
        let mut query = tx.prepare(
            "SELECT max(0,?1-at-1)/?2 AS day, model,sum(input),sum(output),
             sum(cached),max(cached IS NULL AND input>0)
             FROM usage_events WHERE at<=?1 GROUP BY day,model",
        )?;
        let mut rows = query.query([now as i64, DAY as i64])?;
        let mut totals = Totals::default();
        while let Some(r) = rows.next()? {
            totals.add(
                r.get::<_, i64>(0)? as u64,
                r.get(1)?,
                Bucket {
                    input: r.get::<_, i64>(2)? as u64,
                    output: r.get::<_, i64>(3)? as u64,
                    cached: r.get::<_, Option<i64>>(4)?.map(|v| v as u64),
                    missing_cache: r.get(5)?,
                },
            );
        }
        Ok(totals)
    })
}

async fn read_totals(dir: Option<&Path>, now: u64) -> Result<Totals, AppError> {
    let dir = dir.ok_or_else(|| AppError::Runtime("No trace directory available".into()))?;
    let root = dir.to_owned();
    match oven_store::blocking(move || indexed(&root, now)).await {
        Ok(totals) => return Ok(totals),
        Err(error) => tracing::warn!(%error,"reading usage without the index"),
    }
    let mut paths = Vec::new();
    for root in [dir, &dir.join("runs")] {
        for file in list_traces(root).await? {
            paths.push(trace_path(root, &file.id));
        }
    }
    tokio::task::spawn_blocking(move || {
        let mut totals = Totals::default();
        for path in paths {
            collect(&path, |at, model, u| {
                if let Some(age) = now.checked_sub(at) {
                    totals.add(
                        age.saturating_sub(1) / DAY,
                        model.into(),
                        Bucket {
                            input: u.input_tokens.into(),
                            output: u.output_tokens.into(),
                            cached: u.cache_read_tokens.map(u64::from),
                            missing_cache: u.cache_read_tokens.is_none() && u.input_tokens > 0,
                        },
                    );
                }
                Ok(())
            })?;
        }
        Ok(totals)
    })
    .await
    .map_err(|e| AppError::Runtime(e.to_string()))?
}

pub(crate) async fn usage_context(dir: Option<&Path>, now: u64) -> Result<Value, AppError> {
    let totals = read_totals(dir, now).await?;
    Ok(json!({"usage": totals.models}))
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
    #[serde(skip)]
    pub trend: Vec<UsageInterval>,
    pub input: u64,
    pub output: u64,
    pub cached: Option<u64>,
    pub missing_cache: bool,
    pub rows: Vec<ModelUsage>,
}

pub struct UsageInterval {
    pub start_ms: u64,
    pub end_ms: u64,
    pub tokens: u64,
}

fn trend(daily: &BTreeMap<u64, u64>, now: u64, days: u64) -> Vec<UsageInterval> {
    let width = days.div_ceil(30);
    (0..days.div_ceil(width))
        .rev()
        .map(|i| {
            let newer = i * width;
            let older = (newer + width).min(days);
            UsageInterval {
                start_ms: now.saturating_sub(older * DAY),
                end_ms: now.saturating_sub(newer * DAY),
                tokens: daily.range(newer..older).map(|(_, n)| n).sum(),
            }
        })
        .collect()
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
    summaries(crate::dirs::traces_dir().as_deref(), oven_host::now_ms()).await
}

async fn summaries(dir: Option<&Path>, now: u64) -> Result<[UsageSummary; 4], AppError> {
    let totals = read_totals(dir, now).await?;
    let ctx = json!({"usage": totals.models, "structured": true});
    let result = invoke(ctx, "").await.map_err(AppError::Runtime)?;
    let mut data: [UsageSummary; 4] =
        serde_json::from_value(result).map_err(|e| AppError::Runtime(e.to_string()))?;
    let all_days = totals
        .daily
        .keys()
        .next_back()
        .map_or(7, |age| (age + 1).max(7));
    for (summary, days) in data.iter_mut().zip([7, 30, 365, all_days]) {
        summary.trend = trend(&totals.daily, now, days);
    }
    Ok(data)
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
                    breakdown: None,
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
        assert_usage_summaries(summaries(Some(dir), now).await.unwrap(), now);
        let indexed_ctx = || json!({"usage": indexed(dir,now).unwrap().models});
        assert_eq!(indexed_ctx(), ctx);
        fs::remove_file(dir.join("runs/temp.jsonl")).unwrap();
        assert_eq!(indexed_ctx()["usage"]["beta"][3]["input"], 0);
        fs::remove_file(&path).unwrap();
        assert_eq!(indexed_ctx(), json!({"usage":{}}));
        assert!(render(ctx, "today").await.unwrap_err().contains("Usage:"));
    }

    fn assert_usage_summaries(summaries: [UsageSummary; 4], now: u64) {
        for summary in &summaries {
            assert_eq!(
                summary.trend.iter().map(|p| p.tokens).sum::<u64>(),
                summary.input + summary.output
            );
            assert!(summary.trend.len() <= 30);
            assert_eq!(summary.trend.last().unwrap().end_ms, now);
        }
        assert_eq!(
            summaries[0]
                .trend
                .iter()
                .map(|p| p.tokens)
                .collect::<Vec<_>>(),
            [1000, 0, 0, 0, 0, 0, 1000]
        );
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
    }
}
