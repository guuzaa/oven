//! Retain only structural details after reading a session's traces off the UI thread.
pub use super::timeline_usage::Totals;
use super::timeline_usage::{TaskUsage, tasks};
use crate::i18n::Key;
use oven_app::{AgentEvent, ToolEvent, ToolResult, TurnEvent, trace};
use std::{collections::HashMap, path::Path, sync::Arc};

pub struct Run {
    pub at: u64,
    pub models: Arc<Vec<(String, Totals)>>,
    pub total: Totals,
    pub id: String,
    pub tasks: Arc<Vec<TaskUsage>>,
    pub stats: trace::TraceStats,
    pub spans: Arc<Vec<Span>>,
    pub damaged: usize,
}

pub struct Span {
    pub event: usize,
    pub task: usize,
    pub kind: Kind,
    pub start_ms: u64,
    pub duration_ms: u64,
    pub status: Option<Key>,
}

pub enum Kind {
    Turn,
    ChildTurn,
    Retry(u32),
    Step(usize),
    Tool(String),
}

pub async fn load(root: &Path, session: &str) -> Result<Vec<Run>, trace::TraceError> {
    let Some(dir) = oven_app::dirs::traces_dir() else {
        return Ok(vec![]);
    };
    trace::migrate_session(&dir, root, session).await?;
    Ok(trace::read_session(&dir, session, None)
        .await?
        .into_iter()
        .filter(|t| {
            !t.events.is_empty()
                && t.run
                    .as_ref()
                    .is_some_and(|r| r.session_id() == Some(session))
        })
        .map(project)
        .collect())
}

fn project(trace: trace::Trace) -> Run {
    let tasks = tasks(&trace.events, trace.damaged);
    let stats = trace::TraceStats::from_events(&trace.events);
    let base = trace.events.iter().map(|e| e.elapsed_ms).min().unwrap_or(0);
    let mut children = std::collections::HashSet::new();
    let mut steps = HashMap::new();
    let mut spans = Vec::new();
    let at = trace.events.first().map_or(0, |e| e.at);
    for (event, e) in trace.events.into_iter().enumerate() {
        let now = e.elapsed_ms - base;
        let (kind, duration_ms, status) = match e.event {
            AgentEvent::Turn(TurnEvent::Context {
                parent: Some(_), ..
            }) => {
                children.insert((e.agent_id, e.turn_id));
                continue;
            }
            AgentEvent::Turn(TurnEvent::StepStarted { index, .. }) => {
                steps.insert((e.agent_id, e.turn_id, index), now);
                continue;
            }
            AgentEvent::Turn(TurnEvent::StepFinished {
                index, provider_ms, ..
            }) => (Kind::Step(index), provider_ms, None),
            AgentEvent::Turn(TurnEvent::StepRejected {
                index, provider_ms, ..
            }) => (Kind::Step(index), provider_ms, Some(Key::Failed)),
            AgentEvent::Turn(TurnEvent::ProviderRetried {
                retry, waited_ms, ..
            }) => (Kind::Retry(retry), waited_ms, None),
            AgentEvent::Tool(ToolEvent::Finished {
                name,
                duration_ms,
                result,
                ..
            }) => {
                let status = match result {
                    ToolResult::Success { .. } => None,
                    ToolResult::Cancelled => Some(Key::Stopped),
                    ToolResult::Rejected { .. } => Some(Key::TraceRejected),
                    ToolResult::Failed { .. } => Some(Key::Failed),
                };
                (Kind::Tool(name), duration_ms, status)
            }
            AgentEvent::Turn(TurnEvent::Completed { duration_ms, .. }) => {
                (Kind::Turn, duration_ms, None)
            }
            AgentEvent::Turn(TurnEvent::Cancelled { duration_ms }) => {
                (Kind::Turn, duration_ms, Some(Key::Stopped))
            }
            AgentEvent::Turn(TurnEvent::Failed { duration_ms, .. }) => {
                (Kind::Turn, duration_ms, Some(Key::Failed))
            }
            _ => continue,
        };
        // A step may finish after its tools. Anchor provider time at step start.
        let start_ms = match kind {
            Kind::Step(index) => steps.remove(&(e.agent_id, e.turn_id, index)),
            _ => None,
        }
        .unwrap_or_else(|| now.saturating_sub(duration_ms));
        let kind = if matches!(kind, Kind::Turn) && children.contains(&(e.agent_id, e.turn_id)) {
            Kind::ChildTurn
        } else {
            kind
        };
        spans.push(Span {
            event,
            task: tasks.indices[&(e.agent_id, e.turn_id)],
            kind,
            start_ms,
            duration_ms,
            status,
        });
    }
    spans.sort_by_key(|s| (s.start_ms, !matches!(s.kind, Kind::Turn)));
    let mut total = Totals::default();
    let mut models = std::collections::BTreeMap::<String, Totals>::new();
    for task in &tasks.usage {
        total.merge(&task.total);
        if task.models.is_empty() {
            models.entry(String::new()).or_default().merge(&task.total);
        }
        for (name, usage) in &task.models {
            models.entry(name.clone()).or_default().merge(usage);
        }
    }
    Run {
        at,
        total,
        models: Arc::new(models.into_iter().collect()),
        id: trace.run.map(|r| r.id().to_owned()).unwrap_or_default(),
        tasks: Arc::new(tasks.usage),
        stats,
        spans: Arc::new(spans),
        damaged: trace.damaged,
    }
}

/// Only reload the selected run. An event index is relative to the filtered session.
pub async fn detail(
    session: &str,
    id: &str,
    index: usize,
) -> Result<Option<String>, trace::TraceError> {
    let Some(dir) = oven_app::dirs::traces_dir() else {
        return Ok(None);
    };
    let trace = trace::history_run(&dir, session, id, None).await?;
    Ok(describe(&trace.events, index))
}

fn describe(events: &[oven_app::AgentEventEnvelope], index: usize) -> Option<String> {
    let event = events.get(index)?;
    let mut prior = events[..index]
        .iter()
        .rev()
        .filter(|e| e.agent_id == event.agent_id && e.turn_id == event.turn_id);
    let mut text = String::new();
    if let Some(model) = prior.clone().find_map(|e| match &e.event {
        AgentEvent::Turn(TurnEvent::Context { model, .. }) => Some(model),
        _ => None,
    }) {
        text.push_str(model);
        text.push('\n');
    }
    if let AgentEvent::Tool(ToolEvent::Finished {
        call_id,
        result,
        detail,
        ..
    }) = &event.event
    {
        if let Some(view) = prior.find_map(|e| match &e.event {
            AgentEvent::Tool(
                ToolEvent::Started {
                    call_id: id, view, ..
                }
                | ToolEvent::ApprovalRequested {
                    call_id: id, view, ..
                },
            ) if id == call_id => Some(view),
            _ => None,
        }) {
            text.push_str(&view.summary);
            text.push('\n');
            if let Some(body) = &view.detail {
                text.push_str(body);
                text.push('\n');
            }
        }
        if let Some(body) = detail {
            text.push_str(body);
            text.push('\n');
        }
        match result {
            ToolResult::Success { output } => text.push_str(output),
            ToolResult::Failed { error, output } => {
                text.push_str(error);
                text.push('\n');
                text.push_str(output.as_deref().unwrap_or_default());
            }
            ToolResult::Rejected { reason } => text.push_str(reason),
            ToolResult::Cancelled => {}
        }
    } else {
        text.push_str(&serde_json::to_string_pretty(&event.event).ok()?);
    }
    if let Some((end, _)) = text.char_indices().nth(8192) {
        text.truncate(end);
        text.push('…');
    }
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use oven_app::{AgentEventEnvelope, AgentId, StepStop, ToolCallId, TurnId};

    #[test]
    fn provider_time_excludes_tools_and_parallel_calls_overlap() {
        let agent_id = AgentId::next();
        let turn_id = TurnId::next();
        let event = |elapsed_ms, event| AgentEventEnvelope {
            agent_id,
            turn_id,
            elapsed_ms,
            at: 0,
            event,
        };
        let tool = |duration_ms, result| {
            AgentEvent::Tool(ToolEvent::Finished {
                call_id: ToolCallId::next(),
                name: "Read".into(),
                result,
                detail: None,
                duration_ms,
            })
        };
        let run = project(trace::Trace {
            run: None,
            base_elapsed_ms: 500,
            damaged: 0,
            events: vec![
                event(500, AgentEvent::Turn(TurnEvent::Started)),
                event(
                    510,
                    AgentEvent::Turn(TurnEvent::StepStarted {
                        index: 1,
                        model: None,
                    }),
                ),
                event(600, tool(20, ToolResult::Cancelled)),
                event(
                    620,
                    tool(
                        50,
                        ToolResult::Failed {
                            error: "error".into(),
                            output: None,
                        },
                    ),
                ),
                event(
                    630,
                    AgentEvent::Turn(TurnEvent::StepFinished {
                        index: 1,
                        stop: StepStop::ToolUse,
                        sources: Vec::new(),
                        provider_ms: 60,
                    }),
                ),
                event(
                    640,
                    AgentEvent::Turn(TurnEvent::Cancelled { duration_ms: 140 }),
                ),
            ],
        });
        let offsets: Vec<_> = run
            .spans
            .iter()
            .map(|s| (s.start_ms, s.duration_ms))
            .collect();
        assert_eq!(offsets, [(0, 140), (10, 60), (70, 50), (80, 20)]);
        assert_eq!(run.spans[2].status, Some(Key::Failed));
        assert_eq!(run.spans[3].status, Some(Key::Stopped));
    }

    #[test]
    fn details_match_parallel_calls_and_preserve_utf8() {
        let agent_id = AgentId::next();
        let turn_id = TurnId::next();
        let event = |tool| AgentEventEnvelope {
            agent_id,
            turn_id,
            at: 0,
            elapsed_ms: 0,
            event: AgentEvent::Tool(tool),
        };
        let call_id = ToolCallId::next();
        let start = |call_id, name| {
            event(ToolEvent::Started {
                call_id,
                name: "read".into(),
                view: oven_app::ToolView::named(name),
            })
        };
        let events = [
            start(call_id, "first"),
            start(ToolCallId::next(), "other"),
            event(ToolEvent::Finished {
                call_id,
                name: "read".into(),
                detail: None,
                result: ToolResult::Success {
                    output: "文".repeat(9000),
                },
                duration_ms: 20,
            }),
        ];
        let body = describe(&events, 2).unwrap();
        assert!(body.starts_with("first\n文"));
        assert!(body.ends_with("文…"));
        assert!(describe(&events, 3).is_none());
    }

    #[test]
    fn combines_same_model_across_tasks_and_keeps_retry_offset() {
        let agent_id = AgentId::next();
        let mut events = vec![];
        for _ in 0..2 {
            let turn_id = TurnId::next();
            for (elapsed_ms, event) in [
                (
                    0,
                    AgentEvent::Turn(TurnEvent::Context {
                        session_id: None,
                        parent: None,
                        model: "deepseek/deepseek-v4-pro".into(),
                    }),
                ),
                (
                    10,
                    AgentEvent::Turn(TurnEvent::StepStarted {
                        index: 1,
                        model: None,
                    }),
                ),
                (
                    50,
                    AgentEvent::Turn(TurnEvent::ProviderRetried {
                        retry: 1,
                        waited_ms: 30,
                        status: None,
                    }),
                ),
                (
                    80,
                    AgentEvent::Usage {
                        breakdown: None,
                        usage: oven_llm::Usage {
                            input_tokens: 100,
                            output_tokens: 50,
                            ..Default::default()
                        },
                    },
                ),
            ] {
                events.push(AgentEventEnvelope {
                    agent_id,
                    turn_id,
                    at: 1,
                    elapsed_ms,
                    event,
                });
            }
        }
        let run = project(trace::Trace {
            run: None,
            events,
            damaged: 0,
            base_elapsed_ms: 0,
        });
        assert_eq!(run.tasks.len(), 2);
        assert_eq!(run.models.len(), 1);
        let u = &run.models[0].1;
        assert_eq!(
            (u.input, u.output, u.retries, u.waited_ms),
            (200, 100, 2, 60)
        );
        assert_eq!(u.cost().unwrap(), run.total.cost().unwrap());
        assert_eq!(run.spans[0].start_ms, 20);
    }
}
