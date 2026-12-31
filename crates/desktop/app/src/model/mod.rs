//! GPUI-independent projection of history and live events.
pub mod diff;
mod history;
mod live;
pub(crate) mod notice;
mod outbox;
pub(crate) use outbox::{Outbox, ReturnedDraft, WaitingMessage};
pub mod outcome;
mod page;
pub use page::Page;
mod projection;
mod prompt;
pub mod timeline;
mod timeline_usage;
pub(crate) mod watch;
use crate::i18n::Caption;
pub use history::{Block, BlockKind, FileChange, History, WorkspaceChanges};
use oven_app::AppLevels;
pub use projection::Projection;
pub use prompt::Prompt;
use std::{sync::Arc, time::Instant};

#[derive(Clone)]
pub struct Frame {
    pub modes: Arc<Vec<oven_app::AgentMode>>,
    pub plugin_status: Arc<std::collections::BTreeMap<String, String>>,
    pub plugin_progress: Arc<std::collections::BTreeMap<String, oven_app::PluginProgress>>,
    pub plugins: Arc<Vec<oven_app::PluginInfo>>,
    pub bundled_commands: Arc<Vec<(String, String)>>,
    pub plugin_review: Option<Arc<oven_app::PluginReview>>,
    pub levels: AppLevels,
    pub history: Arc<History>,
    pub queued_inputs: Arc<Vec<oven_app::QueuedInputView>>,
    pub(crate) outbox: Outbox,
    pub pending: Option<Prompt>,
    pub live: Vec<Arc<Block>>,
    pub trace: timeline::Live,
    pub recovering: bool,
    // Latest provider response in this window. Timings are not persisted in session history.
    pub response: Option<ResponseMetrics>,
    // A new allocation identifies a new occurrence, even for identical messages.
    pub error: Option<Arc<Caption>>,
    pub commands_processed: u64,
    // Command numbers survive coalesced frames and repeated, identical prompts.
    pub failed_submissions: Arc<Vec<u64>>,
    pub awaiting_turn: bool,
    pub end: Option<oven_client::TurnEnd>,
    pub notice: Option<(String, Instant)>,
    pub(crate) earlier_notices: notice::Backlog,
}
impl Frame {
    pub fn guard_context(&self) -> bool {
        self.levels.permissions.settings.guard_context()
    }

    pub fn settled(&self) -> bool {
        self.levels.phase.is_idle() && !self.awaiting_turn && self.queued_inputs.is_empty()
    }

    pub fn has_active_subagents(&self) -> bool {
        self.levels.subagents.iter().any(|n| n.status.is_active())
    }

    pub fn can_detach(&self) -> bool {
        // A read-only peer can still inherit control if the writer exits.
        self.levels.session.read_only
            || self.settled()
                && self.pending.is_none()
                && !self.has_active_subagents()
                && self.levels.watches.is_empty()
    }

    pub fn archived_segments(&self) -> u32 {
        self.levels
            .session
            .archive
            .as_ref()
            .map_or(0, |a| a.segments)
    }

    pub fn metrics(&self) -> ResponseMetrics {
        self.response.unwrap_or(ResponseMetrics {
            usage: self.levels.last_turn_usage,
            breakdown: self.levels.context_breakdown,
            provider_ms: 0,
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct ResponseMetrics {
    pub usage: oven_llm::Usage,
    pub breakdown: Option<oven_llm::ContextBreakdown>,
    pub provider_ms: u64,
}

pub fn session_title(text: &str) -> String {
    text.split(['\r', '\n'])
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("```") && !line.starts_with("~~~"))
        .unwrap_or_default()
        .chars()
        .take(48)
        .collect()
}

#[cfg(test)]
pub(crate) use tests::{agent_event, envelope, history_entry};

#[cfg(test)]
mod tests {
    use super::session_title;
    use oven_app::{AgentEvent, AgentEventEnvelope, AgentId, AppEventKind, HistoryEntry, TurnId};
    use oven_llm::Message;
    use std::sync::Arc;

    pub(crate) fn history_entry(message: Message) -> HistoryEntry {
        HistoryEntry {
            message: Arc::new(message),
            timestamp: 1,
            model: None,
            thinking_ms: None,
        }
    }

    pub(crate) fn envelope(
        agent_id: AgentId,
        turn_id: TurnId,
        at: u64,
        elapsed_ms: u64,
        event: AgentEvent,
    ) -> AgentEventEnvelope {
        AgentEventEnvelope {
            agent_id,
            turn_id,
            at,
            elapsed_ms,
            event,
        }
    }

    pub(crate) fn agent_event(
        agent_id: AgentId,
        turn_id: TurnId,
        at: u64,
        event: AgentEvent,
    ) -> AppEventKind {
        AppEventKind::Agent(envelope(agent_id, turn_id, at, 0, event))
    }

    #[test]
    fn title_skips_fence_markers_and_stays_on_one_line() {
        assert_eq!(
            session_title("解释这段代码\n```rs\nfn main() {}\n```"),
            "解释这段代码"
        );
        assert_eq!(
            session_title("~~~py\r\n\r\nprint('🦀')\r\n~~~"),
            "print('🦀')"
        );
    }
}
