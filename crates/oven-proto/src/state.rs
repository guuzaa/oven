//! What the system is now.
//!
//! The state a frontend reads is split in two. [`AppLevels`] is small and
//! changes constantly — the phase, the mode, the model, the checklist — so a
//! frontend keeps it current from a stream of updates. [`AppState`] is the
//! whole picture, the conversation included, and is what a frontend reads
//! once when it connects.

use std::collections::BTreeMap;
use std::sync::Arc;

use oven_llm::{
    ContextBreakdown, EffortSupport, Message, ModelId, ProviderKind, ProviderName, ReasoningEffort,
    Usage, model_support,
};
use serde::{Deserialize, Serialize};

use crate::{AgentId, AgentMode, NodeInfo, QueuedInputView, TodoList};

/// Metadata travels with the message even across rewinds and compaction.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub message: Arc<Message>,
    pub timestamp: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<Arc<str>>,
    pub thinking_ms: Option<u64>,
}

/// Metadata only. A client never needs a QuickJS handle or plugin source to render a list.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginInfo {
    pub id: String,
    /// Display metadata retained when the plugin's commands are unregistered.
    #[serde(default)]
    pub description: String,
    pub origin: String,
    pub digest: String,
    pub capabilities: Vec<String>,
    pub generation: Option<u64>,
    pub commands: Vec<(String, String)>,
    /// Approved command name and Desktop panel title.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panels: Vec<(String, String)>,
    /// Completion-only entries, stored as "command subcommand" and description.
    #[serde(default)]
    pub subcommands: Vec<(String, String)>,
    pub tools: Vec<String>,
    #[serde(default)]
    pub hooks: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginReview {
    #[serde(default)]
    pub display_only: bool,
    pub text: String,
    pub action: Option<String>,
}

/// Native progress displayed alongside the corresponding plain workflow label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginProgress {
    pub current: u32,
    pub total: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Stable plugin order keeps the same workflow in view across updates.
pub fn workflow_label(status: &std::collections::BTreeMap<String, String>) -> String {
    status
        .iter()
        .map(|(id, stage)| format!("{id} · {stage}"))
        .collect::<Vec<_>>()
        .join("  |  ")
}

/// A single event being observed by this live session. The path is
/// workspace-relative. Deadlines are milliseconds since the Unix epoch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchInfo {
    pub id: u64,
    pub event: WatchEvent,
    pub path: Option<String>,
    pub deadline_ms: u64,
    pub ready: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchEvent {
    Change,
    Create,
    Remove,
    After,
}

/// The whole published state: the levels, plus the conversation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppState {
    #[serde(default)]
    pub modes: Arc<Vec<AgentMode>>,
    #[serde(default)]
    pub plugins: Arc<Vec<PluginInfo>>,
    #[serde(default)]
    pub bundled_commands: Arc<Vec<(String, String)>>,
    #[serde(default)]
    pub plugin_status: Arc<std::collections::BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub plugin_progress: Arc<BTreeMap<String, PluginProgress>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_review: Option<Arc<PluginReview>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_notice: Option<Arc<String>>,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub pending_request: Option<(crate::TurnId, crate::AgentEvent)>,
    #[serde(default)]
    pub queued_inputs: Arc<Vec<QueuedInputView>>,
    pub levels: AppLevels,
    /// Sorted indices of preview-only messages on a paged desktop connection.
    #[serde(default, skip_serializing_if = "<[usize]>::is_empty")]
    pub deferred_history: Arc<[usize]>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub turn_changes: crate::ChangeIndex,
    pub history: Arc<[HistoryEntry]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PtcIsolation {
    System,
    Process,
}

/// Everything about the system that is not the conversation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppLevels {
    /// Isolation of the PTC tool mounted in this runtime. Absent on older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ptc_isolation: Option<PtcIsolation>,
    #[serde(default)]
    pub permissions: crate::PermissionState,
    pub phase: AppPhase,
    /// The conversation driver. Every other agent a view sees is a subagent,
    /// which is how an event is routed to the transcript it belongs to.
    pub agent_id: AgentId,
    /// Subagents in spawn order, mirrored from the registry. Shared, so
    /// publishing state and telling the frontend it moved cost a refcount
    /// rather than a copy of every subagent.
    pub subagents: Arc<Vec<NodeInfo>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub watches: Arc<Vec<WatchInfo>>,
    /// Only manual completions produce a desktop alert. Never infer one from
    /// arbitrary plugin notification text or the disappearance of a stopped row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_manual_watch: Option<u64>,
    #[serde(default)]
    pub watch_available: bool,
    pub mode: AgentMode,
    #[serde(default)]
    pub planning: bool,
    #[serde(default)]
    pub ask_restricted: bool,
    pub model: String,
    pub reasoning_effort: Option<ReasoningEffort>,
    /// The active provider, without its credentials.
    pub provider: ProviderView,
    pub configured_providers: Vec<String>,
    /// Explicit declarations only. Effective model capabilities also include
    /// inherited defaults, catalog entries and live discovery.
    #[serde(default)]
    pub provider_settings: Arc<BTreeMap<String, ProviderSettings>>,
    pub todos: TodoList,
    pub last_turn_usage: Usage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_breakdown: Option<ContextBreakdown>,
    /// Tokens of the last response in the current turn that the context holds:
    /// its input plus the output that joins the history. Zero until a turn
    /// completes.
    pub context_tokens: u32,
    /// Context window of the active model, when known.
    pub context_window: Option<u32>,
    pub session: SessionState,
    pub models: Vec<ModelChoice>,
}

impl AppLevels {
    pub fn effort_support(&self) -> EffortSupport {
        let active = ModelId::without_variant(&self.model);
        if let Some(choice) = self.models.iter().find(|choice| choice.id == active) {
            return choice.effort_support.clone();
        }
        let model = ModelId::from(active);
        model
            .vendor()
            .map(|name| model_support(&ProviderName::from(name), model.wire_id()))
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternate_urls: Vec<String>,
    pub protocol: Option<ProviderKind>,
    pub reasoning: Option<EffortSupport>,
    pub models: BTreeMap<String, ModelSettings>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSettings {
    pub reasoning: Option<EffortSupport>,
    pub context_window: Option<u32>,
    pub max_output_tokens: Option<u32>,
}

/// One model the app can run, as a frontend sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelChoice {
    /// None when the runtime cannot resolve this model's image capability.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_vision: Option<bool>,
    /// The model slug, e.g. `deepseek/deepseek-v4-flash`.
    pub id: String,
    /// The vendor that serves it.
    pub provider: String,
    /// What the model can express: the levels it takes, or that it only has
    /// a switch. A frontend picks its reasoning effort from this, so the
    /// choice can never name a level the model does not have.
    pub effort_support: EffortSupport,
}

/// The active provider as a frontend may see it.
///
/// The API key never crosses the protocol boundary: a frontend is told
/// whether one is configured, not what it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderView {
    pub name: Option<String>,
    pub model: Option<String>,
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternate_urls: Vec<String>,
    pub protocol: Option<ProviderKind>,
    /// Whether a usable API key is configured.
    pub has_api_key: bool,
    pub reasoning_effort: Option<ReasoningEffort>,
}

impl ProviderView {
    pub fn needs_setup(&self) -> bool {
        if self
            .protocol
            .or_else(|| self.name.as_deref().and_then(ProviderKind::local_preset))
            .is_some_and(|kind| kind.local_url().is_some())
        {
            return self.model.as_deref().is_none_or(|m| m.trim().is_empty());
        }
        !self.has_api_key
    }
}

impl AppState {
    pub fn remove_plugin_status(&mut self, id: &str) -> bool {
        let removed = Arc::make_mut(&mut self.plugin_status).remove(id).is_some();
        Arc::make_mut(&mut self.plugin_progress)
            .remove(id)
            .is_some()
            || removed
    }

    pub fn clear_plugin_status(&mut self) -> bool {
        if self.plugin_status.is_empty() && self.plugin_progress.is_empty() {
            return false;
        }
        self.plugin_status = Default::default();
        self.plugin_progress = Default::default();
        true
    }

    /// Older servers may still include policy names in their mode list.
    pub fn primary_modes(&self) -> Arc<Vec<AgentMode>> {
        if self.modes.iter().all(|m| m.is_primary()) {
            self.modes.clone()
        } else {
            Arc::new(
                self.modes
                    .iter()
                    .copied()
                    .filter(|m| m.is_primary())
                    .collect(),
            )
        }
    }

    pub fn has_bundled_command(&self, name: &str) -> bool {
        self.bundled_commands.iter().any(|(cmd, _)| cmd == name)
    }

    /// The conversation with its record timestamps and thinking durations,
    /// sharing the agent's messages so a transcript re-seed does not copy
    /// every message.
    pub fn history_timed_shared(&self) -> Vec<(Arc<Message>, u64, Option<u64>)> {
        self.history
            .iter()
            .map(|entry| (entry.message.clone(), entry.timestamp, entry.thinking_ms))
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AppPhase {
    Idle,
    /// A queued input is being prepared before a cancellable turn exists.
    Preparing,
    Running {
        turn_id: crate::TurnId,
    },
    /// The turn is blocked on the user: a tool approval, the loop limit or a
    /// question. What it is waiting for reaches a frontend as the agent event
    /// that announced it.
    Awaiting {
        turn_id: crate::TurnId,
    },
    Cancelling {
        turn_id: crate::TurnId,
    },
    /// The history is being summarized. Cancel aborts the summary request
    /// and leaves the session as it was.
    Compacting {
        id: crate::TurnId,
    },
    /// The agent has finished. Its history is being committed.
    Finishing,
    ShuttingDown,
}

impl AppPhase {
    pub fn turn_id(&self) -> Option<crate::TurnId> {
        match self {
            Self::Running { turn_id }
            | Self::Awaiting { turn_id }
            | Self::Cancelling { turn_id } => Some(*turn_id),
            Self::Idle
            | Self::Preparing
            | Self::Finishing
            | Self::Compacting { .. }
            | Self::ShuttingDown => None,
        }
    }

    pub fn is_idle(&self) -> bool {
        matches!(self, Self::Idle)
    }

    /// Whether the driver is occupied, so a frontend shows itself busy.
    pub fn is_active(&self) -> bool {
        matches!(
            self,
            Self::Preparing
                | Self::Running { .. }
                | Self::Awaiting { .. }
                | Self::Cancelling { .. }
                | Self::Compacting { .. }
                | Self::Finishing
        )
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive: Option<crate::ContextArchive>,
    /// Shared sessions can be joined before they have a durable history.
    pub id: Option<String>,
    #[serde(default)]
    pub persisted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Another client owns the writer. This view follows persisted history.
    #[serde(default)]
    pub read_only: bool,
}

/// Why the conversation history was replaced, so a view can rebuild itself
/// and tell a rewind from a `/clear`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryChangeReason {
    /// Esc rewind truncated the last turn.
    Rewound,
    /// `/clear` dropped the conversation.
    Cleared,
    /// `/compact` or auto-compaction replaced it with a summary.
    Compacted,
    /// History was replaced by something outside a known command.
    External,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_phase_survives_the_wire() {
        let phase = AppPhase::Running {
            turn_id: crate::TurnId(3),
        };
        let json = serde_json::to_string(&phase).unwrap();
        assert_eq!(json, r#"{"kind":"running","turn_id":3}"#);
        assert_eq!(serde_json::from_str::<AppPhase>(&json).unwrap(), phase);
    }

    #[test]
    fn a_provider_view_holds_no_credential() {
        let view = ProviderView {
            name: Some("deepseek".into()),
            has_api_key: true,
            ..ProviderView::default()
        };
        let json = serde_json::to_string(&view).unwrap();
        let fields: serde_json::Value = serde_json::from_str(&json).unwrap();
        let fields = fields.as_object().unwrap();
        assert!(
            !fields.contains_key("api_key"),
            "the credential must never reach the wire: {json}"
        );
        assert_eq!(
            fields.get("has_api_key"),
            Some(&serde_json::Value::Bool(true))
        );
        assert!(!view.needs_setup());
    }

    #[test]
    fn the_state_survives_the_wire() {
        let state = AppState {
            modes: Arc::new(vec![
                AgentMode::Agent,
                AgentMode::Plan,
                AgentMode::Ask,
                AgentMode::Ptc,
            ]),
            plugins: Default::default(),
            bundled_commands: Default::default(),
            plugin_review: None,
            plugin_notice: None,
            plugin_status: Default::default(),
            plugin_progress: Default::default(),
            revision: 7,
            pending_request: None,
            queued_inputs: Default::default(),
            levels: AppLevels {
                ptc_isolation: None,
                permissions: Default::default(),
                phase: AppPhase::Idle,
                agent_id: AgentId(1),
                subagents: Arc::new(Vec::new()),
                watches: Arc::default(),
                last_manual_watch: None,
                watch_available: true,
                mode: AgentMode::Agent,
                planning: false,
                ask_restricted: false,
                model: "deepseek-chat".into(),
                reasoning_effort: None,
                provider: ProviderView::default(),
                configured_providers: vec!["deepseek".into()],
                provider_settings: Default::default(),
                todos: TodoList::default(),
                last_turn_usage: Usage::default(),
                context_breakdown: None,
                context_tokens: 0,
                context_window: None,
                session: SessionState::default(),
                models: vec![ModelChoice {
                    supports_vision: None,
                    id: "deepseek-chat".into(),
                    provider: "DeepSeek".into(),
                    effort_support: EffortSupport::Unknown,
                }],
            },
            turn_changes: Default::default(),
            deferred_history: Arc::default(),
            history: Arc::from([HistoryEntry {
                model: None,
                message: Arc::new(Message::user_text("hi")),
                timestamp: 1,
                thinking_ms: None,
            }]),
        };
        let json = serde_json::to_string(&state).unwrap();
        let decoded: AppState = serde_json::from_str(&json).unwrap();
        assert!(!json.contains("ptc_isolation"));
        assert_eq!(decoded.levels.ptc_isolation, None);
        for isolation in [PtcIsolation::System, PtcIsolation::Process] {
            let mut levels = decoded.levels.clone();
            levels.ptc_isolation = Some(isolation);
            let payload = serde_json::to_string(&levels).unwrap();
            let levels: AppLevels = serde_json::from_str(&payload).unwrap();
            assert_eq!(levels.ptc_isolation, Some(isolation));
        }
        assert_eq!(decoded.levels.model, "deepseek-chat");
        assert_eq!(decoded.levels.phase, AppPhase::Idle);
        assert_eq!(decoded.levels.configured_providers, vec!["deepseek"]);
        assert_eq!(decoded.history.len(), 1);
        assert_eq!(decoded.history[0].timestamp, 1);
        assert_eq!(decoded.revision, 7);
        assert_eq!(
            decoded.primary_modes().as_slice(),
            &[AgentMode::Agent, AgentMode::Ptc]
        );
        assert!(Arc::ptr_eq(&state.history, &state.clone().history));
        assert!(decoded.levels.watch_available);
        let mut older = serde_json::to_value(&state).unwrap();
        let levels = older["levels"].as_object_mut().unwrap();
        assert!(!levels.contains_key("watches"));
        levels.remove("watch_available");
        assert!(older.get("plugin_progress").is_none());
        let older: AppState = serde_json::from_value(older).unwrap();
        assert!(!older.levels.watch_available);
        assert!(older.levels.watches.is_empty());
        assert_eq!(older.levels.last_manual_watch, None);
        assert!(older.plugin_progress.is_empty());

        let mut active = state;
        active.levels.watches = Arc::new(vec![WatchInfo {
            id: 1,
            event: WatchEvent::Create,
            path: Some("report.txt".into()),
            deadline_ms: 1_000,
            ready: true,
        }]);
        let progress = PluginProgress {
            current: 1,
            total: 3,
            detail: Some("Check output".into()),
        };
        Arc::make_mut(&mut active.plugin_status).insert("review".into(), "Checking".into());
        Arc::make_mut(&mut active.plugin_progress).insert("review".into(), progress);
        let mut restored: AppState =
            serde_json::from_slice(&serde_json::to_vec(&active).unwrap()).unwrap();
        assert_eq!(restored.levels.watches, active.levels.watches);
        assert_eq!(restored.plugin_progress, active.plugin_progress);
        assert!(restored.remove_plugin_status("review"));
        assert!(restored.plugin_status.is_empty() && restored.plugin_progress.is_empty());
        assert_eq!(restored.levels.watches, active.levels.watches);
    }
}
