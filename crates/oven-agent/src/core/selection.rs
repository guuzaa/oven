use oven_llm::{ModelId, ReasoningEffort};
use oven_proto::AgentMode;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModeSpec {
    pub mode: AgentMode,
    pub instructions: String,
    pub offer_plan_tools: bool,
    pub tools: Option<Vec<String>>,
}

pub type ModelSelection = (ModelId, Option<ReasoningEffort>);

/// An owned snapshot. Changing the next request never changes one in progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    mode: AgentMode,
    modes: Option<Arc<Vec<ModeSpec>>>,
    model: ModelId,
    reasoning_effort: Option<ReasoningEffort>,
}

impl Selection {
    pub fn new(mode: AgentMode, model: ModelId, reasoning_effort: Option<ReasoningEffort>) -> Self {
        Self {
            mode,
            modes: None,
            model,
            reasoning_effort,
        }
    }

    pub fn with_modes(mut self, modes: Vec<ModeSpec>) -> Self {
        self.mode = modes.first().map_or(AgentMode::Agent, |m| m.mode);
        self.modes = Some(Arc::new(modes));
        self
    }

    pub fn modes(&self) -> Vec<AgentMode> {
        self.modes.as_ref().map_or_else(
            || vec![AgentMode::Agent, AgentMode::Plan, AgentMode::Ask],
            |modes| modes.iter().map(|m| m.mode).collect(),
        )
    }

    pub(crate) fn mode_spec(&self) -> Option<&ModeSpec> {
        self.modes.as_ref()?.iter().find(|m| m.mode == self.mode)
    }

    pub(crate) fn allows(&self, name: &str) -> bool {
        match self.mode_spec() {
            Some(mode) => mode
                .tools
                .as_ref()
                .is_none_or(|tools| tools.iter().any(|t| t == name)),
            None => self.modes.is_none() && !matches!(self.mode, AgentMode::Custom(_)),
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
