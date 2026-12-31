use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use std::collections::HashSet;
use std::time::Duration;

use oven_agent::{Agent, CancellationToken, CompactStats, RunPolicy};
use oven_errors::{Code, Report};
use oven_llm::{ModelId, ModelInfo, Provider, ProviderName};
use oven_mem::MemoryStore;
use oven_proto::{
    AgentError, HistoryChangeReason, Input, ModelChoice, QueuedInput, Record,
    SESSION_FORMAT_VERSION, TodoList,
};
use tokio::sync::mpsc;
use tracing::Instrument;

use crate::App;
use crate::capabilities::subagent::Subagents;
use crate::commands::CommandOutcome;
use crate::core::config::{AppConfig, ProviderConfig};
use crate::core::event::EventBus;
use crate::core::memory::save_candidate;
use crate::core::session::{
    Session, SessionError, SessionStore, current_or_session_span, record_recent,
    record_session_span,
};
use crate::core::state::{app_state, context_tokens, context_window};

use crate::runtime::scheduler::Scheduler;
use crate::runtime::shared::{Shared, apply_without_driver};
use oven_proto::{AppEventKind, AppId, COMPACTION_CANCELLED, CompactionEvent};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Compaction {
    BeforePrompt,
    Standalone,
}

const NOTHING_TO_COMPACT_NOTICE: &str = "nothing to compact";

/// One app's agents and the bus they report on.
///
/// The driver and every subagent publish straight to `events`. `wake` is the
/// separate signal that the subagent registry changed — cheap to send, and
/// never carrying a payload the runtime could get stale.
pub(crate) struct AppAgents {
    pub(crate) permission_source: String,
    pub(crate) legacy_context: bool,
    pub(crate) bundled_commands: Vec<(String, String)>,
    pub(crate) plugin_runtime: Arc<dyn oven_plugin::Runtime>,
    pub(crate) main: Agent,
    pub(crate) subagents: Arc<Subagents>,
    pub(crate) events: EventBus,
    pub(crate) wake_rx: mpsc::Receiver<()>,
    pub(crate) inbox: Arc<Scheduler>,
    pub(crate) memory: Option<Arc<MemoryStore>>,
    /// The same store the memory write tool reads, when a session exists.
    pub(crate) session: Option<SessionStore>,
}

pub(crate) struct Runtime {
    plugins: plugins::Plugins,
    control: control::Control,
    pub(crate) agent: Agent,
    pub(crate) shared: Arc<Shared>,
    /// "The subagent registry changed"; the snapshot is read on demand.
    pub(crate) wake_rx: mpsc::Receiver<()>,
    pub(crate) root: PathBuf,
    pub(crate) session: Option<Arc<SessionStore>>,
    /// The store `AppBuilder` loaded, when memory is enabled.
    pub(crate) memory: Option<Arc<MemoryStore>>,
    /// What one user turn may spend. Derived from config at startup so the
    /// same budget reaches every run the runtime starts.
    pub(crate) policy: RunPolicy,
    /// Messages already written to the current session file; everything past
    /// it is appended after each turn.
    pub(crate) persisted_messages: usize,
    pub(crate) persisted_rev: u64,
}

fn trace_directory(root: &Path, sessions: Option<&Path>) -> Option<PathBuf> {
    sessions.map(crate::dirs::traces_for_sessions).or_else(|| {
        #[cfg(test)]
        return Some(root.join("traces"));
        #[cfg(not(test))]
        {
            let _ = root;
            crate::dirs::traces_dir()
        }
    })
}

impl Runtime {
    fn new(
        agents: AppAgents,
        root: PathBuf,
        session: Option<Arc<SessionStore>>,
        shared: Arc<Shared>,
        config: AppConfig,
        control_rx: mpsc::UnboundedReceiver<mailbox::Envelope>,
    ) -> Self {
        let persisted_messages = match &session {
            Some(store) if store.current().path().exists() => agents.main.history().len(),
            _ => 0,
        };
        let persisted_rev = agents.main.history_revision();
        let policy = RunPolicy::default().with_max_iters(config.max_iters);
        let AppAgents {
            main: agent,
            wake_rx,
            memory,
            ..
        } = agents;
        let mut control =
            control::Control::new(Arc::clone(&shared), config, agent.selection(), control_rx);
        control.approvals.legacy_context = agents.legacy_context;
        control.approvals.permission_source = agents.permission_source;
        if control.config.permissions.and_then(|p| p.allow_full_access) == Some(true) {
            control.approvals.full_root = oven_host::GuardedRoot::new(&root)
                .ok()
                .map(|guard| (root.clone(), guard));
        }
        control.publish_lifecycle();
        Self {
            plugins: plugins::Plugins::new(
                &root,
                shared.user_config_path.as_deref(),
                agents.plugin_runtime,
            ),
            control,
            agent,
            shared,
            wake_rx,
            root,
            session,
            memory,
            policy,
            persisted_messages,
            persisted_rev,
        }
    }

    async fn run(mut self, ready: tokio::sync::watch::Sender<bool>) {
        // Share the owner's single probe with project review and the first
        // model request. Never hold up opening the conversation for it.
        let state = self.shared.state.clone();
        if self.agent.selection().permissions().profile == oven_proto::PermissionProfile::Workspace
            && !state.borrow().levels.permissions.sandbox_probed
        {
            tokio::spawn(async move {
                let _ = oven_host::probe_mxc().await;
                state.send_if_modified(|s| permissions::sync_sandbox(&mut s.levels.permissions));
            });
        }
        self.load_plugins().await;
        self.check_session_plugins().await;
        ready.send_replace(true);
        drop(ready);
        self.bootstrap().await;
        loop {
            // Subagent events go straight to the bus. A wake still has to be
            // mirrored into state while no turn of ours is running.
            //
            // What the user sent goes first; a subagent that finished while
            // nobody was talking to the agent gets a turn of its own after.
            // That is checked on every pass rather than on a wake signal, since
            // a turn that just ended may have drained the signal it left.
            let input = tokio::select! {
                biased;
                () = self.shared.shutdown.cancelled() => break,
                // A live command can race the end of a turn.
                () = self.control.next() => continue,
                () = std::future::ready(()), if self.shared.inbox().has_input() && self.shared.project.current() => {
                    // Publish ownership before removing the last queue entry. Image
                    // persistence can yield before the model turn begins.
                    self.control.prepare_input();
                    self.shared.inbox().pop()
                },
                () = std::future::ready(()), if self.should_wake() => None,
                () = self.shared.watches().triggered.notified() => continue,
                Some(()) = self.wake_rx.recv() => {
                    self.control.sync_subagents();
                    continue;
                }
            };
            self.retire_stopped_plugins();
            self.shared.state.send_if_modified(|s| {
                if s.plugin_review
                    .as_ref()
                    .is_some_and(|review| review.display_only)
                {
                    s.plugin_review = None;
                    true
                } else {
                    false
                }
            });
            match input {
                Some((input, deferred)) => {
                    self.control.approvals.challenge = None;
                    if input.unattended
                        || deferred
                        || self
                            .control
                            .approvals
                            .full_root
                            .as_ref()
                            .is_some_and(|(path, guard)| !guard.still_at(path))
                    {
                        self.control.revoke_host();
                    }
                    // A turn accepted before detach must not acquire the next
                    // controller's approval channel when they attach mid-turn.
                    self.control.approvals.unattended =
                        input.unattended || self.control.approvals.disconnected;
                    self.input_started(&input, deferred);
                    self.handle(input).await;
                    self.control.finish_input();
                    self.shared
                        .events
                        .replay_boundary(|| crate::SessionEvent::InputFinished);
                }
                None => {
                    self.control.revoke_host();
                    self.control.approvals.unattended = true;
                    self.start_turn(None).await
                }
            }
        }
        self.shutdown();
        if let Some(writer) = self.control.writer.take() {
            drop(self.control);
            writer.finish().await;
        }
    }

    fn input_started(&self, input: &QueuedInput, deferred: bool) {
        if matches!(
            input.input,
            Input::Chat(_) | Input::Images { .. } | Input::Shell(_)
        ) {
            if deferred {
                self.emit(AppEventKind::InputStarted(input.clone()));
            } else {
                // Already echoed at submission. A late subscriber needs
                // it only once this input actually starts running.
                self.shared
                    .events
                    .replay_boundary(|| crate::SessionEvent::Submitted(input.clone()));
            }
        }
    }

    async fn handle(&mut self, queued: QueuedInput) {
        tracing::debug!(kind = queued.input.kind(), "runtime input");
        if !self.shared.project.current()
            || self.control.native() && self.control.approvals.unattended
        {
            self.shared
                .notify("Project access changed. Reopen the project before continuing.".into());
            return;
        }
        if !self.control.integrations()
            && let Input::Slash { name, .. } = &queued.input
            && (name == "plugins"
                || oven_js::command_source(name).is_some()
                || queued.plugin_generation.is_some()
                || self.shared.state.borrow().has_bundled_command(name))
        {
            self.shared.notify(
                "Plugin commands are disabled by Workspace and Read Only startup policies".into(),
            );
            return;
        }
        if self.control.selection().permissions().guard_context()
            && matches!(queued.input, Input::Shell(_))
            && (queued.unattended
                || queued.manual_controller != Some(self.control.approvals.controller_epoch))
        {
            self.shared
                .notify("Manual command expired after permissions or control changed".into());
            return;
        }
        match queued.input {
            Input::Rewind => self.rewind().await,
            Input::Edit {
                index,
                timestamp,
                history_len,
                question,
                images,
                text,
            } => {
                if let Err(message) = self
                    .edit_prompt(index, timestamp, history_len, question, text, images)
                    .await
                {
                    self.emit_error(message);
                }
            }
            Input::Shell(command) if command.is_empty() => self.reject_empty_shell(),
            Input::Shell(command) => self.run_shell(command).await,
            Input::Slash { name, args } if name == "mode" => {
                if let Err(error) = self.control.mode_command(&args) {
                    self.emit_error(crate::errors::report(&error, Code::RequestFailed));
                }
            }
            Input::Slash { name, args } if name == "plugins" => self.manage_plugins(&args).await,
            Input::Slash { ref name, ref args }
                if queued.plugin_generation.is_some()
                    || self.shared.state.borrow().has_bundled_command(name) =>
            {
                self.run_plugin_command(name, args, &queued).await
            }
            Input::Slash { name, args } => self.run_slash(&name, &args).await,
            Input::Chat(text) => match self.make_room(&text, 0).await {
                Ok(()) => self.start_turn(Some((text, Vec::new()))).await,
                Err(message) => self.emit_error(message),
            },
            Input::Images { text, images } => {
                match self.prepare_images(&text, images.clone()).await {
                    Ok(images) => self.start_turn(Some((text, images))).await,
                    Err(report) => {
                        self.emit(AppEventKind::ImagesRejected {
                            text,
                            images,
                            report,
                        });
                    }
                }
            }
        }
    }

    /// A completed watch or opted-in subagent can wake an idle, guarded session.
    fn should_wake(&self) -> bool {
        self.shared
            .inbox()
            .should_wake(self.control.config.subagents.wake_on_finish)
            && !self.control.native()
            && self.shared.project.current()
    }

    pub(crate) async fn persist_turn(&mut self) {
        let Some(store) = &self.session else { return };
        let errors = self
            .control
            .drive(async {
                let mut errors = Vec::new();
                let rev = self.agent.history_revision();
                let pending = if rev == self.persisted_rev {
                    self.agent.history_records_from(self.persisted_messages)
                } else {
                    self.persisted_messages = 0;
                    self.persisted_rev = rev;
                    Vec::new()
                };
                if !pending.is_empty() {
                    let result = store.append_records(pending).await;
                    if let Err(error) = finish_history_write(
                        store,
                        result,
                        &mut self.persisted_messages,
                        self.agent.history().len(),
                    )
                    .await
                    {
                        errors.push(crate::errors::report(&error, Code::SessionSaveFailed));
                    }
                }
                if should_persist_todos(self.agent.todos(), self.agent.todo_written_this_turn())
                    && let Err(error) = persist_todo_snapshot(store, self.agent.todos()).await
                {
                    errors.push(crate::errors::report(&error, Code::SessionSaveFailed));
                }
                errors
            })
            .await;
        self.save_session_plugins().await;
        for error in errors {
            self.emit_error(error);
        }
    }

    async fn bootstrap(&mut self) {
        let router = self.agent.router();
        let timeout = self.control.config.request_timeout();
        let discovery = self
            .shared
            .shutdown
            .run_until_cancelled(discover_models(router.as_ref(), timeout));
        let Some(dynamic) = self.control.drive(discovery).await else {
            return;
        };
        let dynamic = dynamic.unwrap_or_default();
        if remember_discovery(&mut self.control.config, &dynamic) {
            self.control.reload_model_metadata();
        }
        let (active, effort) = self.control.selection().model();
        let model = active.to_string();
        let router = self.agent.router();
        let vendor = ModelId::from(model.as_str())
            .vendor()
            .map_or_else(|| router.provider_name(), ProviderName::from);
        let models = merge_model_choices(
            router.as_ref(),
            dynamic,
            &model,
            &vendor,
            &self.control.config,
        );
        self.shared
            .state
            .send_modify(|state| state.levels.models = models);
        if let Some(warning) = shared::effort_warning(router.as_ref(), &model, effort) {
            self.emit(AppEventKind::Notification { text: warning });
        }
    }

    fn shutdown(&mut self) {
        self.control.shutting_down();
        self.shared.watches().clear(&self.shared);
        self.shared.subagents.shutdown();
        let unsent = self.shared.inbox().unsent();
        if unsent > 0 {
            tracing::info!(unsent, "queued prompts dropped at shutdown");
        }
    }

    pub(crate) fn emit(&self, kind: AppEventKind) {
        self.shared.events.emit(kind);
    }

    fn emit_history_changed(&self, reason: HistoryChangeReason) {
        self.emit(AppEventKind::HistoryChanged { reason });
    }

    pub(crate) fn emit_error(&self, report: Report) {
        self.shared.events.emit_report(report);
    }

    /// The incoming message must never be part of the history being summarized.
    async fn make_room(&mut self, text: &str, images: usize) -> Result<(), Report> {
        self.sync_selection();
        let over_window = |agent: &Agent| {
            agent
                .needs_compaction(text, images, agent.history())
                .map_err(Report::from)
        };
        if !over_window(&self.agent)? {
            return Ok(());
        }
        if self.control.config.compact_threshold <= 0.0 {
            return Err(Report::new(
                Code::SessionFull,
                "Session history exceeds the model context window. Shorten the message, use /compact or start a new session.",
            ));
        }
        let cancel = self.control.begin_compaction();
        self.emit(AppEventKind::Compaction(CompactionEvent::Started));
        self.drive_compaction(cancel, Compaction::BeforePrompt)
            .await?;
        self.sync_selection();
        if over_window(&self.agent)? {
            return Err(Report::new(
                Code::SessionFull,
                "Session history still exceeds the model context window after compaction. Shorten the message or start a new session.",
            ));
        }
        Ok(())
    }

    fn should_auto_compact(&self) -> bool {
        let threshold = self.control.config.compact_threshold;
        if threshold <= 0.0 {
            return false;
        }
        let Some(window) = context_window(&self.agent) else {
            return false;
        };
        f64::from(context_tokens(&self.agent)) >= threshold * f64::from(window)
    }

    /// Both manual and automatic compaction keep the writer and session ID.
    async fn compact_history(&mut self) {
        if self.agent.history().len() == 0 {
            self.emit(AppEventKind::Notification {
                text: NOTHING_TO_COMPACT_NOTICE.into(),
            });
            return;
        }
        let cancel = self.control.begin_compaction();
        self.emit(AppEventKind::Compaction(CompactionEvent::Started));
        self.compact_standalone(cancel).await;
    }

    async fn compact_standalone(&mut self, cancel: CancellationToken) {
        if let Err(message) = self.drive_compaction(cancel, Compaction::Standalone).await {
            self.emit_error(message);
        }
    }

    /// Arms auto-compaction before the turn is persisted, so a cancel during
    /// that write is remembered and the summary is never requested.
    fn arm_auto_compact(&mut self) -> Option<CancellationToken> {
        if self.agent.history().len() == 0 || !self.should_auto_compact() {
            return None;
        }
        let cancel = self.control.begin_compaction();
        self.emit(AppEventKind::Compaction(CompactionEvent::Started));
        Some(cancel)
    }

    /// Cancellation is honored through summary generation. Once rotation
    /// begins, finish publishing the new context even during shutdown.
    async fn drive_compaction(
        &mut self,
        cancel: CancellationToken,
        mode: Compaction,
    ) -> Result<(), Report> {
        if let Some(store) = &self.session {
            if self.persisted_messages != self.agent.history().len()
                || self.persisted_rev != self.agent.history_revision()
            {
                let report = Report::new(
                    Code::SessionSaveFailed,
                    "Save pending changes before compacting.",
                );
                return self
                    .finish_compaction(Err(report.into()), Vec::new(), mode)
                    .await;
            }
            self.agent.ensure_session_meta(store.root.clone());
        }
        self.sync_selection();
        let outcome = {
            let extract = self.memory.is_some()
                && !self.agent.selection().ask()
                && self.control.integrations();
            let compact = self.agent.prepare_compaction(&cancel, extract);
            tokio::pin!(compact);
            loop {
                tokio::select! {
                    biased;
                    () = self.shared.shutdown.cancelled() => {
                        self.control.shutting_down();
                        cancel.cancel();
                        break compact.await;
                    }
                    () = self.control.next() => {},
                    result = &mut compact => break result,
                }
            }
        };
        let (next, stats, candidates) = match outcome {
            Ok(result) => result,
            Err(err) => return self.finish_compaction(Err(err), Vec::new(), mode).await,
        };
        if let Some(store) = &self.session {
            let mut records = next.records();
            if !self.agent.todos().is_empty() {
                records.push(Record::TodoList {
                    timestamp: oven_host::now_ms(),
                    items: self.agent.todos().items.clone(),
                });
            }
            let images = self
                .agent
                .history()
                .flat_map(|m| m.image_refs().cloned())
                .collect();
            let result = self.control.drive(store.rotate(records, images)).await;
            if let Err(error) = result {
                let report = crate::errors::report(&error, Code::SessionSaveFailed);
                return self
                    .finish_compaction(Err(report.into()), Vec::new(), mode)
                    .await;
            }
        }
        self.agent.commit_compaction(next);
        self.persisted_rev = self.agent.history_revision();
        self.persisted_messages = self.agent.history().len();
        let mut saved = Vec::new();
        if let Some(store) = &self.memory {
            let source = self.session.as_deref().map(SessionStore::current_id);
            for candidate in candidates {
                if self.control.selection().ask() || !self.control.integrations() {
                    break;
                }
                if let Some(id) = self
                    .control
                    .drive(save_candidate(&self.root, store, candidate, source.clone()))
                    .await
                {
                    saved.push(format!("workspace/{id}"));
                }
            }
        }
        self.finish_compaction(Ok(stats), saved, mode).await
    }

    async fn finish_compaction(
        &mut self,
        outcome: Result<CompactStats, AgentError>,
        saved: Vec<String>,
        mode: Compaction,
    ) -> Result<(), Report> {
        let result = match outcome {
            Ok(stats) => {
                self.save_session_plugins().await;
                self.sync_state();
                self.emit_history_changed(HistoryChangeReason::Compacted);
                self.emit(AppEventKind::Compaction(CompactionEvent::Completed {
                    before_tokens: stats.before_tokens,
                    after_tokens: stats.after_tokens,
                }));
                if mode == Compaction::Standalone {
                    let mut text = format_compacted(stats.before_tokens, stats.after_tokens);
                    if !saved.is_empty() {
                        text.push_str(&format!("\nSaved memories: {}", saved.join(", ")));
                    }
                    self.emit(AppEventKind::Notification { text });
                }
                Ok(())
            }
            Err(error) if error.is_cancelled() => {
                tracing::info!("compaction cancelled");
                self.emit(AppEventKind::Compaction(CompactionEvent::Cancelled));
                if mode == Compaction::BeforePrompt {
                    Err(Report::new(
                        Code::TaskCancelled,
                        "Compaction cancelled. Message not sent.",
                    ))
                } else {
                    if !self.shared.shutdown.is_cancelled() {
                        self.emit(AppEventKind::Notification {
                            text: COMPACTION_CANCELLED.into(),
                        });
                    }
                    Ok(())
                }
            }
            Err(error) => {
                self.emit(AppEventKind::Compaction(CompactionEvent::Failed {
                    error: error.message.clone(),
                }));
                Err(Report::new(
                    error.code,
                    format!("compact failed: {}", error.message),
                ))
            }
        };
        if mode == Compaction::BeforePrompt && !self.shared.shutdown.is_cancelled() {
            self.control.prepare_input();
        } else {
            self.control.end_compaction();
            if mode == Compaction::BeforePrompt {
                return Err(Report::new(
                    Code::TaskCancelled,
                    "Shutting down. Message not sent.",
                ));
            }
        }
        result
    }

    fn sync_selection(&mut self) {
        self.agent.set_selection(self.control.selection());
    }

    pub(crate) fn sync_state(&mut self) {
        let agent = &mut self.agent;
        let history = agent.history_snapshot();
        let positions_changed = self.shared.subagents.sync_positions(agent);
        self.shared.state.send_modify(|state| {
            state.history = history;
            if positions_changed {
                state.levels.subagents = Arc::new(self.shared.subagents.snapshot());
            }
            state.turn_changes = agent.turn_changes();
            state.levels.todos = agent.todos().clone();
            state.levels.last_turn_usage = agent.last_turn_usage();
            state.levels.context_breakdown = agent.context_breakdown();
            state.levels.context_tokens = context_tokens(agent);

            state.levels.session = self
                .session
                .as_deref()
                .map(SessionStore::state)
                .unwrap_or_default();
            state.levels.session.archive = agent.archive().cloned();
        });
        self.shared
            .events
            .replay_boundary(|| crate::SessionEvent::HistoryCommitted);
    }

    pub(crate) async fn apply_slash(&mut self, outcome: CommandOutcome) {
        match outcome {
            CommandOutcome::Cleared => self.clear_session().await,
            CommandOutcome::Compact => self.compact_history().await,
            CommandOutcome::ModelChanged {
                model,
                reasoning_effort,
            } => {
                let (mut text, overlay) = self.control.switch_model(model, reasoning_effort);
                if let Some(path) = self.control.save_overlay(overlay, true).await {
                    let _ = write!(text, "\nsaved to {}", oven_host::display_path(path));
                }
                self.shared.notify(text);
            }
            CommandOutcome::ProviderChanged { provider, activate } => {
                self.set_provider(*provider, activate).await
            }
            CommandOutcome::Planning(_) | CommandOutcome::AskRestricted(_) => {
                if let Err(error) = self.control.apply_policy(outcome) {
                    self.emit_error(crate::errors::report(&error, Code::RequestFailed));
                }
            }
            CommandOutcome::Memory(action) => {
                let text = match &self.memory {
                    Some(store) if self.control.integrations() => {
                        self.control
                            .drive(crate::memory::apply(store, action))
                            .await
                    }
                    _ => crate::memory::MEMORY_DISABLED.to_owned(),
                };
                self.emit(AppEventKind::Notification { text });
            }
            other => {
                apply_without_driver(&self.shared, &other);
            }
        }
    }

    async fn clear_session(&mut self) {
        self.control.reset_grants();
        match self
            .control
            .drive(Self::prepare_session(self.session.as_deref()))
            .await
        {
            Ok(next) => self.switch_session(next),
            Err(error) => {
                self.emit_error(crate::errors::report(&error, Code::SessionOpenFailed));
                return;
            }
        }
        self.agent.clear_history();
        self.load_plugins().await;
        self.agent.set_todos(TodoList::default());
        self.shared.subagents.clear();
        self.control.sync_subagents();
        if let Some(store) = &self.session {
            self.agent.ensure_session_meta(store.root.clone());
        }
        self.persisted_messages = 0;
        self.persisted_rev = self.agent.history_revision();
        self.sync_state();
        self.emit_history_changed(HistoryChangeReason::Cleared);
        self.emit(AppEventKind::Notification {
            text: "history cleared".into(),
        });
    }

    async fn validate_provider(
        &mut self,
        overlay: &ProviderConfig,
        metadata_only: bool,
    ) -> Option<Vec<ModelInfo>> {
        if overlay.needs_setup() {
            if overlay.local_protocol().is_some() {
                self.shared.events.emit_report(Report::new(
                    Code::ModelUnavailable,
                    "enter the local model ID with model=...",
                ));
                return None;
            }
            self.shared.events.emit_report(Report::new(
                Code::CredentialMissing,
                "api_key required; run /setup to configure the provider",
            ));
            return None;
        }
        let candidate = match crate::core::provider::build_client(overlay) {
            Ok(client) => client,
            Err(e) => {
                self.emit_error(crate::errors::report(&e, Code::RequestFailed));
                return None;
            }
        };
        // Editing capabilities or adding a model needs no network round trip.
        if metadata_only {
            Some(Vec::new())
        } else {
            let timeout = self.control.config.request_timeout();
            match self
                .control
                .drive(discover_models(candidate.as_ref(), timeout))
                .await
            {
                Ok(models) => Some(models),
                Err(()) => {
                    self.shared.events.emit_report(Report::new(
                        Code::CredentialRejected,
                        AgentError::API_KEY_REJECTED,
                    ));
                    None
                }
            }
        }
    }

    async fn set_provider(&mut self, mut overlay: ProviderConfig, activate: bool) {
        overlay.normalize();
        let activate = activate
            || self
                .control
                .config
                .active_provider_config()
                .is_none_or(ProviderConfig::needs_setup);
        // A settings edit should describe the submitted model, not the saved default.
        let edit_summary = (!activate).then(|| summarize_setup(&overlay));
        let replacing_key = overlay.api_key.is_some();
        let mut patch = None;
        let mut metadata_only = false;
        if let Some(name) = overlay.name.clone() {
            if let Some(saved) = self.control.config.providers.get(&name) {
                if activate
                    && overlay.model.is_some()
                    && overlay.model != saved.model
                    && let Some(previous) = saved.model.as_deref()
                {
                    overlay.remember_model(previous);
                }
                patch = metadata_edit(&overlay, saved);
                metadata_only = patch.is_some();
                if !activate && !saved.needs_setup() {
                    // The model declaration lives in `models`. Keep the selected ID and
                    // per-model effort untouched, including on a concurrent disk edit.
                    overlay.model = None;
                    patch.get_or_insert_with(|| overlay.clone()).model = None;
                }
                overlay.fill_missing(saved);
            }
            if !metadata_only {
                let mut presets = ProviderConfig {
                    name: Some(name),
                    ..Default::default()
                };
                presets.apply_name_presets();
                overlay.fill_missing(&presets);
            }
        } else if let Some(current) = self.control.config.active_provider_config().cloned() {
            overlay.fill_missing(&current);
            overlay.name = current.name;
        } else {
            self.shared.events.emit_report(Report::new(
                Code::ModelUnavailable,
                "no active provider configured",
            ));
            return;
        }
        let Some(mut dynamic) = self.validate_provider(&overlay, metadata_only).await else {
            return;
        };
        // A live switch during discovery may have edited another vendor.
        let name = overlay
            .name
            .clone()
            .expect("provider name assigned before update");
        let mut next = self.control.config.clone();
        let updated = next.merge_provider(&name, patch.as_ref().unwrap_or(&overlay));
        let edited_vendor = updated.effective_provider_name();
        if !metadata_only {
            updated.discovered.clear();
            remember_discovery(&mut next, &dynamic);
        }
        if activate {
            next.active_provider.name = name;
        }
        let active = next
            .active_provider_config()
            .expect("setup keeps or establishes an active provider");
        // Rebuild the whole router rather than upserting one entry: the swap
        // is a single snapshot replacement, so a subagent holding the old
        // router finishes its request on it instead of racing the mutation.
        let router = match crate::core::provider::build_router(&next) {
            Ok(router) => router,
            Err(e) => {
                self.emit_error(crate::errors::report(&e, Code::RequestFailed));
                return;
            }
        };
        for info in &mut dynamic {
            info.id = info.slug();
        }
        let mut selection = self.control.selection();
        if activate {
            selection.switch_model(
                ModelId::from(active.effective_model()),
                active.reasoning_effort,
            );
        }
        let (model, _) = selection.model();
        let vendor = active.effective_provider_name();
        let mut models = merge_model_choices(&router, dynamic, model.as_str(), &vendor, &next);
        let mut seen: HashSet<_> = models.iter().map(|m| m.id.clone()).collect();
        for choice in &self.shared.state.borrow().levels.models {
            if (metadata_only
                || ModelId::from(choice.id.as_str())
                    .vendor()
                    .is_some_and(|v| !edited_vendor.matches_vendor(v)))
                && seen.insert(choice.id.clone())
            {
                models.push(choice.clone());
            }
        }
        self.agent.replace_router(router);
        let provider = active.view();
        let configured_providers = next.configured_providers();
        let provider_settings = Arc::new(next.provider_settings());
        self.control.config = next;
        self.control.update_selection(selection, |levels| {
            levels.provider = provider;
            levels.configured_providers = configured_providers;
            levels.provider_settings = provider_settings;
            levels.models = models;
            true
        });
        // A reused key may come from the project or have changed on disk.
        if !replacing_key {
            overlay.api_key = None;
        }
        let mut text = edit_summary.unwrap_or_else(|| summarize_setup(&overlay));
        if let Some(path) = self
            .control
            .save_overlay(patch.unwrap_or(overlay), activate)
            .await
        {
            let _ = write!(text, "\nsaved to {}", oven_host::display_path(path));
        }
        self.emit(AppEventKind::Notification { text });
    }

    async fn rewind(&mut self) {
        self.control.reset_grants();
        if self.agent.archive().is_some() && self.agent.history().len() == 1 {
            return;
        }
        if let Some(store) = &self.session {
            store.cancel_title();
        }
        let _ = self.agent.rewind_last_turn();
        let found = TodoList::from_history(self.agent.history());
        let restored = found.clone().unwrap_or_default();
        self.agent.set_todos(restored.clone());
        let store_ok = match &self.session {
            Some(store) => {
                let mut recs = self.agent.history_records();
                if found.is_some() {
                    recs.push(Record::TodoList {
                        timestamp: oven_host::now_ms(),
                        items: restored.items.clone(),
                    });
                }
                match self.control.drive(store.overwrite(recs)).await {
                    Ok(()) => {
                        store.mark_content(self.agent.history().len() != 0);
                        true
                    }
                    Err(e) => {
                        self.emit_error(crate::errors::report(&e, Code::SessionSaveFailed));
                        false
                    }
                }
            }
            None => true,
        };
        if store_ok {
            self.persisted_messages = self.agent.history().len();
        }
        self.persisted_rev = self.agent.history_revision();
        self.sync_state();
        self.emit_history_changed(HistoryChangeReason::Rewound);
    }

    async fn prepare_session(
        store: Option<&SessionStore>,
    ) -> Result<Option<Session>, SessionError> {
        let Some(store) = store else {
            return Ok(None);
        };
        Ok(Some(
            Session::resolve(&store.dir, None)
                .await?
                .lock_writer()
                .await?,
        ))
    }

    fn switch_session(&self, next: Option<Session>) {
        if let (Some(store), Some(next)) = (&self.session, next) {
            record_session_span(next.id());
            store.set_current(next);
        }
    }
}

fn format_compacted(before_tokens: u32, after_tokens: u32) -> String {
    format!("context compacted: {before_tokens} → {after_tokens} tokens")
}

pub(crate) fn hydrate_session(agent: &mut Agent, prior: &[Record]) {
    let records = prior
        .iter()
        .filter(|r| !matches!(r, Record::Message { message, .. } if message.role == oven_llm::Role::System))
        .cloned()
        .collect();
    agent.restore_history(records);
    agent.set_todos(TodoList::restore(prior, agent.history()));
}

pub(crate) fn spawn_runtime(
    app_id: AppId,
    agents: AppAgents,
    session: Option<Session>,
    root: PathBuf,
    config: AppConfig,
    user_config_path: Option<PathBuf>,
) -> App {
    let (mailbox, control_rx) = mailbox::channel();
    let subscribers = agents.events.subscribers();
    let provider = config
        .active_provider_config()
        .map(ProviderConfig::view)
        .unwrap_or_default();
    let configured_providers = config.configured_providers();
    let attached = agents.session.clone();
    let span_id = attached
        .as_ref()
        .map(SessionStore::current_id)
        .or_else(|| session.as_ref().map(|open| open.id().to_string()));
    let span = current_or_session_span(span_id.as_deref());
    let sessions = attached
        .as_ref()
        .map(|s| s.dir.as_path())
        .or_else(|| session.as_ref()?.path().parent());
    let traces = trace_directory(&root, sessions);
    if let Some(dir) = traces {
        agents.events.start_trace(&dir, &root, span_id.as_deref());
    }
    let has_content = agents.main.history().len() != 0;
    let session_store = if let Some(store) = attached {
        store.mark_content(has_content);
        Some(store)
    } else {
        session.map(|s| SessionStore::new(s, &root, has_content, SESSION_FORMAT_VERSION))
    };
    let session_state = session_store
        .as_ref()
        .map(SessionStore::state)
        .unwrap_or_default();
    let mut state = app_state(&agents.main, provider, configured_providers, session_state);
    state.levels.watch_available = !config
        .runtime
        .disable_tools
        .iter()
        .any(|name| name == "watch");
    state.levels.provider_settings = Arc::new(config.provider_settings());
    state.bundled_commands = Arc::new(agents.bundled_commands.clone());
    let state_tx = snapshot::Publisher::new(state);
    agents.inbox.attach(state_tx.clone());
    let (ready, rx) = tokio::sync::watch::channel(false);
    let mut shared = Shared::new(
        state_tx,
        agents.events.clone(),
        Arc::clone(&agents.subagents),
        &agents.main,
        user_config_path,
        Arc::clone(&agents.inbox),
        rx,
    );
    let session_store = session_store.map(Arc::new);
    if let Some(store) = &session_store {
        shared.session = Arc::downgrade(store);
    }
    shared.disabled = config.runtime.disable_tools.clone();
    let shared = Arc::new(shared);
    shared.watches().attach(&shared, root.clone());
    let runtime = Runtime::new(
        agents,
        root.clone(),
        session_store,
        Arc::clone(&shared),
        config,
        control_rx,
    );
    let join = tokio::spawn(runtime.run(ready).instrument(span));
    App::new(app_id, mailbox, subscribers, join, root, shared)
}

pub(crate) async fn persist_todo_snapshot(
    store: &SessionStore,
    todos: &TodoList,
) -> Result<(), SessionError> {
    store
        .append_records(vec![Record::TodoList {
            timestamp: oven_host::now_ms(),
            items: todos.items.clone(),
        }])
        .await
}

pub(crate) fn should_persist_todos(todos: &TodoList, written_this_turn: bool) -> bool {
    written_this_turn || !todos.is_empty()
}

async fn finish_history_write(
    store: &SessionStore,
    result: Result<(), SessionError>,
    persisted: &mut usize,
    count: usize,
) -> Result<(), SessionError> {
    result?;
    store.mark_content(true);
    *persisted = count;
    record_recent_path(store).await
}

pub(crate) async fn record_recent_path(store: &SessionStore) -> Result<(), SessionError> {
    let id = store.current().id().to_string();
    record_recent(&store.dir, Path::new(&store.root), &id).await
}

// Settings forms may send the existing connection along with a capability
// edit. Avoid verifying or writing those unchanged fields back to disk.
fn metadata_edit(overlay: &ProviderConfig, saved: &ProviderConfig) -> Option<ProviderConfig> {
    if saved.needs_setup() || overlay.api_key.is_some() {
        return None;
    }
    let mut edit = overlay.clone();
    if edit.metadata.reasoning.is_some() || edit.metadata.clear_reasoning {
        if edit.base_url == saved.base_url {
            edit.base_url = None;
        }
        if edit.alternate_urls == saved.alternate_urls {
            edit.alternate_urls = None;
        }
        if edit.protocol == saved.protocol {
            edit.protocol = None;
        }
    } else if edit.model.is_none() {
        return None;
    }
    (edit.base_url.is_none() && edit.alternate_urls.is_none() && edit.protocol.is_none())
        .then_some(edit)
}

fn summarize_setup(overlay: &ProviderConfig) -> String {
    let mut parts = Vec::new();
    if let Some(n) = &overlay.name {
        parts.push(format!("name={n}"));
    }
    if let Some(p) = overlay.protocol {
        parts.push(format!("protocol={p}"));
    }
    if let Some(m) = &overlay.model {
        parts.push(format!("model={m}"));
    }
    if let Some(u) = overlay.display_base_url() {
        parts.push(format!("base_url={u}"));
    }
    if overlay.api_key.is_some() {
        parts.push("api_key=(set)".into());
    }
    if let Some(e) = overlay.reasoning_effort {
        parts.push(format!("reasoning_effort={e}"));
    }
    if parts.is_empty() {
        "provider unchanged".into()
    } else {
        format!("provider updated ({})", parts.join(" "))
    }
}

// Model discovery is optional. An explicit authentication failure is the
// only discovery result that should prevent saving a new configuration.
async fn discover_models(provider: &dyn Provider, timeout: Duration) -> Result<Vec<ModelInfo>, ()> {
    let timeout = timeout.min(Duration::from_secs(5));
    match tokio::time::timeout(timeout, provider.list_models()).await {
        Ok(Ok(list)) => Ok(list),
        Ok(Err(error)) if AgentError::provider_code(&error) == Code::CredentialRejected => Err(()),
        _ => Ok(Vec::new()),
    }
}

fn remember_discovery(config: &mut AppConfig, dynamic: &[ModelInfo]) -> bool {
    let mut changed = false;
    for info in dynamic {
        let Some(provider) = config.providers.get_mut(info.provider.slug()) else {
            continue;
        };
        if provider.metadata.reasoning.is_none()
            && (provider.local_protocol() != Some(oven_llm::ProviderKind::Ollama)
                || info.effort_support == oven_llm::EffortSupport::Unknown)
        {
            continue;
        }
        let id = provider.stored_model(&info.id);
        provider.discovered.insert(id, info.effort_support.clone());
        changed = true;
    }
    changed
}

fn merge_model_choices(
    router: &oven_llm::Router,
    dynamic: Vec<ModelInfo>,
    current_model: &str,
    current_provider: &ProviderName,
    config: &AppConfig,
) -> Vec<ModelChoice> {
    let known = router.known_models();
    let vision = |id: &str| {
        router
            .resolve_model(&ModelId::from(id))
            .map(|m| m.capabilities.supports_vision)
    };
    let current_id = slug_without_variant(current_model);
    let current_support = known
        .iter()
        .chain(dynamic.iter())
        .find(|model| slug_without_variant(&model.id) == current_id)
        .map(|model| model.effort_support.clone())
        .unwrap_or_else(|| {
            oven_llm::model_support(
                current_provider,
                ModelId::from(current_id.as_str()).wire_id(),
            )
        });

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    if !current_id.is_empty() {
        seen.insert(current_id.clone());
        out.push(ModelChoice {
            supports_vision: vision(&current_id),
            id: current_id,
            provider: current_provider.to_string(),
            effort_support: current_support,
        });
    }

    for model in known.into_iter().chain(dynamic) {
        let id = slug_without_variant(&model.id);
        if !id.is_empty() && seen.insert(id.clone()) {
            out.push(ModelChoice {
                supports_vision: vision(&id),
                id,
                provider: model.provider.to_string(),
                effort_support: model.effort_support,
            });
        }
    }
    // A saved default may be the only model known for an offline local server.
    // Prefer catalog and discovery metadata when either already supplied it.
    for provider in config.registerable_providers() {
        if provider
            .model
            .as_deref()
            .is_none_or(|id| id.trim().is_empty())
        {
            continue;
        }
        let id = slug_without_variant(&provider.effective_model());
        if seen.insert(id.clone()) {
            let vendor = provider.effective_provider_name();
            out.push(ModelChoice {
                supports_vision: vision(&id),
                effort_support: oven_llm::model_support(
                    &vendor,
                    ModelId::from(id.as_str()).wire_id(),
                ),
                provider: vendor.to_string(),
                id,
            });
        }
    }
    out
}

fn slug_without_variant(raw: &str) -> String {
    let id = ModelId::from(raw);
    match id.vendor() {
        Some(vendor) => format!("{}/{}", oven_llm::canonical_vendor(vendor), id.wire_id()),
        None => id.wire_id().to_string(),
    }
}

pub(crate) mod control;
mod edit;
mod lifecycle;
pub(crate) mod mailbox;
mod model;
mod permissions;
mod plugins;
pub(crate) mod scheduler;
pub(crate) mod shared;
mod snapshot;
mod title;
mod turn;
mod turn_diff;
pub(crate) mod watches;

#[cfg(test)]
#[path = "runtime_test.rs"]
mod tests;
