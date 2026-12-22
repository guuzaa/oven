//! The writer can buffer an entire turn. Keep just its structural events in
//! the frame so opening Trace mid-turn doesn't depend on a disk flush.
use super::{Run, project_events, summary};
use oven_app::{AgentEvent, AgentEventEnvelope, AgentId, ToolEvent, TurnEvent, trace};
use std::{sync::Arc, time::Instant};

#[derive(Clone, Default)]
pub struct Live {
    pub events: Arc<Vec<AgentEventEnvelope>>,
    pub updated: Option<Instant>,
}

impl Live {
    pub(crate) fn push(&mut self, e: &AgentEventEnvelope, root: AgentId) {
        match &e.event {
            AgentEvent::Turn(TurnEvent::Context { .. }) if e.agent_id == root => {
                *self = Self::default()
            }
            AgentEvent::Turn(
                TurnEvent::Context { .. }
                | TurnEvent::Started
                | TurnEvent::StepStarted { .. }
                | TurnEvent::StepFinished { .. }
                | TurnEvent::StepRejected { .. }
                | TurnEvent::ProviderRetried { .. }
                | TurnEvent::Failed { .. }
                | TurnEvent::Completed { .. }
                | TurnEvent::Cancelled { .. },
            )
            | AgentEvent::Tool(ToolEvent::Started { .. } | ToolEvent::Finished { .. })
            | AgentEvent::Usage { .. } => {}
            _ => return,
        }
        let Some(mut event) = trace::skeleton(e) else {
            return;
        };
        // Keep the same short label as Activity only while this turn is live.
        if let (
            AgentEvent::Tool(ToolEvent::Started { view, .. }),
            AgentEvent::Tool(ToolEvent::Started { view: source, .. }),
        ) = (&mut event.event, &e.event)
        {
            view.summary = summary(&source.summary);
        }
        Arc::make_mut(&mut self.events).push(event);
        self.updated = Some(Instant::now());
    }

    pub fn project(&self) -> Run {
        project_events(&self.events, String::new(), 0, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        i18n::Key,
        model::timeline::{Kind, describe},
    };
    use oven_app::{ToolCallId, ToolResult, ToolView, TurnId};

    #[test]
    fn live_trace_anchors_provider_time_and_redacts_payloads() {
        let agent_id = AgentId::next();
        let turn_id = TurnId::next();
        let call_id = ToolCallId::next();
        let mut live = Live::default();
        let event = |at, event| AgentEventEnvelope {
            agent_id,
            turn_id,
            at,
            elapsed_ms: at,
            event,
        };
        for (ms, event_type) in [
            (0, AgentEvent::Turn(TurnEvent::Started)),
            (
                10,
                AgentEvent::Turn(TurnEvent::StepStarted {
                    index: 1,
                    model: Some("test".into()),
                }),
            ),
            (
                50,
                AgentEvent::Usage {
                    usage: Default::default(),
                    breakdown: None,
                },
            ),
            (
                60,
                AgentEvent::Tool(ToolEvent::Started {
                    name: "bash".into(),
                    call_id,
                    view: ToolView {
                        summary: "Ran cargo check\nsecond line".into(),
                        detail: Some("secret".into()),
                        collapse: true,
                    },
                }),
            ),
            (
                80,
                AgentEvent::Tool(ToolEvent::OutputDelta {
                    call_id,
                    stream: oven_app::ToolOutputStream::Stdout,
                    text: "secret".into(),
                }),
            ),
        ] {
            live.push(&event(ms, event_type), agent_id);
        }
        let run = live.project();
        assert_eq!(live.events.len(), 4);
        assert_eq!(run.stats.provider_ms, 40);
        assert_eq!(run.spans[1].duration_ms, 40);
        assert_eq!(run.spans[1].status, None);
        assert_eq!(run.spans[2].status, Some(Key::Running));
        assert_eq!(run.spans[2].summary, "Ran cargo check…");
        live.push(
            &event(
                120,
                AgentEvent::Tool(ToolEvent::Finished {
                    call_id,
                    name: "bash".into(),
                    duration_ms: 60,
                    detail: None,
                    result: ToolResult::Success {
                        output: "secret".into(),
                    },
                }),
            ),
            agent_id,
        );
        let run = live.project();
        let tool = &run.spans[2];
        assert_eq!((run.stats.provider_ms, run.stats.tool_ms), (40, 60));
        assert!(matches!(tool.kind, Kind::Tool(..)));
        assert_eq!(tool.status, None);
        let info = describe(&live.events, tool.event).unwrap();
        assert_eq!(info.input, "Ran cargo check…");
        assert!(info.output.is_empty() && !info.raw.contains("secret"));
    }
}
