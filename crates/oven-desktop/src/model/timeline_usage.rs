//! Attribute provider responses to the user turn that started the tool tree.
use oven_app::{AgentEvent, AgentEventEnvelope, AgentId, ToolEvent, TurnEvent, TurnId};
use oven_llm::{ModelId, Pricing, ProviderName};
use std::collections::HashMap;

#[derive(Default)]
pub struct TaskUsage {
    pub input: u64,
    pub output: u64,
    pub steps: usize,
    pub reports: usize,
    estimate: f64,
    unpriced: bool,
}

impl TaskUsage {
    pub fn cost(&self) -> Option<f64> {
        (!self.unpriced && self.steps > 0 && self.steps == self.reports).then_some(self.estimate)
    }
}

fn pricing(model: &str) -> Option<Pricing> {
    let id = ModelId::new(model);
    ProviderName::from(id.vendor()?)
        .known_models()
        .into_iter()
        .find(|info| info.id == id.wire_id())?
        .pricing
}

pub struct Tasks {
    pub usage: Vec<TaskUsage>,
    pub indices: HashMap<(AgentId, TurnId), usize>,
}

pub fn tasks(events: &[AgentEventEnvelope], damaged: usize) -> Tasks {
    let mut tasks = Vec::new();
    let mut turns = HashMap::new();
    let mut calls = HashMap::new();
    for e in events {
        let key = (e.agent_id, e.turn_id);
        if let AgentEvent::Turn(TurnEvent::Context { model, parent, .. }) = &e.event {
            let task = parent
                .and_then(|p| calls.get(&p).copied())
                .unwrap_or_else(|| {
                    tasks.push(TaskUsage {
                        unpriced: damaged != 0 || parent.is_some(),
                        ..Default::default()
                    });
                    tasks.len() - 1
                });
            turns.insert(key, (task, pricing(model)));
            continue;
        }
        let (index, price) = *turns.entry(key).or_insert_with(|| {
            tasks.push(TaskUsage {
                unpriced: true,
                ..Default::default()
            });
            (tasks.len() - 1, None)
        });
        let task = &mut tasks[index];
        match &e.event {
            AgentEvent::Tool(ToolEvent::Started { call_id, .. }) => {
                calls.insert((e.agent_id, *call_id), index);
            }
            AgentEvent::Turn(TurnEvent::StepStarted { .. }) => task.steps += 1,
            // Completed carries cumulative usage, including these same responses.
            AgentEvent::Usage { usage }
            | AgentEvent::Turn(TurnEvent::StepRejected {
                usage: Some(usage), ..
            }) => {
                task.reports += 1;
                task.input += u64::from(usage.input_tokens);
                task.output += u64::from(usage.output_tokens);
                if let Some(price) = price {
                    task.estimate += (f64::from(usage.input_tokens) * price.input_per_million
                        + f64::from(usage.output_tokens) * price.output_per_million)
                        / 1_000_000.;
                } else {
                    task.unpriced = true;
                }
            }
            _ => {}
        }
    }
    Tasks {
        usage: tasks,
        indices: turns.into_iter().map(|(key, (i, _))| (key, i)).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oven_app::{ToolCallId, ToolView};
    use oven_llm::Usage;

    #[test]
    fn child_uses_its_own_rate_and_completed_does_not_double_count() {
        let root = AgentId::next();
        let child = AgentId::next();
        let call_id = ToolCallId::next();
        let turn_id = TurnId::next();
        let event = |agent_id, event| AgentEventEnvelope {
            agent_id,
            turn_id,
            event,
            at: 0,
            elapsed_ms: 0,
        };
        let context = |model: &str, parent| {
            AgentEvent::Turn(TurnEvent::Context {
                session_id: None,
                model: model.into(),
                parent,
            })
        };
        let step = || AgentEvent::Turn(TurnEvent::StepStarted { index: 1 });
        let usage = Usage {
            input_tokens: 1_000_000,
            output_tokens: 100_000,
            ..Default::default()
        };
        let events = [
            event(root, context("deepseek/deepseek-v4-flash:responses", None)),
            event(root, step()),
            event(root, AgentEvent::Usage { usage }),
            event(
                root,
                AgentEvent::Tool(ToolEvent::Started {
                    call_id,
                    name: "task".into(),
                    view: ToolView::named("task"),
                }),
            ),
            event(
                child,
                context("deepseek/deepseek-v4-pro", Some((root, call_id))),
            ),
            event(child, step()),
            event(child, AgentEvent::Usage { usage }),
            event(
                root,
                AgentEvent::Turn(TurnEvent::Completed {
                    usage,
                    duration_ms: 1,
                }),
            ),
        ];
        let result = tasks(&events, 0);
        assert_eq!(result.usage.len(), 1);
        let task = &result.usage[0];
        assert_eq!((task.input, task.output), (2_000_000, 200_000));
        assert!((task.cost().unwrap() - 3.668).abs() < 1e-9);
        assert_eq!(tasks(&events, 1).usage[0].cost(), None);
        assert_eq!(tasks(&events[..6], 0).usage[0].cost(), None);
        assert_eq!(tasks(&events[4..], 0).usage[0].cost(), None);
    }
}
