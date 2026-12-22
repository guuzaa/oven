//! Attribute provider responses to the user turn that started the tool tree.
use oven_app::{AgentEvent, AgentEventEnvelope, AgentId, ToolEvent, TurnEvent, TurnId};
use oven_llm::{ModelId, Pricing, ProviderName};
use std::collections::{BTreeMap, HashMap};

#[derive(Default)]
pub struct TaskUsage {
    pub total: Totals,
    incomplete: bool,
    pub models: BTreeMap<String, Totals>,
}

#[derive(Default)]
pub struct Totals {
    pub retries: u32,
    pub waited_ms: u64,
    pub input: u64,
    pub output: u64,
    pub steps: usize,
    pub reports: usize,
    estimate: f64,
    unpriced: bool,
}

impl Totals {
    pub fn merge(&mut self, other: &Self) {
        self.retries += other.retries;
        self.waited_ms += other.waited_ms;
        self.input += other.input;
        self.output += other.output;
        self.steps += other.steps;
        self.reports += other.reports;
        self.estimate += other.estimate;
        self.unpriced |= other.unpriced || other.steps != other.reports;
    }

    pub(super) fn add(&mut self, event: &AgentEvent, price: Option<Pricing>) {
        match event {
            AgentEvent::Turn(TurnEvent::ProviderRetried { waited_ms, .. }) => {
                self.retries += 1;
                self.waited_ms += waited_ms;
            }
            AgentEvent::Turn(TurnEvent::StepStarted { .. }) => self.steps += 1,
            // Completed carries cumulative usage, including these same responses.
            AgentEvent::Usage { usage, .. }
            | AgentEvent::Turn(TurnEvent::StepRejected {
                usage: Some(usage), ..
            }) => {
                self.reports += 1;
                self.input += u64::from(usage.input_tokens);
                self.output += u64::from(usage.output_tokens);
                if let Some(price) = price {
                    self.estimate += (f64::from(usage.input_tokens) * price.input_per_million
                        + f64::from(usage.output_tokens) * price.output_per_million)
                        / 1_000_000.;
                } else {
                    self.unpriced = true;
                }
            }
            _ => {}
        }
    }

    pub fn cost(&self) -> Option<f64> {
        (!self.unpriced && self.steps > 0 && self.steps == self.reports).then_some(self.estimate)
    }
}

pub(super) fn pricing(model: &str) -> Option<Pricing> {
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
                        incomplete: damaged != 0 || parent.is_some(),
                        total: Totals {
                            unpriced: damaged != 0 || parent.is_some(),
                            ..Default::default()
                        },
                        ..Default::default()
                    });
                    tasks.len() - 1
                });
            let unpriced = tasks[task].incomplete;
            tasks[task]
                .models
                .entry(model.clone())
                .or_default()
                .unpriced |= unpriced;
            turns.insert(key, (task, pricing(model), Some(model.as_str())));
            continue;
        }
        let (index, price, model) = turns.entry(key).or_insert_with(|| {
            tasks.push(TaskUsage {
                incomplete: true,
                total: Totals {
                    unpriced: true,
                    ..Default::default()
                },
                ..Default::default()
            });
            (tasks.len() - 1, None, None)
        });
        let index = *index;
        let task = &mut tasks[index];
        if let AgentEvent::Turn(TurnEvent::StepStarted {
            model: Some(selected),
            ..
        }) = &e.event
            && *model != Some(selected.as_str())
        {
            *price = pricing(selected);
            *model = Some(selected.as_str());
            task.models.entry(selected.clone()).or_default().unpriced |= task.incomplete;
        }
        let (price, model) = (*price, *model);
        if let AgentEvent::Tool(ToolEvent::Started { call_id, .. }) = &e.event {
            calls.insert((e.agent_id, *call_id), index);
        }
        task.total.add(&e.event, price);
        if let Some(model) = model {
            task.models.get_mut(model).unwrap().add(&e.event, price);
        }
    }
    Tasks {
        usage: tasks,
        indices: turns.into_iter().map(|(key, (i, _, _))| (key, i)).collect(),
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
        let step = || {
            AgentEvent::Turn(TurnEvent::StepStarted {
                index: 1,
                model: None,
            })
        };
        let usage = Usage {
            input_tokens: 1_000_000,
            output_tokens: 100_000,
            ..Default::default()
        };
        let events = [
            event(root, context("deepseek/deepseek-v4-flash:responses", None)),
            event(root, step()),
            event(
                root,
                AgentEvent::Usage {
                    usage,
                    breakdown: None,
                },
            ),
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
            event(
                child,
                AgentEvent::Usage {
                    usage,
                    breakdown: None,
                },
            ),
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
        let task = &result.usage[0].total;
        let models = &result.usage[0].models;
        assert_eq!(models.len(), 2);
        assert_eq!(models["deepseek/deepseek-v4-pro"].input, 1_000_000);
        assert!((models.values().map(|m| m.cost().unwrap()).sum::<f64>() - 3.668).abs() < 1e-9);
        let switched = tasks(
            &[
                events[0].clone(),
                events[1].clone(),
                events[2].clone(),
                event(
                    root,
                    AgentEvent::Turn(TurnEvent::StepStarted {
                        index: 2,
                        model: Some("deepseek/deepseek-v4-pro".into()),
                    }),
                ),
                event(
                    root,
                    AgentEvent::Usage {
                        usage,
                        breakdown: None,
                    },
                ),
            ],
            0,
        );
        assert_eq!(switched.usage.len(), 1);
        assert_eq!(switched.usage[0].total.cost(), task.cost());
        assert_eq!(
            switched.usage[0].models["deepseek/deepseek-v4-pro"].input,
            1_000_000
        );
        let mut retried = events.to_vec();
        retried.push(event(
            child,
            AgentEvent::Turn(TurnEvent::ProviderRetried {
                retry: 1,
                waited_ms: 250,
                status: Some(429),
            }),
        ));
        let retry = tasks(&retried, 0);
        assert_eq!(retry.usage[0].total.retries, 1);
        assert_eq!(
            retry.usage[0].models["deepseek/deepseek-v4-pro"].waited_ms,
            250
        );
        assert_eq!(retry.usage[0].total.cost(), task.cost());
        assert_eq!((task.input, task.output), (2_000_000, 200_000));
        assert!((task.cost().unwrap() - 3.668).abs() < 1e-9);
        assert_eq!(tasks(&events, 1).usage[0].total.cost(), None);
        assert_eq!(tasks(&events[..6], 0).usage[0].total.cost(), None);
        assert_eq!(tasks(&events[4..], 0).usage[0].total.cost(), None);
    }
}
