//! Retain only structural details after reading a session's traces off the UI thread.
use super::timeline_usage::{TaskUsage, tasks};
use crate::i18n::Key;
use oven_app::{AgentEvent, ToolEvent, ToolResult, TurnEvent, trace};
use std::{collections::HashMap, path::Path, sync::Arc};

pub struct Run {
    pub id: String,
    pub tasks: Arc<Vec<TaskUsage>>,
    pub stats: trace::TraceStats,
    pub spans: Arc<Vec<Span>>,
    pub damaged: usize,
}

pub struct Span {
    pub task: usize,
    pub kind: Kind,
    pub start_ms: u64,
    pub duration_ms: u64,
    pub status: Option<Key>,
}

pub enum Kind {
    Turn,
    Step(usize),
    Tool(String),
}

pub async fn load(root: &Path, session: &str) -> Result<Vec<Run>, trace::TraceError> {
    Ok(trace::read_session(root, session, None)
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
    let mut steps = HashMap::new();
    let mut spans = Vec::new();
    for e in trace.events {
        let now = e.elapsed_ms - base;
        let (kind, duration_ms, status) = match e.event {
            AgentEvent::Turn(TurnEvent::StepStarted { index }) => {
                steps.insert((e.agent_id, e.turn_id, index), now);
                continue;
            }
            AgentEvent::Turn(TurnEvent::StepFinished {
                index, provider_ms, ..
            }) => (Kind::Step(index), provider_ms, None),
            AgentEvent::Turn(TurnEvent::StepRejected {
                index, provider_ms, ..
            }) => (Kind::Step(index), provider_ms, Some(Key::Failed)),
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
        spans.push(Span {
            task: tasks.indices[&(e.agent_id, e.turn_id)],
            kind,
            start_ms,
            duration_ms,
            status,
        });
    }
    spans.sort_by_key(|s| (s.start_ms, !matches!(s.kind, Kind::Turn)));
    Run {
        id: trace.run.map(|r| r.id().to_owned()).unwrap_or_default(),
        tasks: Arc::new(tasks.usage),
        stats,
        spans: Arc::new(spans),
        damaged: trace.damaged,
    }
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
                event(510, AgentEvent::Turn(TurnEvent::StepStarted { index: 1 })),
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
}
