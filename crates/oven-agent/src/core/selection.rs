use oven_llm::{ModelId, ReasoningEffort};
use oven_proto::{APPLY_EDITS, AgentMode, PTC_TOOL, ToolAccess, ToolPermission};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModeSpec {
    pub mode: AgentMode,
    pub instructions: String,
    pub offer_plan_tools: bool,
    pub tools: Option<Vec<String>>,
}

pub type ModelSelection = (ModelId, Option<ReasoningEffort>);

/// A read-only project identity and decision check supplied by the app.
/// Clones of a selection share the same ticket, including delegated turns.
#[derive(Clone, Default)]
pub struct ProjectGuard(Option<Arc<dyn Fn() -> bool + Send + Sync>>);

impl ProjectGuard {
    pub fn new(current: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        Self(Some(Arc::new(current)))
    }

    pub fn current(&self) -> bool {
        self.0.as_ref().is_none_or(|check| check())
    }
}

impl std::fmt::Debug for ProjectGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ProjectGuard")
    }
}

impl PartialEq for ProjectGuard {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(left), Some(right)) => Arc::ptr_eq(left, right),
            (None, None) => true,
            _ => false,
        }
    }
}
impl Eq for ProjectGuard {}

/// An owned snapshot. Changing the next request never changes one in progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    project: ProjectGuard,
    mode: AgentMode,
    ask: bool,
    planning: bool,
    can_plan: bool,
    epoch: u64,
    permissions: oven_proto::PermissionSettings,
    modes: Option<Arc<Vec<ModeSpec>>>,
    inherited_tools: Option<Vec<String>>,
    model: ModelId,
    reasoning_effort: Option<ReasoningEffort>,
}

impl Selection {
    pub fn new(mode: AgentMode, model: ModelId, reasoning_effort: Option<ReasoningEffort>) -> Self {
        Self {
            project: ProjectGuard::default(),
            mode,
            modes: None,
            inherited_tools: None,
            ask: false,
            planning: false,
            can_plan: false,
            epoch: 0,
            permissions: Default::default(),
            model,
            reasoning_effort,
        }
    }

    pub fn with_project(mut self, project: ProjectGuard) -> Self {
        self.project = project;
        self
    }

    pub fn project(&self) -> &ProjectGuard {
        &self.project
    }

    pub fn with_modes(mut self, mut modes: Vec<ModeSpec>) -> Self {
        if let Some(first) = modes.first() {
            self.ask |= first.mode == AgentMode::Ask;
            self.planning |= first.mode == AgentMode::Plan;
            if !modes.iter().any(|m| m.mode.is_primary()) {
                modes[0].mode = AgentMode::Agent;
            }
        }
        modes.retain(|m| m.mode.is_primary());
        self.mode = modes.first().map_or(AgentMode::Agent, |m| m.mode);
        self.modes = Some(Arc::new(modes));
        self
    }

    pub fn modes(&self) -> Vec<AgentMode> {
        self.modes.as_ref().map_or_else(
            || vec![AgentMode::Agent],
            |modes| modes.iter().map(|m| m.mode).collect(),
        )
    }

    pub(crate) fn mode_spec(&self) -> Option<&ModeSpec> {
        self.modes.as_ref()?.iter().find(|m| m.mode == self.mode)
    }

    pub(crate) fn allows(&self, name: &str) -> bool {
        if matches!(name, PTC_TOOL | APPLY_EDITS) && self.mode != AgentMode::Ptc {
            return false;
        }
        if self.mode == AgentMode::Ptc && matches!(name, "file_read" | "glob" | "grep") {
            return false;
        }
        self.permits(name)
    }

    /// A child keeps the intersection even across idle periods and follow-ups.
    /// Only its own role supplies tools. A parent can remove, never add them.
    pub fn restrict_child(&mut self, parent: &Selection, read_only: bool) {
        use oven_proto::{ApprovalMode, PermissionProfile as P};
        self.project.clone_from(&parent.project);
        let mut p = parent.permissions();
        if p.profile == P::Legacy && self.permissions.profile == P::Legacy {
            return;
        }
        if read_only || self.permissions.profile == P::ReadOnly || parent.ask() {
            p.profile = P::ReadOnly;
        } else if p.profile == P::Limited || self.permissions.profile == P::FilesOnly {
            p.profile = P::FilesOnly;
        } else if !p.restricted() {
            p.profile = P::Workspace;
        }
        p.approval = ApprovalMode::Never;
        p.allow_host_exception = false;
        if let Some(tools) = parent.mode_spec().and_then(|m| m.tools.as_ref()) {
            match &mut self.inherited_tools {
                Some(old) => old.retain(|t| tools.contains(t)),
                None => self.inherited_tools = Some(tools.clone()),
            }
        }
        self.set_permissions(p);
    }

    pub(crate) fn permits(&self, name: &str) -> bool {
        if self
            .inherited_tools
            .as_ref()
            .is_some_and(|tools| !tools.iter().any(|t| t == name))
        {
            return false;
        }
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
        if self.mode != mode {
            self.epoch += 1;
        }
        self.mode = mode;
    }

    pub fn planning(&self) -> bool {
        self.planning || self.mode == AgentMode::Plan
    }
    pub fn ask(&self) -> bool {
        self.ask || self.mode == AgentMode::Ask
    }
    pub fn with_planning(mut self, available: bool) -> Self {
        self.can_plan = available;
        self
    }
    pub fn set_planning(&mut self, enabled: bool) -> Result<(), String> {
        if enabled && self.modes.is_some() && !self.can_plan {
            return Err("planning requires todo_write".into());
        }
        if self.planning != enabled {
            self.epoch += 1;
        }
        self.planning = enabled;
        Ok(())
    }
    pub fn set_ask(&mut self, enabled: bool) {
        if self.ask != enabled {
            self.epoch += 1;
        }
        self.ask = enabled;
    }
    pub fn permissions(&self) -> oven_proto::PermissionSettings {
        self.permissions
    }
    pub fn set_permissions(&mut self, settings: oven_proto::PermissionSettings) {
        self.permissions = settings;
        self.epoch += 1;
    }
    /// Project the live policy onto this step without changing the epoch
    /// used to validate replies against the controller's policy.
    pub(crate) fn restrict_review(&mut self, interactive_agent: bool) {
        use oven_proto::PermissionProfile::{FilesOnly, Limited};
        if self.permissions.profile == Limited
            && (!interactive_agent || self.ask() || self.planning())
        {
            self.permissions.profile = FilesOnly;
        }
    }
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub(crate) fn offer_plan_tools(&self) -> bool {
        self.planning() || self.mode_spec().is_some_and(|s| s.offer_plan_tools)
    }
    pub(crate) fn tool_access(&self, permission: ToolPermission) -> ToolAccess {
        use oven_proto::PermissionProfile::*;
        match (self.permissions.profile, permission) {
            (
                ReadOnly,
                ToolPermission::Write | ToolPermission::Execute | ToolPermission::External,
            )
            | (FilesOnly, ToolPermission::Execute)
            | (Workspace | FilesOnly | Limited | FullAccess, ToolPermission::External) => {
                return ToolAccess::Hidden;
            }
            (Workspace | Limited, ToolPermission::Execute) => return ToolAccess::RequiresApproval,
            _ => {}
        }
        if self.ask() {
            AgentMode::Ask.tool_access(permission)
        } else {
            self.mode.tool_access(permission)
        }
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
    fn legacy_policies_stay_secondary_across_primary_switches() {
        use AgentMode::{Agent, Ask, Plan, Ptc};
        let specs = [Ask, Agent, Plan, Ptc].map(|mode| ModeSpec {
            mode,
            tools: None,
            instructions: String::new(),
            offer_plan_tools: false,
        });
        let mut selection = Selection::new(Agent, ModelId::new("a"), None)
            .with_modes(specs.into())
            .with_planning(true);
        assert_eq!(selection.modes(), [Agent, Ptc]);
        assert_eq!(selection.mode(), Agent);
        assert!(selection.ask());
        selection.set_planning(true).unwrap();
        selection.set_mode(Ptc);
        assert!(selection.planning() && selection.ask());
        selection.set_ask(false);
        assert!(selection.planning() && !selection.ask());
    }

    #[test]
    fn in_flight_snapshot_is_independent() {
        let selection = Selection::new(AgentMode::Agent, ModelId::new("a"), None);
        let mut next = selection.clone();
        next.set_mode(AgentMode::Plan);
        next.switch_model(ModelId::new("b"), Some(ReasoningEffort::Low));
        assert_eq!(selection.mode(), AgentMode::Agent);
        assert_eq!(selection.model(), (ModelId::new("a"), None));
    }

    #[test]
    fn child_follow_up_never_restores_removed_capabilities() {
        use oven_proto::{ApprovalMode, PermissionProfile, PermissionSettings};
        let new = || Selection::new(AgentMode::Agent, ModelId::new("mock"), None);
        let mut child = new();
        let mut parent = new().with_modes(vec![ModeSpec {
            mode: AgentMode::Agent,
            instructions: String::new(),
            offer_plan_tools: false,
            tools: Some(vec!["file_read".into(), "task".into()]),
        }]);
        let settings = PermissionSettings {
            profile: PermissionProfile::Workspace,
            allow_host_exception: true,
            ..Default::default()
        };
        parent.set_permissions(settings);
        child.restrict_child(&parent, true);
        let mut broader = new();
        broader.set_permissions(settings);
        child.restrict_child(&broader, false);
        assert!(child.permits("file_read"));
        assert!(!child.permits("bash"));
        assert_eq!(child.permissions().profile, PermissionProfile::ReadOnly);
        assert_eq!(child.permissions().approval, ApprovalMode::Never);
        assert!(!child.permissions().allow_host_exception);
    }
}
