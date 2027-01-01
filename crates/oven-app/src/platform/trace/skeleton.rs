use oven_proto::{
    AgentError, AgentEvent, AgentEventEnvelope, StreamEvent, ToolEvent, ToolResult, ToolView,
    TurnEvent,
};

/// Keep structural facts only. Match every variant explicitly so new text
/// fields require a deliberate decision before being persisted by default.
pub fn skeleton(envelope: &AgentEventEnvelope) -> Option<AgentEventEnvelope> {
    const OMITTED: &str = "[omitted]";
    let event = match &envelope.event {
        AgentEvent::Stream(StreamEvent::TextDelta { .. } | StreamEvent::ThinkingDelta { .. })
        | AgentEvent::Tool(ToolEvent::OutputDelta { .. }) => return None,
        AgentEvent::Turn(turn) => AgentEvent::Turn(match turn {
            TurnEvent::Prompt { .. } => TurnEvent::Prompt {
                text: OMITTED.into(),
            },
            TurnEvent::UserAppended { id, .. } => TurnEvent::UserAppended {
                id: *id,
                text: OMITTED.into(),
            },
            TurnEvent::NoticeAppended { .. } => TurnEvent::NoticeAppended {
                text: OMITTED.into(),
            },
            TurnEvent::Failed { duration_ms, .. } => TurnEvent::Failed {
                error: AgentError::from(OMITTED),
                duration_ms: *duration_ms,
            },
            TurnEvent::StepRejected {
                index,
                stop_reason,
                blocks,
                usage,
                provider_ms,
                ..
            } => TurnEvent::StepRejected {
                index: *index,
                error: AgentError::from("reply rejected"),
                stop_reason: *stop_reason,
                blocks: *blocks,
                usage: *usage,
                provider_ms: *provider_ms,
            },
            TurnEvent::StepFinished {
                index,
                stop,
                provider_ms,
                sources,
            } => TurnEvent::StepFinished {
                index: *index,
                stop: *stop,
                provider_ms: *provider_ms,
                sources: sources
                    .iter()
                    .map(|s| oven_proto::DecisionSource {
                        plugin_id: s.plugin_id.clone(),
                        reason: None,
                    })
                    .collect(),
            },
            TurnEvent::Started
            | TurnEvent::Context { .. }
            | TurnEvent::ToolDiscovery { .. }
            | TurnEvent::StepStarted { .. }
            | TurnEvent::ProviderRetried { .. }
            | TurnEvent::Completed { .. }
            | TurnEvent::Cancelled { .. }
            | TurnEvent::LoopLimitReached { .. } => turn.clone(),
        }),
        AgentEvent::Tool(ToolEvent::Started {
            call_id,
            name,
            view,
        }) => AgentEvent::Tool(ToolEvent::Started {
            call_id: *call_id,
            name: name.clone(),
            view: empty_view(view),
        }),
        AgentEvent::Tool(ToolEvent::ApprovalRequested {
            spec: _,
            request_id,
            call_id,
            name,
            view,
        }) => AgentEvent::Tool(ToolEvent::ApprovalRequested {
            spec: None,
            request_id: *request_id,
            call_id: *call_id,
            name: name.clone(),
            view: empty_view(view),
        }),
        AgentEvent::Tool(ToolEvent::QuestionAsked { request_id, .. }) => {
            AgentEvent::Tool(ToolEvent::QuestionAsked {
                request_id: *request_id,
                question: oven_proto::Question {
                    question: OMITTED.into(),
                    options: vec![],
                },
            })
        }
        AgentEvent::Tool(ToolEvent::Finished {
            call_id,
            name,
            result,
            duration_ms,
            ..
        }) => {
            let result = match result {
                ToolResult::Success { .. } => ToolResult::Success {
                    output: String::new(),
                },
                ToolResult::Failed { .. } => ToolResult::Failed {
                    error: OMITTED.into(),
                    output: None,
                },
                ToolResult::Rejected { .. } => ToolResult::Rejected {
                    reason: OMITTED.into(),
                },
                ToolResult::Cancelled => ToolResult::Cancelled,
            };
            AgentEvent::Tool(ToolEvent::Finished {
                call_id: *call_id,
                name: name.clone(),
                result,
                detail: None,
                duration_ms: *duration_ms,
            })
        }
        AgentEvent::TodosChanged { todos } => AgentEvent::TodosChanged {
            todos: oven_proto::TodoList {
                items: todos
                    .items
                    .iter()
                    .map(|item| oven_proto::TodoItem {
                        id: String::new(),
                        content: String::new(),
                        status: item.status,
                    })
                    .collect(),
            },
        },
        AgentEvent::Usage { .. } | AgentEvent::Stream(StreamEvent::ThinkingDone { .. }) => {
            envelope.event.clone()
        }
    };
    Some(AgentEventEnvelope { event, ..*envelope })
}

fn empty_view(view: &ToolView) -> ToolView {
    ToolView {
        activity_title: None,
        summary: String::new(),
        collapse: view.collapse,
        detail: None,
    }
}
