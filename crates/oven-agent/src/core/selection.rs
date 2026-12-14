use oven_llm::{ModelId, ReasoningEffort};
use oven_proto::AgentMode;

pub type ModelSelection = (ModelId, Option<ReasoningEffort>);

/// An owned snapshot. Changing the next request never changes one in progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    mode: AgentMode,
    model: ModelId,
    reasoning_effort: Option<ReasoningEffort>,
}

impl Selection {
    pub fn new(mode: AgentMode, model: ModelId, reasoning_effort: Option<ReasoningEffort>) -> Self {
        Self {
            mode,
            model,
            reasoning_effort,
        }
    }

    pub fn mode(&self) -> AgentMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: AgentMode) {
        self.mode = mode;
    }

    pub fn model(&self) -> ModelSelection {
        (self.model.clone(), self.reasoning_effort)
    }

    pub fn set_model(&mut self, model: ModelId) {
        self.model = model;
    }

    pub fn set_reasoning_effort(&mut self, effort: Option<ReasoningEffort>) {
        self.reasoning_effort = effort;
    }

    pub fn switch_model(&mut self, model: ModelId, effort: Option<ReasoningEffort>) {
        self.model = model;
        self.reasoning_effort = effort;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_flight_snapshot_is_independent() {
        let selection = Selection::new(AgentMode::Agent, ModelId::new("a"), None);
        let mut next = selection.clone();
        next.set_mode(AgentMode::Plan);
        next.switch_model(ModelId::new("b"), Some(ReasoningEffort::Low));
        assert_eq!(selection.mode(), AgentMode::Agent);
        assert_eq!(selection.model(), (ModelId::new("a"), None));
    }
}
