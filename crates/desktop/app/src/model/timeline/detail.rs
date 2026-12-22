use super::super::timeline_usage::{Totals, pricing};
use oven_app::{AgentEvent, AgentEventEnvelope, ToolEvent, ToolResult, TurnEvent, trace};

#[derive(Default)]
pub struct Details {
    pub model: String,
    pub usage: Option<Totals>,
    pub input: String,
    pub output: String,
    pub error: String,
    pub raw: String,
}

pub async fn detail(
    session: &str,
    id: &str,
    index: usize,
) -> Result<Option<Details>, trace::TraceError> {
    let Some(dir) = oven_app::dirs::traces_dir() else {
        return Ok(None);
    };
    let trace = trace::history_run(&dir, session, id, None).await?;
    Ok(describe(&trace.events, index))
}

fn clipped(text: &str) -> String {
    match text.char_indices().nth(8192) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

pub fn describe(events: &[AgentEventEnvelope], index: usize) -> Option<Details> {
    let e = events.get(index)?;
    let same_turn =
        |other: &&AgentEventEnvelope| other.agent_id == e.agent_id && other.turn_id == e.turn_id;
    let mut prior = events[..index].iter().rev().filter(same_turn);
    let model = events[..=index]
        .iter()
        .rev()
        .filter(same_turn)
        .find_map(|e| match &e.event {
            AgentEvent::Turn(
                TurnEvent::Context { model, .. }
                | TurnEvent::StepStarted {
                    model: Some(model), ..
                },
            ) => Some(model.clone()),
            _ => None,
        })
        .unwrap_or_default();
    let mut data = Details {
        model,
        raw: clipped(&serde_json::to_string_pretty(e).ok()?),
        ..Default::default()
    };
    match &e.event {
        AgentEvent::Tool(ToolEvent::Finished {
            call_id,
            result,
            detail,
            ..
        }) => {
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
                data.input = clipped(
                    [
                        view.summary.as_str(),
                        view.detail.as_deref().unwrap_or_default(),
                    ]
                    .join("\n")
                    .trim_end(),
                );
            }
            let output = match result {
                ToolResult::Success { output } => output.as_str(),
                ToolResult::Failed { error, output } => {
                    data.error = clipped(error);
                    output.as_deref().unwrap_or_default()
                }
                ToolResult::Rejected { reason } => {
                    data.error = clipped(reason);
                    ""
                }
                ToolResult::Cancelled => "",
            };
            data.output = clipped(
                [detail.as_deref().unwrap_or_default(), output]
                    .join("\n")
                    .trim_start_matches('\n'),
            );
        }
        AgentEvent::Tool(ToolEvent::Started { view, .. }) => data.input = clipped(&view.summary),
        AgentEvent::Turn(TurnEvent::Failed { error, .. }) => {
            data.error = clipped(&error.to_string())
        }
        AgentEvent::Turn(
            TurnEvent::StepFinished { index: step, .. }
            | TurnEvent::StepRejected { index: step, .. },
        ) => {
            let mut total = Totals::default();
            let price = pricing(&data.model);
            if let AgentEvent::Turn(TurnEvent::StepRejected { error, .. }) = &e.event {
                data.error = clipped(&error.to_string());
                total.add(&e.event, price);
            }
            for other in prior {
                match &other.event {
                    AgentEvent::Turn(TurnEvent::StepStarted { index, .. }) => {
                        if index == step && total.reports == 1 {
                            total.add(&other.event, price);
                            data.usage = Some(total);
                        }
                        break;
                    }
                    AgentEvent::Usage { .. } if total.reports == 0 => {
                        total.add(&other.event, price)
                    }
                    AgentEvent::Turn(
                        TurnEvent::StepFinished { .. } | TurnEvent::StepRejected { .. },
                    ) => break,
                    _ => {}
                }
            }
        }
        _ => {}
    }
    Some(data)
}
