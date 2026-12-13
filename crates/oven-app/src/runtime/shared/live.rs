//! What the user can do while a turn holds the conversation driver: switch
//! the model, look at the subagents, leave. Everything else waits its turn.

use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, MutexGuard, PoisonError};

use oven_llm::{Client, ModelId, ReasoningEffort, Router};
use tokio::sync::watch;

use crate::commands::{CommandOutcome, Model, ModelDirective, Profile, SlashRegistry};
use crate::core::config::{AppConfig, ProviderConfig};
use crate::core::event::EventBus;
use crate::core::profile;
use crate::core::state::context_window_of;
use crate::runtime::shared::effort_warning;
use oven_proto::AppState;
use oven_proto::Input;
use oven_proto::{AppEventKind, SubagentEvent};

use super::Shared;

pub(crate) const GOODBYE: &str = "goodbye";
const QUEUED_NOTICE_SUFFIX: &str = "queued: will apply once the current reply finishes";
const REWIND_QUEUED_NOTICE: &str = "rewind queued: will apply once the current reply finishes";

impl Shared {
    pub(crate) fn config(&self) -> MutexGuard<'_, AppConfig> {
        self.config.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn is_busy(&self) -> bool {
        self.state.borrow().levels.phase.is_active()
    }

    fn router_snapshot(&self) -> Arc<Client> {
        self.router.load()
    }

    /// Applies `input` on the spot when it never asks for the driver,
    /// returning whether it did. Anything the input wants the driver for —
    /// `/clear`, `/setup`, `/compact` — reports itself busy and is left for
    /// the driver, so a turn in flight keeps the conversation to itself
    /// while a view command like `/agents` still works when the user needs
    /// it most.
    pub(crate) async fn apply_now(&self, input: &Input, slash: &SlashRegistry) -> bool {
        let Input::Slash { name, args } = input else {
            return false;
        };
        if name == Model::NAME {
            self.model_command(args).await;
            return true;
        }
        if name == Profile::NAME {
            self.profile_command(args).await;
            return true;
        }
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

    pub(crate) async fn model_command(&self, args: &str) {
        let (model, current_effort) = self.selection.model();
        match Model::resolve(&self.router_snapshot(), current_effort, args) {
            Ok(ModelDirective::Query) => {
                self.notify(Model::describe(model.as_str(), current_effort));
            }
            Ok(ModelDirective::Switch {
                model,
                reasoning_effort,
            }) => self.switch_model(model, reasoning_effort).await,
            Err(error) => self.events.emit_error(error.to_string()),
        }
    }

    pub(crate) async fn switch_model(
        &self,
        model: String,
        reasoning_effort: Option<ReasoningEffort>,
    ) {
        self.switch_to(model, reasoning_effort, None).await
    }

    /// Apply a model switch. `profile` names the profile the switch came from;
    /// a manual switch passes `None`, which unbinds the profile: the user asked
    /// for a model, not for a quality level.
    async fn switch_to(
        &self,
        model: String,
        reasoning_effort: Option<ReasoningEffort>,
        profile: Option<&str>,
    ) {
        let router = self.router_snapshot();
        let outcome = resolve_model_switch(
            &router,
            &mut self.config(),
            model,
            reasoning_effort,
            profile,
        );
        self.selection.switch_model(
            ModelId::from(outcome.model.as_str()),
            outcome.reasoning_effort,
        );
        self.state.send_modify(|state| {
            state.levels.model.clone_from(&outcome.model);
            state.levels.reasoning_effort = outcome.reasoning_effort;
        });
        set_context_window(&self.state, context_window_of(&router, &outcome.model));
        let saved = save_provider_overlay(
            self.user_config_path.as_deref(),
            &outcome.overlay,
            profile,
            &self.events,
        )
        .await;
        let mut text = format_model_switched(&outcome.model, outcome.reasoning_effort);
        if let Some(warning) = effort_warning(&router, &outcome.model, outcome.reasoning_effort) {
            let _ = write!(text, "\n{warning}");
        }
        if let Some(path) = saved {
            let _ = write!(text, "\nsaved to {}", path.display());
        }
        self.notify(text);
    }

    /// The profiles this vendor has, and which one is in effect.
    pub(crate) fn describe_profiles(&self) -> String {
        let config = self.config();
        let provider = profile::active_provider(&config);
        let available = profile::available(&config.profiles, &provider);
        let current = config.active_profile.as_deref().unwrap_or("none");
        format!(
            "profiles for {provider}: {}\ncurrent profile: {current}",
            if available.is_empty() {
                "none".to_string()
            } else {
                available.join(", ")
            }
        )
    }

    /// Switch to a quality profile: look up what it means for the active
    /// vendor and apply it.
    ///
    /// A vendor without that binding is refused — a profile is a promise about
    /// quality, and without a binding we cannot keep it here, so nothing is
    /// written.
    pub(crate) async fn switch_profile(&self, name: String) {
        let (model, effort) = {
            let config = self.config();
            let provider = profile::active_provider(&config);
            let Some(binding) = profile::binding(&config.profiles, &name, &provider) else {
                let available = profile::available(&config.profiles, &provider);
                self.events.emit_error(format!(
                    "profile '{name}' has no binding for {provider}; available: {}",
                    if available.is_empty() {
                        "none".to_string()
                    } else {
                        available.join(", ")
                    }
                ));
                return;
            };
            (profile::qualified_model(binding, &provider), binding.effort)
        };
        self.switch_to(model, effort, Some(&name)).await
    }

    /// The `/profile` command, which needs the configuration rather than the
    /// conversation driver.
    pub(crate) async fn profile_command(&self, args: &str) {
        let name = args.trim();
        if name.is_empty() {
            let text = self.describe_profiles();
            self.notify(text);
            return;
        }
        self.switch_profile(name.to_string()).await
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
        Input::Chat(_) | Input::Shell(_) => None,
    }
}

struct ModelSwitchOutcome {
    model: String,
    reasoning_effort: Option<ReasoningEffort>,
    overlay: ProviderConfig,
}

/// Publishes the active model's context window, but only when it moved: a
/// frontend already holding the window learns nothing from a repeat.
pub(crate) fn set_context_window(state_tx: &watch::Sender<AppState>, window: Option<u32>) {
    state_tx.send_if_modified(|state| {
        let moved = state.levels.context_window != window;
        state.levels.context_window = window;
        moved
    });
}

/// Resolves a `/model` switch against `router`/`config` without touching
/// the agent, so it runs whether or not a turn holds it.
fn resolve_model_switch(
    router: &Router,
    config: &mut AppConfig,
    model: String,
    reasoning_effort: Option<ReasoningEffort>,
    profile: Option<&str>,
) -> ModelSwitchOutcome {
    let id = ModelId::from(model.as_str());
    let name = id
        .vendor()
        .map(oven_llm::canonical_vendor)
        .or_else(|| {
            router
                .provider(&id)
                .ok()
                .map(|p| p.provider_name().slug().to_string())
        })
        .unwrap_or_else(|| config.active_provider.name.clone());
    let provider = config.providers.entry(name.clone()).or_insert_with(|| {
        let mut provider = ProviderConfig {
            name: Some(name.clone()),
            ..Default::default()
        };
        provider.apply_name_presets();
        provider
    });
    provider.model = Some(model.clone());
    if reasoning_effort.is_some() {
        provider.reasoning_effort = reasoning_effort;
    }
    provider.normalize();
    let reasoning_effort = provider.reasoning_effort;
    let overlay = provider.clone();
    config.active_provider.name = name;
    config.active_profile = profile.map(str::to_string);
    ModelSwitchOutcome {
        model,
        reasoning_effort,
        overlay,
    }
}

fn format_model_switched(model: &str, reasoning_effort: Option<ReasoningEffort>) -> String {
    match reasoning_effort {
        Some(e) => format!("model switched to {model} (effort: {e})"),
        None => format!("model switched to {model}"),
    }
}

/// Persists `overlay` to the user config file, if one is configured.
pub(crate) async fn save_provider_overlay(
    user_config_path: Option<&Path>,
    overlay: &ProviderConfig,
    active_profile: Option<&str>,
    events: &EventBus,
) -> Option<PathBuf> {
    let path = user_config_path?;
    match AppConfig::save_provider_at(path, overlay, active_profile).await {
        Ok(()) => Some(path.to_path_buf()),
        Err(e) => {
            events.emit_error(e.to_string());
            None
        }
    }
}
