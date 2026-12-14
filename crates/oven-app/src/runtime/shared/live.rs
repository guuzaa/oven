//! View commands that can run without borrowing the conversation driver.
use crate::commands::{CommandOutcome, SlashRegistry};
use crate::core::config::{AppConfig, ProviderConfig};
use oven_llm::Client;
use oven_proto::Input;
use oven_proto::{AppEventKind, SubagentEvent};
use std::path::PathBuf;
use std::sync::Arc;

use super::Shared;

pub(crate) const GOODBYE: &str = "goodbye";
const QUEUED_NOTICE_SUFFIX: &str = "queued: will apply once the current reply finishes";
const REWIND_QUEUED_NOTICE: &str = "rewind queued: will apply once the current reply finishes";

impl Shared {
    pub(crate) fn is_busy(&self) -> bool {
        self.state.borrow().levels.phase.is_active()
    }

    pub(crate) fn router_snapshot(&self) -> Arc<Client> {
        self.router.load()
    }

    /// Applies `input` on the spot when it never asks for the driver,
    /// returning whether it did. Anything the input wants the driver for —
    /// `/clear`, `/setup`, `/compact` — reports itself busy and is left for
    /// the driver, so a turn in flight keeps the conversation to itself
    /// while a view command like `/agents` still works when the user needs
    /// it most.
    pub(crate) fn apply_now(&self, input: &Input, slash: &SlashRegistry) -> bool {
        let Input::Slash { name, args } = input else {
            return false;
        };
        match slash.run_shared(&self.subagents, name, args) {
            Ok(Some(outcome)) => {
                self.apply_shared_outcome(name, outcome);
                true
            }
            Ok(None) => false,
            Err(error) => {
                self.events.emit_error(error.to_string());
                true
            }
        }
    }

    /// Only outcomes a command can reach without the driver arrive here; the
    /// fallback keeps a command that forgot its `cx.agent()` guard from
    /// doing more than waiting.
    fn apply_shared_outcome(&self, name: &str, outcome: CommandOutcome) {
        if !apply_without_driver(self, &outcome) {
            self.events
                .emit_error(format!("/{name} has to wait for the current reply"));
        }
    }

    pub(crate) fn notify(&self, text: String) {
        self.events.emit(AppEventKind::Notification { text });
    }

    pub(crate) async fn save_provider_overlay(&self, overlay: &ProviderConfig) -> Option<PathBuf> {
        let path = self.user_config_path.as_deref()?;
        match AppConfig::save_provider_at(path, overlay).await {
            Ok(()) => Some(path.to_path_buf()),
            Err(e) => {
                self.events.emit_error(e.to_string());
                None
            }
        }
    }
}

/// Applies the outcomes that need nothing from the conversation driver: the
/// reply, the focused subagent and the exit. `false` when the outcome needs
/// the driver and has to wait for the running turn.
pub(crate) fn apply_without_driver(shared: &Shared, outcome: &CommandOutcome) -> bool {
    match outcome {
        CommandOutcome::Trace => {
            shared.notify(shared.events.trace_status());
            true
        }
        CommandOutcome::Reply(text) => {
            shared.notify(text.clone());
            true
        }
        CommandOutcome::FocusSubagent { id } => {
            shared
                .events
                .emit(AppEventKind::Subagent(SubagentEvent::Focus { id: *id }));
            true
        }
        CommandOutcome::Exit => {
            shared.subagents.shutdown();
            shared.notify(GOODBYE.into());
            shared.events.emit(AppEventKind::Exited);
            true
        }
        _ => false,
    }
}

/// The acknowledgement for an input that has to wait for the running turn,
/// so the UI never looks stuck while it sits in the queue.
pub(crate) fn queued_notice(input: &Input) -> Option<String> {
    match input {
        Input::Rewind => Some(REWIND_QUEUED_NOTICE.to_string()),
        Input::Slash { name, .. } => Some(format!("/{name} {QUEUED_NOTICE_SUFFIX}")),
        Input::Chat(_) | Input::Images { .. } | Input::Shell(_) => None,
    }
}
