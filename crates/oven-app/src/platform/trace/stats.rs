use oven_proto::{AgentEvent, AgentEventEnvelope, ToolEvent, ToolResult, TurnEvent};
use std::collections::{BTreeSet, HashMap};

/// Counts are per event. Completed turn usage is cumulative and must not
/// be added to the individual provider responses again.
#[derive(Default)]
pub struct TraceStats {
    pub models: BTreeSet<String>,
    pub turns: usize,
    pub steps: usize,
    pub tools: usize,
    pub failed_tools: usize,
    pub failed_turns: usize,
    pub cancelled: usize,
    pub retries: usize,
    pub waited_ms: u64,
    pub input: u64,
    pub output: u64,
    pub provider_ms: u64,
    pub tool_ms: u64,
    pub elapsed_ms: u64,
}

impl TraceStats {
    pub(crate) fn count(&mut self, event: &AgentEvent) {
        match event {
            AgentEvent::Turn(TurnEvent::Context { model, .. }) => {
                self.models.insert(model.clone());
            }
            AgentEvent::Turn(TurnEvent::Started) => self.turns += 1,
            AgentEvent::Turn(TurnEvent::StepStarted { model, .. }) => {
                self.steps += 1;
                if let Some(model) = model {
                    self.models.insert(model.clone());
                }
            }
            AgentEvent::Turn(TurnEvent::Failed { .. }) => self.failed_turns += 1,
            AgentEvent::Turn(TurnEvent::Cancelled { .. }) => self.cancelled += 1,
            AgentEvent::Turn(TurnEvent::ProviderRetried { waited_ms, .. }) => {
                self.retries += 1;
                self.waited_ms = self.waited_ms.saturating_add(*waited_ms);
            }
            AgentEvent::Tool(ToolEvent::Started { .. }) => self.tools += 1,
            AgentEvent::Tool(ToolEvent::Finished {
                result: ToolResult::Failed { .. } | ToolResult::Rejected { .. },
                ..
            }) => self.failed_tools += 1,
            AgentEvent::Usage { usage, .. }
            | AgentEvent::Turn(TurnEvent::StepRejected {
                usage: Some(usage), ..
            }) => {
                self.input += u64::from(usage.input_tokens);
                self.output += u64::from(usage.output_tokens);
            }
            _ => {}
        }
    }

    /// Attribute overlapping work once. A parent task waiting on its child
    /// yields to the child's provider interval. Provider time includes retries.
    pub fn from_events(events: &[AgentEventEnvelope]) -> Self {
        let mut stats = Self::default();
        let mut starts = HashMap::new();
        let mut providers = Vec::new();
        let mut tools = Vec::new();
        let first = events.iter().map(|e| e.elapsed_ms).min().unwrap_or(0);
        for e in events {
            let now = e.elapsed_ms;
            stats.elapsed_ms = stats.elapsed_ms.max(now - first);
            stats.count(&e.event);
            match &e.event {
                AgentEvent::Turn(TurnEvent::StepStarted { index, .. }) => {
                    starts.insert((e.agent_id, e.turn_id, index), now);
                }
                AgentEvent::Turn(
                    TurnEvent::StepFinished {
                        index, provider_ms, ..
                    }
                    | TurnEvent::StepRejected {
                        index, provider_ms, ..
                    },
                ) => {
                    if let Some(start) = starts.remove(&(e.agent_id, e.turn_id, index)) {
                        providers.push((start, now.min(start.saturating_add(*provider_ms))));
                    }
                }
                AgentEvent::Tool(ToolEvent::Finished { duration_ms, .. }) => {
                    tools.push((first.max(now.saturating_sub(*duration_ms)), now));
                }
                _ => {}
            }
        }
        stats.attribute_time(providers, tools);
        stats
    }

    /// Compute wall time for recorded or still-open intervals on the same clock.
    pub fn attribute_time(&mut self, mut providers: Vec<(u64, u64)>, mut tools: Vec<(u64, u64)>) {
        self.provider_ms = covered(&mut providers);
        tools.extend(providers);
        self.tool_ms = covered(&mut tools) - self.provider_ms;
    }

    pub fn counts(&self) -> String {
        let mut fields = vec![
            format!(
                "{} turn{}",
                self.turns,
                if self.turns == 1 { "" } else { "s" }
            ),
            format!(
                "{} step{}",
                self.steps,
                if self.steps == 1 { "" } else { "s" }
            ),
            format!(
                "{} tool{}",
                self.tools,
                if self.tools == 1 { "" } else { "s" }
            ),
        ];
        if self.failed_turns > 0 {
            fields.push(format!("turns failed {}", self.failed_turns));
        }
        if self.cancelled > 0 {
            fields.push(format!("turns cancelled {}", self.cancelled));
        }
        if self.failed_tools > 0 {
            fields.push(format!("tools failed/rejected {}", self.failed_tools));
        }
        if self.retries > 0 {
            fields.push(format!(
                "{} {}",
                self.retries,
                if self.retries == 1 {
                    "retry"
                } else {
                    "retries"
                }
            ));
        }
        fields.push(format!("{} in, {} out", self.input, self.output));
        fields.join(" · ")
    }
}

fn covered(intervals: &mut [(u64, u64)]) -> u64 {
    intervals.sort_unstable();
    let mut end = 0;
    let mut total = 0;
    for &(start, stop) in intervals.iter() {
        total += stop.saturating_sub(start.max(end));
        end = end.max(stop);
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use oven_proto::{AgentId, StepStop, ToolCallId, TurnId};

    #[test]
    fn trace_time_excludes_provider_overlap_and_retries_are_included() {
        let event = |elapsed_ms, event| AgentEventEnvelope {
            agent_id: AgentId(1),
            turn_id: TurnId(1),
            at: 0,
            elapsed_ms,
            event,
        };
        let stats = TraceStats::from_events(&[
            event(
                100,
                AgentEvent::Turn(TurnEvent::StepStarted {
                    index: 1,
                    model: None,
                }),
            ),
            event(
                120,
                AgentEvent::Turn(TurnEvent::ProviderRetried {
                    retry: 1,
                    waited_ms: 10,
                    status: None,
                }),
            ),
            event(
                180,
                AgentEvent::Tool(ToolEvent::Finished {
                    call_id: ToolCallId(1),
                    name: "task".into(),
                    result: ToolResult::Cancelled,
                    detail: None,
                    duration_ms: 60,
                }),
            ),
            event(
                200,
                AgentEvent::Turn(TurnEvent::StepFinished {
                    index: 1,
                    stop: StepStop::ToolUse,
                    sources: Vec::new(),
                    provider_ms: 40,
                }),
            ),
        ]);
        assert_eq!(
            (
                stats.elapsed_ms,
                stats.provider_ms,
                stats.tool_ms,
                stats.waited_ms
            ),
            (100, 40, 40, 10)
        );
    }

    #[test]
    fn nested_and_parallel_intervals_count_once() {
        assert_eq!(
            super::covered(&mut [(20, 50), (10, 40), (12, 15), (80, 90)]),
            50
        );
    }
}
