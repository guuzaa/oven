//! Retain only structural details after reading a session's traces off the UI thread.
mod detail;
mod live;
use super::timeline_usage::tasks;
pub use super::timeline_usage::{TaskUsage, Totals};
use crate::i18n::Key;
pub use detail::{Details, describe, detail};
pub use live::Live;
use oven_app::{
    AgentEvent, AgentEventEnvelope, AgentId, ToolEvent, ToolResult, TurnEvent, TurnId, trace,
};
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

pub type Turn = (AgentId, TurnId);

pub struct Span {
    pub turn: Turn,
    pub parent: Option<Turn>,
    pub summary: String,
    pub origin: usize,
    pub event: usize,
    pub task: usize,
    pub kind: Kind,
    pub start_ms: u64,
    pub duration_ms: u64,
    pub status: Option<Key>,
}

impl Span {
    pub fn elapsed(&self, extra: u64) -> u64 {
        if self.status == Some(Key::Running) {
            self.duration_ms.saturating_add(extra)
        } else {
            self.duration_ms
        }
    }
}

#[derive(PartialEq, Eq)]
pub enum Kind {
    Turn,
    ChildTurn,
    Retry(u32),
    Step(usize),
    Tool(String, oven_app::ToolCallId),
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
    let id = trace.run.map(|r| r.id().to_owned()).unwrap_or_default();
    project_events(&trace.events, id, trace.damaged, false)
}

fn summary(text: &str) -> String {
    let first = text.trim().split(['\n', '\r']).next().unwrap_or_default();
    let mut label: String = first.chars().take(160).collect();
    if label.len() < text.trim().len() {
        label.push('…');
    }
    label
}

fn project_events(events: &[AgentEventEnvelope], id: String, damaged: usize, live: bool) -> Run {
    let tasks = tasks(events, damaged);
    let mut stats = trace::TraceStats::from_events(events);
    let base = events.iter().map(|e| e.elapsed_ms).min().unwrap_or(0);
    let at = events.first().map_or(0, |e| e.at);
    let spans = collect_spans(events, &tasks, base, stats.elapsed_ms, live);
    if live {
        let intervals = |provider| {
            spans
                .iter()
                .filter(|s| match s.kind {
                    Kind::Step(_) => provider,
                    Kind::Tool(..) => !provider,
                    _ => false,
                })
                .map(|s| (s.start_ms, s.start_ms.saturating_add(s.duration_ms)))
                .collect()
        };
        stats.attribute_time(intervals(true), intervals(false));
    }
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
        id,
        tasks: Arc::new(tasks.usage),
        stats,
        spans: Arc::new(spans),
        damaged,
    }
}

fn open_span(
    e: &AgentEventEnvelope,
    event: usize,
    task: usize,
    base: u64,
    elapsed: u64,
    answer: Option<u64>,
) -> Option<Span> {
    let key = (e.agent_id, e.turn_id);
    let start_ms = e.elapsed_ms - base;
    let mut end = None;
    let mut label = String::new();
    let kind = match &e.event {
        AgentEvent::Turn(TurnEvent::Started) => Kind::Turn,
        AgentEvent::Turn(TurnEvent::StepStarted { index, .. }) => {
            end = answer;
            Kind::Step(*index)
        }
        AgentEvent::Tool(ToolEvent::Started {
            name,
            view,
            call_id,
        }) => {
            label = summary(&view.summary);
            Kind::Tool(name.clone(), *call_id)
        }
        _ => return None,
    };
    Some(Span {
        event,
        origin: event,
        turn: key,
        parent: None,
        summary: label,
        kind,
        task,
        start_ms,
        duration_ms: end.unwrap_or(elapsed).saturating_sub(start_ms),
        status: end.is_none().then_some(Key::Running),
    })
}

fn collect_spans(
    events: &[AgentEventEnvelope],
    tasks: &super::timeline_usage::Tasks,
    base: u64,
    elapsed: u64,
    live: bool,
) -> Vec<Span> {
    let mut parents = HashMap::new();
    let mut calls = HashMap::new();
    let mut turns = HashMap::new();
    let mut steps = HashMap::new();
    let mut tools = HashMap::new();
    let mut answers = HashMap::new();
    let mut spans = Vec::new();
    for (event, e) in events.iter().enumerate() {
        let now = e.elapsed_ms - base;
        let key = (e.agent_id, e.turn_id);
        let mut label = String::new();
        let (kind, origin, duration_ms, status) = match &e.event {
            AgentEvent::Turn(TurnEvent::Context {
                parent: Some(parent),
                ..
            }) => {
                parents.insert(key, calls.get(parent).copied());
                continue;
            }
            AgentEvent::Turn(TurnEvent::Started) => {
                turns.insert(key, event);
                continue;
            }
            AgentEvent::Turn(TurnEvent::StepStarted { index, .. }) => {
                steps.insert((key, *index), event);
                if live {
                    answers.remove(&key);
                }
                continue;
            }
            AgentEvent::Usage { .. } if live => {
                answers.entry(key).or_insert(now);
                continue;
            }
            AgentEvent::Turn(
                TurnEvent::StepFinished {
                    index, provider_ms, ..
                }
                | TurnEvent::StepRejected {
                    index, provider_ms, ..
                },
            ) => {
                let rejected = matches!(e.event, AgentEvent::Turn(TurnEvent::StepRejected { .. }));
                (
                    Kind::Step(*index),
                    steps.remove(&(key, *index)),
                    *provider_ms,
                    rejected.then_some(Key::Failed),
                )
            }
            AgentEvent::Turn(TurnEvent::ProviderRetried {
                retry, waited_ms, ..
            }) => (Kind::Retry(*retry), None, *waited_ms, None),
            AgentEvent::Tool(ToolEvent::Started { call_id, .. }) => {
                calls.insert((e.agent_id, *call_id), key);
                tools.insert((key, *call_id), event);
                if live {
                    answers.entry(key).or_insert(now);
                }
                continue;
            }
            AgentEvent::Tool(ToolEvent::Finished {
                call_id,
                name,
                duration_ms,
                result,
                ..
            }) => {
                let origin = tools.remove(&(key, *call_id));
                if let Some(i) = origin
                    && let AgentEvent::Tool(ToolEvent::Started { view, .. }) = &events[i].event
                {
                    label = summary(&view.summary);
                }
                let status = match result {
                    ToolResult::Success { .. } => None,
                    ToolResult::Cancelled => Some(Key::Stopped),
                    ToolResult::Rejected { .. } => Some(Key::TraceRejected),
                    ToolResult::Failed { .. } => Some(Key::Failed),
                };
                (
                    Kind::Tool(name.clone(), *call_id),
                    origin,
                    *duration_ms,
                    status,
                )
            }
            AgentEvent::Turn(TurnEvent::Completed { duration_ms, .. }) => {
                (Kind::Turn, turns.remove(&key), *duration_ms, None)
            }
            AgentEvent::Turn(TurnEvent::Cancelled { duration_ms }) => (
                Kind::Turn,
                turns.remove(&key),
                *duration_ms,
                Some(Key::Stopped),
            ),
            AgentEvent::Turn(TurnEvent::Failed { duration_ms, .. }) => (
                Kind::Turn,
                turns.remove(&key),
                *duration_ms,
                Some(Key::Failed),
            ),
            _ => continue,
        };
        // StepFinished can arrive after the tools started by the response.
        let start_ms = origin
            .filter(|_| matches!(kind, Kind::Step(_)))
            .map_or_else(
                || now.saturating_sub(duration_ms),
                |i| events[i].elapsed_ms - base,
            );
        spans.push(Span {
            event,
            origin: origin.unwrap_or(event),
            turn: key,
            parent: None,
            summary: label,
            kind,
            task: tasks.indices[&key],
            start_ms,
            duration_ms,
            status,
        });
    }
    if live {
        for &event in turns.values().chain(steps.values()).chain(tools.values()) {
            let e = &events[event];
            let key = (e.agent_id, e.turn_id);
            if !turns.contains_key(&key) && !turns.is_empty() {
                continue;
            }
            if let Some(span) = open_span(
                e,
                event,
                tasks.indices[&key],
                base,
                elapsed,
                answers.get(&key).copied(),
            ) {
                spans.push(span);
            }
        }
    }
    group_children(&mut spans, parents);
    spans
}

fn group_children(spans: &mut [Span], parents: HashMap<Turn, Option<Turn>>) {
    for s in spans.iter_mut() {
        if matches!(s.kind, Kind::Turn)
            && let Some(parent) = parents.get(&s.turn)
        {
            s.kind = Kind::ChildTurn;
            s.parent = *parent;
        }
    }
    spans.sort_by_key(|s| {
        (
            s.start_ms,
            !matches!(s.kind, Kind::Turn | Kind::ChildTurn),
            s.origin,
        )
    });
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
        assert_eq!(body.input, "first");
        assert!(body.output.ends_with("文…"));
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
