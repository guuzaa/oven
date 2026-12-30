//! Runtime-owned state. Frontends send commands and observe snapshots.
//! Only the driver holds the response senders and cancellation tokens.
use super::model::OverlayWriter;
use crate::core::state::context_window_of;
use oven_agent::{Selection, TurnContext};
use oven_errors::{Code, Report};
use oven_proto::{
    AgentId, AgentMode, AppEventKind, AppLevels, Command, CommandResult, Delivery, Input,
    QueuedInput, ToolPermission, TurnId,
};
use std::sync::Arc;
use tokio::sync::{mpsc, watch};

use super::shared::Shared;
use crate::core::config::AppConfig;

use super::lifecycle::Lifecycle;

use super::mailbox::Envelope;
use super::shared::queued_notice;
use crate::commands::{CommandOutcome, Model};
use crate::core::error::AppError;

/// Mutable state owned exclusively by the conversation driver.
pub(super) struct Control {
    pub shared: Arc<Shared>,
    pub config: AppConfig,
    selection: watch::Sender<Selection>,
    catalog: watch::Receiver<Arc<oven_models::Catalog>>,
    commands: mpsc::UnboundedReceiver<Envelope>,
    pub(super) writer: Option<OverlayWriter>,
    pub(super) lifecycle: Lifecycle,
    pub(super) approvals: super::permissions::Approvals,
    subagent_revision: u64,
}

impl Control {
    fn stop_subagent(&mut self, id: AgentId) {
        if !self.shared.subagents.cancel(id) {
            self.shared.events.emit_report(Report::new(
                Code::RequestFailed,
                format!("no subagent {id:?} to stop"),
            ));
        }
        self.sync_subagents();
    }

    fn stop_subagents(&mut self) {
        let stopped = self.shared.subagents.active();
        self.shared.subagents.cancel_all();
        self.shared.events.emit(AppEventKind::Notification {
            text: format!("cancelled {stopped} subagents"),
        });
        self.sync_subagents();
    }

    /// Mirrors the subagent registry into published state. The registry is
    /// the truth; the revision is what it read last, so a signal the
    /// registry did not change is dropped without copying the list — a
    /// subagent reports on every tool call it starts.
    pub(crate) fn sync_subagents(&mut self) {
        let current = self.shared.subagents.revision();
        if current == self.subagent_revision {
            return;
        }
        self.subagent_revision = current;
        let snapshot = Arc::new(self.shared.subagents.snapshot());
        self.shared
            .state
            .send_modify(|state| state.levels.subagents = snapshot);
    }

    pub(super) fn new(
        shared: Arc<Shared>,
        config: AppConfig,
        selection: Selection,
        commands: mpsc::UnboundedReceiver<Envelope>,
    ) -> Self {
        shared.subagents.set_parent(&selection);
        Self {
            shared,
            config,
            selection: watch::channel(selection).0,
            catalog: oven_models::subscribe(),
            commands,
            writer: None,
            lifecycle: Lifecycle::Idle,
            approvals: Default::default(),
            subagent_revision: 0,
        }
    }

    /// Consume a catalog update or one command. Dropping this future in
    /// select is safe: no await separates a command from its acknowledgement.
    pub(super) async fn next(&mut self) {
        let expires = self
            .approvals
            .challenge
            .as_ref()
            .map(|(_, at)| *at + std::time::Duration::from_secs(60));
        let command = tokio::select! {
            _ = async {
                if let Some(deadline) = expires {
                    tokio::time::sleep_until(deadline.into()).await;
                }
            }, if expires.is_some() => {
                self.approvals.challenge = None;
                self.publish_lifecycle();
                return;
            }
            _ = self.catalog.changed() => {
                self.reload_model_metadata();
                // Also repaint open pickers when only an output limit changed.
                self.update_selection(self.selection(), |_| true);
                return;
            }
            request_id = self.lifecycle.wait_closed() => {
                self.advance(Some(request_id));
                return;
            }
            command = self.commands.recv() => command,
        };
        let Some(command) = command else {
            self.shared.shutdown.cancel();
            return std::future::pending().await;
        };
        let result = self.handle(command.command);
        if let Some(receipt) = command.receipt {
            let _ = receipt.send(result);
        }
    }

    /// Keep polling the same operation across commands, including writes
    /// that must finish even if the turn was cancelled.
    pub(super) async fn drive<F: Future>(&mut self, work: F) -> F::Output {
        tokio::pin!(work);
        loop {
            tokio::select! {
                () = self.next() => {}
                result = &mut work => return result,
            }
        }
    }

    fn handle(&mut self, command: Command) -> Result<CommandResult, AppError> {
        if matches!(
            command,
            Command::SubmitHeadless { .. }
                | Command::Submit { .. }
                | Command::Schedule { .. }
                | Command::DeliverNow { .. }
                | Command::Respond { .. }
                | Command::FollowUpSubagent { .. }
                | Command::SetMode { .. }
                | Command::Rewind
        ) && !self.shared.project.current()
        {
            self.shared.watches().clear(&self.shared);
            self.shared.subagents.cancel_all();
            if let Lifecycle::Running { turn_id, .. } = self.lifecycle {
                self.cancel(turn_id);
            }
            return Err(AppError::Runtime(
                "Project access changed. Reopen the project before continuing.".into(),
            ));
        }
        match command {
            Command::ControllerChanged { connected } => self.controller_changed(connected),
            Command::SubmitHeadless { input } => {
                if self.native() {
                    return Ok(CommandResult::Refused);
                }
                let restricted = self.selection().permissions().guard_context();
                let allowed = match &input {
                    Input::Slash { name, args } if name == "permissions" => args.trim().is_empty(),
                    Input::Slash { name, .. } if restricted => {
                        matches!(name.as_str(), "trace" | "help")
                    }
                    Input::Shell(_) => !restricted,
                    _ => true,
                };
                if !allowed {
                    return Ok(CommandResult::Refused);
                }
                let mut queued = QueuedInput::new(input);
                queued.unattended = true;
                self.dispatch(queued.clone(), Delivery::NextTurn, false)?;
                return Ok(CommandResult::Submitted(queued));
            }
            Command::Submit { input } => {
                let queued = QueuedInput::new(input);
                self.dispatch(queued.clone(), Delivery::NextTurn, false)?;
                return Ok(CommandResult::Submitted(queued));
            }
            Command::Schedule { input, delivery } => {
                // Scheduled chat may be delivered straight into a running turn.
                // Revoke before enqueueing, including for CurrentTurn delivery.
                if !matches!(&input, Input::Slash { name, .. } if matches!(name.as_str(), "permissions" | "watch"))
                {
                    self.revoke_host();
                }
                let queued = QueuedInput::new(input);
                let id = queued.id;
                self.dispatch(queued, delivery, true)?;
                return Ok(CommandResult::Accepted(id));
            }
            Command::DeliverNow { id, turn_id } => {
                if self.approvals.disconnected
                    || !matches!(self.lifecycle, Lifecycle::Running { turn_id: active, .. } if active == turn_id)
                {
                    return Ok(CommandResult::Refused);
                }
                self.revoke_host();
                if !self.shared.inbox().deliver_now(id) {
                    return Ok(CommandResult::Refused);
                }
            }
            Command::Withdraw { id } => {
                return Ok(self
                    .shared
                    .inbox()
                    .withdraw(id)
                    .map(CommandResult::Withdrawn)
                    .unwrap_or(CommandResult::Refused));
            }
            Command::Rewind => {
                self.dispatch(QueuedInput::new(Input::Rewind), Delivery::NextTurn, false)?
            }
            Command::SetMode { mode } => self.set_mode(mode)?,
            Command::Cancel { turn_id } => self.cancel(turn_id),
            Command::FollowUpSubagent {
                id,
                prompt,
                interrupt,
            } => {
                let mut cx = TurnContext::new(
                    TurnId::next(),
                    self.shared.shutdown.child_token(),
                    self.selection(),
                );
                cx.session_id = self.shared.state.borrow().levels.session.id.clone();
                cx.check_operation("task", ToolPermission::Delegate)
                    .map_err(AppError::Runtime)?;
                self.shared.subagents.ask(id, prompt, interrupt, &cx)?;
                self.sync_subagents();
            }
            Command::StopSubagent { id } => self.stop_subagent(id),
            Command::StopSubagents => self.stop_subagents(),
            Command::CancelCompaction { id } => self.cancel_compaction(id),
            Command::Respond {
                request_id,
                response,
            } => {
                self.refresh_ptc();
                if !self.respond(request_id, response) {
                    return Ok(CommandResult::Refused);
                }
            }
        }
        Ok(CommandResult::Applied)
    }

    fn disable_plugin_handles(&self, id: &str) {
        let handles = self
            .shared
            .plugin_switches
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for h in handles.iter().filter_map(std::sync::Weak::upgrade) {
            if h.manifest().id == id {
                h.disable();
                self.shared
                    .state
                    .send_if_modified(|state| state.remove_plugin_status(id));
            }
        }
    }

    fn dispatch(
        &mut self,
        mut queued: QueuedInput,
        delivery: Delivery,
        deferred: bool,
    ) -> Result<(), AppError> {
        if self.native() && (queued.unattended || self.approvals.disconnected) {
            return Err(AppError::Runtime(
                "Native requires an interactive controller.".into(),
            ));
        }
        if let Input::Slash { name, args } = &queued.input
            && name == "watch"
        {
            if queued.unattended || self.approvals.disconnected {
                return Err(AppError::Runtime(
                    "Watch requires a live controller.".into(),
                ));
            }
            let response = self
                .shared
                .watches()
                .slash(args)
                .map_err(|error| AppError::Runtime(error.into()))?;
            self.shared.notify(response);
            return Ok(());
        }
        if let Input::Slash { name, args } = &queued.input
            && name == "permissions"
        {
            if !args.trim().is_empty()
                && (deferred || queued.unattended || self.approvals.disconnected)
            {
                return Err(AppError::Runtime(
                    "Permission changes require a live controller".into(),
                ));
            }
            return self.permissions_command(args);
        }
        if self.selection().permissions().guard_context()
            && matches!(queued.input, Input::Shell(_))
            && (deferred || self.lifecycle.phase().is_active() || self.approvals.disconnected)
        {
            return Err(AppError::Runtime(
                "Manual host commands require an idle controller".into(),
            ));
        }
        if matches!(queued.input, Input::Shell(_)) && self.selection().permissions().guard_context()
        {
            queued.manual_controller = Some(self.approvals.controller_epoch);
        }
        if let Input::Slash { name, .. } = &queued.input {
            if let Some(id) = super::plugins::disable_id(&queued.input) {
                self.disable_plugin_handles(id);
            }
            queued.plugin_generation = self
                .shared
                .state
                .borrow()
                .plugins
                .iter()
                .find(|p| p.commands.iter().any(|(n, _)| n == name))
                .and_then(|p| p.generation);
        }
        let input = &queued.input;
        if matches!(input, Input::Edit { .. }) && !self.lifecycle.phase().is_idle() {
            return Err(Report::new(
                Code::AgentBusy,
                "Wait for the current turn to finish before editing.",
            )
            .into());
        }
        if let Input::Edit {
            images: Some(images),
            ..
        } = input
            && !images.is_empty()
        {
            crate::images::validate_attachments(images)?;
            self.shared.check_vision()?;
        }
        if let Input::Images { images, .. } = input {
            crate::images::validate_attachments(images)?;
            self.shared.check_vision()?;
        }
        if self.lifecycle.phase().is_active() {
            if let Input::Slash { name, args } = input {
                if name == "mode" {
                    return self.mode_command(args);
                }
                if matches!(name.as_str(), "ask" | "plan")
                    && !args.trim().is_empty()
                    && let Some(outcome) =
                        self.shared
                            .slash
                            .run_shared(&self.shared.subagents, name, args)?
                {
                    return self.apply_policy(outcome);
                }
            }
            if let Input::Slash { name, args } = input
                && name == Model::NAME
            {
                self.model_command(args);
                return Ok(());
            }
            let bundled_command = matches!(
                input,
                Input::Slash { name, .. } if self.shared.state.borrow().has_bundled_command(name)
            );
            if !bundled_command
                && queued.plugin_generation.is_none()
                && self.shared.apply_now(input)
            {
                return Ok(());
            }
            if let Some(text) = queued_notice(input) {
                self.shared.notify(text);
            }
        }
        let current = delivery == Delivery::CurrentTurn
            && matches!(self.lifecycle, Lifecycle::Running { .. });
        self.shared.inbox().schedule(queued, current, deferred);
        Ok(())
    }

    pub(super) fn native(&self) -> bool {
        self.selection.borrow().permissions().profile == oven_proto::PermissionProfile::Native
    }

    pub(super) fn integrations(&self) -> bool {
        self.selection.borrow().permissions().integrations() && self.shared.project.current()
    }

    pub(super) fn selection(&self) -> Selection {
        self.selection.borrow().clone()
    }

    pub(super) fn selection_updates(&self) -> watch::Receiver<Selection> {
        self.selection.subscribe()
    }

    /// This is the only write path for the next step's selection and its public projection.
    pub(super) fn update_selection(
        &self,
        next: Selection,
        update_provider: impl FnOnce(&mut AppLevels) -> bool,
    ) {
        let (model, effort) = next.model();
        let window = context_window_of(&self.shared.router_snapshot(), model.as_str());
        let mode = next.mode();
        let planning = next.planning();
        let ask = next.ask();
        let permissions = next.permissions();
        let changed = self.selection.send_if_modified(|current| {
            if *current == next {
                return false;
            }
            *current = next;
            true
        });
        self.shared.state.send_if_modified(|state| {
            let levels = &mut state.levels;
            let provider_changed = update_provider(levels);
            if !changed && !provider_changed && levels.context_window == window {
                return false;
            }
            levels.permissions.settings = permissions;
            levels.mode = mode;
            levels.planning = planning;
            levels.ask_restricted = ask;
            levels.model = model.to_string();
            levels.reasoning_effort = effort;
            levels.context_window = window;
            true
        });
    }

    pub(super) fn mode_command(&mut self, args: &str) -> Result<(), AppError> {
        self.refresh_ptc();
        let modes = self.shared.state.borrow().modes.clone();
        let name = args.trim();
        if name.is_empty() {
            self.shared.notify(format!(
                "Current mode: {} · {}",
                self.selection().mode().label(),
                modes
                    .iter()
                    .map(|m| m.label())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        } else {
            let mode = modes
                .iter()
                .find(|m| m.label() == name)
                .ok_or_else(|| AppError::Runtime(format!("unavailable mode {name}")))?;
            self.set_mode(*mode)?;
            self.shared
                .notify(format!("mode switched to {}", mode.label()));
        }
        Ok(())
    }

    pub(super) fn apply_policy(&mut self, outcome: CommandOutcome) -> Result<(), AppError> {
        let mut next = self.selection();
        let (name, on) = match outcome {
            CommandOutcome::Planning(enabled) => {
                next.set_planning(enabled).map_err(AppError::Runtime)?;
                ("planning", enabled)
            }
            CommandOutcome::AskRestricted(enabled) => {
                next.set_ask(enabled);
                ("ask restrictions", enabled)
            }
            _ => return Err(AppError::Runtime("unexpected policy".into())),
        };
        self.change_policy(next);
        self.shared
            .notify(format!("{name} {}", if on { "on" } else { "off" }));
        Ok(())
    }

    // Revoke on the next mode query or change. A newly authorized tool still
    // needs a fresh session to mount it. The worker checks every host batch.
    fn refresh_ptc(&mut self) {
        if self.shared.state.borrow().levels.ptc_isolation
            == Some(oven_proto::PtcIsolation::Process)
            && !oven_js::ptc::available()
        {
            let mut next = self.selection();
            if next.mode() == AgentMode::Ptc {
                let fallback = next.modes().into_iter().find(|m| *m != AgentMode::Ptc);
                next.set_mode(fallback.unwrap_or(AgentMode::Agent));
                self.change_policy(next);
            }
            self.shared.state.send_modify(|state| {
                state.levels.ptc_isolation = None;
                Arc::make_mut(&mut state.modes).retain(|mode| *mode != AgentMode::Ptc);
            });
        }
    }

    pub(super) fn set_mode(&mut self, mode: AgentMode) -> Result<(), AppError> {
        self.refresh_ptc();
        let mut next = self.selection();
        if !self.shared.state.borrow().modes.contains(&mode) {
            match mode {
                AgentMode::Ask => next.set_ask(true),
                AgentMode::Plan => next.set_planning(true).map_err(AppError::Runtime)?,
                _ => {
                    return Err(AppError::Runtime(format!(
                        "unavailable mode {}",
                        mode.label()
                    )));
                }
            }
        } else {
            if mode == AgentMode::Ptc
                && self
                    .shared
                    .router_snapshot()
                    .resolve_model(&next.model().0)
                    .is_some_and(|m| !m.capabilities.supports_tools)
            {
                return Err(AppError::Runtime(
                    "PTC requires a model with tool support".into(),
                ));
            }
            next.set_mode(mode);
        }
        self.change_policy(next);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::subagent::Subagents;
    use crate::core::event::EventBus;
    use crate::core::state::app_state;
    use crate::runtime::scheduler::Scheduler;
    use oven_agent::{Agent, CancellationToken, PendingRequest, UserRequest};
    use oven_llm::Router;
    use oven_proto::AppPhase;
    use oven_proto::{AnswerResponse, AppEvent, ApprovalDecision, LoopLimitDecision, SessionState};
    use oven_proto::{TurnId, UserRequestId, UserResponse};
    use tokio::sync::{mpsc, oneshot};

    fn control() -> Control {
        let agent = Agent::new(Router::new(), Vec::new());
        let state = app_state(
            &agent,
            Default::default(),
            Vec::new(),
            SessionState::default(),
        );
        let state = crate::runtime::snapshot::Publisher::new(state);
        let shared = Shared::new(
            state,
            EventBus::new(),
            Subagents::bare(agent.id(), agent.router_handle()),
            &agent,
            None,
            Arc::new(Scheduler::default()),
            tokio::sync::watch::channel(true).1,
        );
        Control::new(
            Arc::new(shared),
            AppConfig::default(),
            agent.selection(),
            mpsc::unbounded_channel().1,
        )
    }

    #[test]
    fn native_handoff_exposes_unclaimed_direct_submissions_for_withdrawal() {
        let mut c = control();
        c.shared.inbox().attach(c.shared.state.clone());
        let mut selection = c.selection();
        selection.set_permissions(oven_proto::PermissionSettings {
            profile: oven_proto::PermissionProfile::Native,
            ..Default::default()
        });
        c.change_policy(selection);
        let input = Input::Chat("still pending".into());
        let CommandResult::Submitted(queued) = c
            .handle(Command::Submit {
                input: input.clone(),
            })
            .unwrap()
        else {
            panic!("ordinary submission was refused");
        };
        assert!(!c.shared.state.borrow().queued_inputs[0].deferred);
        for connected in [false, true] {
            c.handle(Command::ControllerChanged { connected }).unwrap();
            assert!(c.shared.inbox().pop().is_none());
            let state = c.shared.state.borrow();
            assert_eq!(state.queued_inputs.len(), 1);
            assert_eq!(state.queued_inputs[0].id, queued.id);
            assert!(state.queued_inputs[0].deferred);
        }
        assert_eq!(
            c.handle(Command::Withdraw { id: queued.id }).unwrap(),
            CommandResult::Withdrawn(input)
        );
        assert!(c.shared.state.borrow().queued_inputs.is_empty());
    }

    #[test]
    fn host_review_requires_an_idle_interactive_controller() {
        let mut c = control();
        c.config
            .permissions
            .get_or_insert_default()
            .allow_host_exception = Some(true);
        c.approvals.disconnected = true;
        assert!(c.permissions_command("host-once").is_err());
        c.approvals.disconnected = false;
        let headless = Command::SubmitHeadless {
            input: Input::Slash {
                name: "permissions".into(),
                args: "host-once".into(),
            },
        };
        assert!(matches!(
            c.handle(headless).unwrap(),
            CommandResult::Refused
        ));
        for plan in [false, true] {
            c.permissions_command("host-once").unwrap();
            let mut next = c.selection().with_planning(true);
            next.set_ask(!plan);
            next.set_planning(plan).unwrap();
            c.change_policy(next);
            assert!(!c.selection().permissions().allow_host_exception);
            assert!(c.permissions_command("host-once").is_err());
            let mut next = c.selection();
            next.set_ask(false);
            next.set_planning(false).unwrap();
            c.change_policy(next);
            assert!(!c.selection().permissions().allow_host_exception);
        }
        c.permissions_command("host-once").unwrap();
        assert!(c.selection().permissions().allow_host_exception);
        c.permissions_command("revoke").unwrap();
        assert!(!c.selection().permissions().allow_host_exception);
        let cancel = CancellationToken::new();
        c.begin_turn(TurnId::next(), cancel.clone());
        assert!(c.permissions_command("host-once").is_err());
        assert!(!cancel.is_cancelled());
        assert!(!c.selection().permissions().allow_host_exception);
    }

    #[test]
    fn permissions_receipts_keep_queries_and_confirmations_complete() {
        use oven_proto::{PermissionReceipt as Receipt, PermissionSettings};
        use std::time::Duration;
        let mut c = control();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("workspace-name-".repeat(4));
        std::fs::create_dir(&root).unwrap();
        c.approvals.full_root = Some((root.clone(), oven_host::GuardedRoot::new(&root).unwrap()));
        let policy = c.config.permissions.get_or_insert_default();
        policy.allow_full_access = Some(true);
        policy.allow_host_exception = Some(true);
        let mut events = subscribe(&c.shared);
        let mut submit = |c: &mut Control, arg: &str| {
            c.permissions_command(arg).unwrap();
            let mut notices = Vec::new();
            while let Ok(event) = events.try_recv() {
                if let AppEventKind::Notification { text } = &event.kind {
                    notices.push(text.clone());
                }
            }
            assert_eq!(notices.len(), 1);
            notices.pop().unwrap()
        };
        for i in 0..40 {
            c.approvals
                .origins
                .insert(format!("https://site{i}.example"));
        }
        let report = submit(&mut c, "");
        assert!(report.contains("https://site0.example"));
        assert!(report.contains("https://site39.example"));
        assert_eq!(
            PermissionSettings::notice_duration(&report),
            Some(Duration::from_secs(20))
        );
        assert_eq!(
            submit(&mut c, "revoke https://site1.example"),
            Receipt::RevokeOrigin.text()
        );
        let challenge = submit(&mut c, "full-access");
        let confirm = format!("confirm-full {}", c.approvals.challenge.as_ref().unwrap().0);
        assert!(challenge.contains(&"workspace-name-".repeat(4)));
        assert!(challenge.contains("credentials and network"));
        assert!(challenge.contains(&format!("/permissions {confirm} within 60 seconds")));
        assert_eq!(
            PermissionSettings::notice_duration(&challenge),
            Some(Duration::from_secs(60))
        );
        for (arg, receipt) in [
            (confirm.as_str(), Receipt::FullAccess),
            ("workspace", Receipt::Workspace),
            ("host-once", Receipt::HostReview),
            ("revoke", Receipt::Revoke),
            ("never", Receipt::Never),
            ("on-request", Receipt::OnRequest),
            ("retry", Receipt::Retry),
            ("read-only", Receipt::ReadOnly),
        ] {
            let text = submit(&mut c, arg);
            assert_eq!(Receipt::from_notice(&text), Some(receipt));
            assert_eq!(PermissionSettings::notice_duration(&text), None);
            assert_eq!(text.lines().count(), 1);
            assert!(text.len() <= 96);
        }
    }

    #[test]
    fn full_access_requires_fresh_local_confirmation_and_is_revocable() {
        use oven_proto::PermissionProfile::{FullAccess, Workspace};
        let mut c = control();
        assert_eq!(c.selection().permissions().profile, Workspace);
        assert!(c.permissions_command("host-once").is_err());
        assert!(c.permissions_command("full-access").is_err());
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        std::fs::create_dir(&root).unwrap();
        c.approvals.full_root = Some((root.clone(), oven_host::GuardedRoot::new(&root).unwrap()));
        c.config
            .permissions
            .get_or_insert_default()
            .allow_full_access = Some(true);
        c.permissions_command("full-access-ui").unwrap();
        let published = c.shared.state.borrow().levels.permissions.clone();
        assert!(published.full_access_allowed);
        let token = published.full_access_challenge.unwrap();
        assert_eq!(published.settings.profile, Workspace);
        c.permissions_command("cancel-full").unwrap();
        assert!(
            c.shared
                .state
                .borrow()
                .levels
                .permissions
                .full_access_challenge
                .is_none()
        );
        assert!(
            c.permissions_command(&format!("confirm-full {token}"))
                .is_err()
        );
        let request = |c: &mut Control| {
            c.permissions_command("full-access").unwrap();
            assert_eq!(c.selection().permissions().profile, Workspace);
            format!("confirm-full {}", c.approvals.challenge.as_ref().unwrap().0)
        };
        let confirmation = request(&mut c);
        c.controller_changed(true);
        assert!(c.permissions_command(&confirmation).is_err());
        let confirmation = request(&mut c);
        c.approvals.challenge.as_mut().unwrap().1 -= std::time::Duration::from_secs(61);
        assert!(c.permissions_command(&confirmation).is_err());
        let confirmation = request(&mut c);
        assert!(c.permissions_command("confirm-full wrong").is_err());
        assert!(c.permissions_command(&confirmation).is_err());
        for revoke in ["workspace", "revoke", "disconnect", "reset", "never"] {
            let confirmation = request(&mut c);
            c.permissions_command(&confirmation).unwrap();
            assert_eq!(c.selection().permissions().profile, FullAccess);
            let mut child = c.selection();
            child.restrict_child(&c.selection(), false);
            assert_eq!(child.permissions().profile, Workspace);
            match revoke {
                "disconnect" => {
                    c.controller_changed(false);
                    c.controller_changed(true);
                }
                "reset" => c.reset_grants(),
                other => c.permissions_command(other).unwrap(),
            }
            assert_eq!(c.selection().permissions().profile, Workspace);
            assert!(c.permissions_command(&confirmation).is_err());
        }
        assert!(c.permissions_command("full-access").is_err());
        c.permissions_command("on-request").unwrap();
        let confirmation = request(&mut c);
        std::fs::rename(&root, dir.path().join("old")).unwrap();
        std::fs::create_dir(&root).unwrap();
        assert!(c.permissions_command(&confirmation).is_err());
    }

    fn phase(shared: &Shared) -> AppPhase {
        shared.state.borrow().levels.phase.clone()
    }

    fn subscribe(shared: &Shared) -> mpsc::UnboundedReceiver<Arc<AppEvent>> {
        shared.events.subscribers().subscribe()
    }

    fn resolved_ids(rx: &mut mpsc::UnboundedReceiver<Arc<AppEvent>>) -> Vec<UserRequestId> {
        let mut ids = Vec::new();
        while let Ok(event) = rx.try_recv() {
            if let AppEventKind::RequestResolved { request_id } = event.kind {
                ids.push(request_id);
            }
        }
        ids
    }

    fn web(
        control: &Control,
        origin: &str,
    ) -> (PendingRequest, oneshot::Receiver<ApprovalDecision>) {
        let (responder, reply) = oneshot::channel();
        let request = PendingRequest {
            request_id: UserRequestId::next(),
            request: UserRequest::ApproveTool {
                spec: Box::new(oven_proto::ApprovalSpec {
                    operation_id: UserRequestId::next(),
                    policy_epoch: control.selection().epoch(),
                    controller_epoch: 0,
                    principal: oven_proto::Principal::Agent,
                    scope: oven_proto::ApprovalScope::WebGet {
                        origin: origin.into(),
                    },
                }),
                call_id: oven_proto::ToolCallId::next(),
                name: "web_fetch".into(),
                view: oven_proto::ToolView::named(format!("GET {origin}/")),
                responder,
            },
        };
        (request, reply)
    }

    fn host_controller() -> Control {
        let mut c = control();
        c.config
            .permissions
            .get_or_insert_default()
            .allow_host_exception = Some(true);
        c.permissions_command("workspace").unwrap();
        c
    }

    #[test]
    fn queued_inputs_block_host_review_without_losing_the_input() {
        let mut c = host_controller();
        for delivery in [Delivery::CurrentTurn, Delivery::NextTurn] {
            assert!(
                c.handle(Command::Schedule {
                    input: Input::Slash {
                        name: "permissions".into(),
                        args: "host-once".into()
                    },
                    delivery,
                })
                .is_err()
            );
        }
        assert!(!c.selection().permissions().allow_host_exception);
        let CommandResult::Submitted(queued) = c
            .handle(Command::Submit {
                input: Input::Chat("pending".into()),
            })
            .unwrap()
        else {
            panic!("input refused")
        };
        assert!(c.shared.inbox().has_input());
        assert!(c.permissions_command("host-once").is_err());
        assert!(!c.selection().permissions().allow_host_exception);
        assert!(matches!(
            c.handle(Command::Withdraw { id: queued.id }).unwrap(),
            CommandResult::Withdrawn(_)
        ));
        c.permissions_command("host-once").unwrap();
    }

    #[test]
    fn identical_host_commands_each_require_fresh_review_and_confirmation() {
        use oven_proto::{AgentEvent, ApprovalDecision::*, ApprovalScope, ToolEvent};
        let mut c = host_controller();
        c.permissions_command("host-once").unwrap();
        let id = TurnId::next();
        c.begin_turn(id, CancellationToken::new());
        let pending = [(); 2].map(|()| {
            let (responder, reply) = oneshot::channel();
            let request_id = UserRequestId::next();
            let request = UserRequest::ApproveTool {
                spec: Box::new(oven_proto::ApprovalSpec {
                    operation_id: UserRequestId::next(),
                    policy_epoch: c.selection().epoch(),
                    controller_epoch: 0,
                    principal: oven_proto::Principal::Agent,
                    scope: ApprovalScope::HostOnce,
                }),
                call_id: oven_proto::ToolCallId::next(),
                name: "shell".into(),
                view: oven_proto::ToolView::named("echo identical"),
                responder,
            };
            assert!(c.submit(
                id,
                PendingRequest {
                    request_id,
                    request
                }
            ));
            (request_id, reply)
        });
        let answer = UserResponse::Approval;
        for (review, mut reply) in pending {
            assert!(!c.respond(review, answer(Approved)));
            assert!(!c.respond(review, answer(ConfirmHostOnce)));
            assert!(c.respond(review, answer(ReviewHost)));
            assert!(matches!(
                reply.try_recv(),
                Err(oneshot::error::TryRecvError::Empty)
            ));
            let Some((
                _,
                AgentEvent::Tool(ToolEvent::ApprovalRequested {
                    request_id,
                    spec: Some(spec),
                    view,
                    ..
                }),
            )) = c.shared.state.borrow().pending_request.clone()
            else {
                panic!("missing confirmation")
            };
            assert_eq!(spec.scope, ApprovalScope::HostOnce);
            assert_eq!(view.summary, "echo identical");
            assert_ne!(request_id, review);
            assert!(!c.respond(review, answer(ConfirmHostOnce)));
            assert!(c.respond(request_id, answer(ConfirmHostOnce)));
            assert_eq!(reply.try_recv().unwrap(), ConfirmHostOnce);
            assert!(!c.respond(request_id, answer(ConfirmHostOnce)));
        }
        assert_eq!(phase(&c.shared), AppPhase::Running { turn_id: id });
    }

    #[test]
    fn scoped_grants_recheck_the_queue_and_revoke_in_flight() {
        let mut c = control();
        c.permissions_command("workspace").unwrap();
        let id = TurnId::next();
        let token = CancellationToken::new();
        c.begin_turn(id, token.clone());
        let mut pending = Vec::new();
        for origin in [
            "https://docs.rs",
            "https://docs.rs",
            "https://docs.rs",
            "https://example.org",
        ] {
            let (req, rx) = web(&c, origin);
            pending.push((req.request_id, rx));
            assert!(c.submit(id, req));
        }
        assert_eq!(c.shared.state.borrow().levels.permissions.pending, 4);
        let answer = UserResponse::Approval;
        assert!(!c.respond(pending[0].0, answer(ApprovalDecision::ConfirmHostOnce)));
        assert!(c.respond(pending[0].0, answer(ApprovalDecision::Approved)));
        assert_eq!(pending[0].1.try_recv().unwrap(), ApprovalDecision::Approved);
        assert!(pending[1].1.try_recv().is_err());
        assert!(c.respond(pending[1].0, answer(ApprovalDecision::AllowSessionOrigin)));
        assert_eq!(pending[2].1.try_recv().unwrap(), ApprovalDecision::Approved);
        assert!(pending[3].1.try_recv().is_err());
        assert_eq!(c.shared.state.borrow().levels.permissions.pending, 1);
        assert!(c.respond(pending[3].0, answer(ApprovalDecision::Rejected)));
        let (req, mut rx) = web(&c, "https://example.org");
        assert!(c.submit(id, req));
        assert_eq!(rx.try_recv().unwrap(), ApprovalDecision::Rejected);
        c.end_turn();
        let id = TurnId::next();
        c.begin_turn(id, token.clone());
        let (req, mut rx) = web(&c, "https://docs.rs");
        assert!(c.submit(id, req));
        assert_eq!(rx.try_recv().unwrap(), ApprovalDecision::Approved);
        c.permissions_command("revoke https://docs.rs").unwrap();
        assert!(token.is_cancelled());
        assert!(c.approvals.origins.is_empty());
    }

    #[test]
    fn takeover_reissues_only_the_pending_request_and_disconnect_declines() {
        let mut c = control();
        c.permissions_command("workspace").unwrap();
        let id = TurnId::next();
        c.begin_turn(id, CancellationToken::new());
        let (req, mut rx) = web(&c, "https://docs.rs");
        let first = req.request_id;
        c.submit(id, req);
        let (limit, mut answer) = loop_limit();
        c.submit(id, limit);
        c.controller_changed(true);
        let Some((
            _,
            oven_proto::AgentEvent::Tool(oven_proto::ToolEvent::ApprovalRequested {
                request_id,
                spec: Some(spec),
                ..
            }),
        )) = c.shared.state.borrow().pending_request.clone()
        else {
            panic!()
        };
        assert_ne!(first, request_id);
        assert_eq!(spec.controller_epoch, 1);
        assert!(!c.respond(first, UserResponse::Approval(ApprovalDecision::Approved)));
        c.controller_changed(false);
        assert_eq!(rx.try_recv().unwrap(), ApprovalDecision::Rejected);
        assert_eq!(answer.try_recv().unwrap(), LoopLimitDecision::Exit);
        assert!(c.shared.state.borrow().pending_request.is_none());
        assert!(!c.respond(
            request_id,
            UserResponse::Approval(ApprovalDecision::Approved)
        ));
    }

    #[tokio::test]
    async fn dropped_waiter_cannot_create_a_grant_or_block_the_queue() {
        let mut c = control();
        c.permissions_command("workspace").unwrap();
        let turn = TurnId::next();
        c.begin_turn(turn, CancellationToken::new());
        let (request, rx) = web(&c, "https://docs.rs");
        let old = request.request_id;
        c.submit(turn, request);
        let (next, mut answer) = loop_limit();
        let active = next.request_id;
        c.submit(turn, next);
        drop(rx);
        let closed = c.lifecycle.wait_closed().await;
        assert_eq!(closed, old);
        c.advance(Some(closed));
        assert!(!c.respond(
            old,
            UserResponse::Approval(ApprovalDecision::AllowSessionOrigin)
        ));
        assert!(c.approvals.origins.is_empty());
        assert!(c.respond(active, UserResponse::LoopLimit(LoopLimitDecision::Exit)));
        assert_eq!(answer.try_recv().unwrap(), LoopLimitDecision::Exit);
    }

    #[test]
    fn policy_change_invalidates_visible_and_queued_requests() {
        let mut c = control();
        c.permissions_command("workspace").unwrap();
        let turn = TurnId::next();
        let token = CancellationToken::new();
        c.begin_turn(turn, token.clone());
        let (request, mut rx) = web(&c, "https://docs.rs");
        let old = request.request_id;
        c.submit(turn, request);
        let (next, mut answer) = loop_limit();
        c.submit(turn, next);
        c.permissions_command("read-only").unwrap();
        assert!(token.is_cancelled());
        assert!(rx.try_recv().is_err() && answer.try_recv().is_err());
        assert!(!c.respond(
            old,
            UserResponse::Approval(ApprovalDecision::AllowSessionOrigin)
        ));
        assert!(c.permissions_command("workspace").is_err());
        assert_eq!(c.shared.state.borrow().levels.permissions.pending, 0);
    }

    #[test]
    fn queue_is_bounded_and_cancellation_drops_all_responders() {
        let mut c = control();
        let id = TurnId::next();
        c.begin_turn(id, CancellationToken::new());
        let mut replies = Vec::new();
        for _ in 0..17 {
            let (req, rx) = loop_limit();
            assert!(c.submit(id, req));
            replies.push(rx);
        }
        let (req, mut rx) = loop_limit();
        assert!(!c.submit(id, req));
        assert_eq!(rx.try_recv().unwrap(), LoopLimitDecision::Exit);
        c.cancel(id);
        assert!(
            replies
                .iter_mut()
                .all(|r| matches!(r.try_recv(), Err(oneshot::error::TryRecvError::Closed)))
        );
        assert_eq!(c.shared.state.borrow().levels.permissions.pending, 0);
    }

    fn loop_limit() -> (PendingRequest, oneshot::Receiver<LoopLimitDecision>) {
        let (responder, reply) = oneshot::channel();
        let request = PendingRequest {
            request_id: UserRequestId::next(),
            request: UserRequest::LoopLimit {
                max_iters: 1,
                responder,
            },
        };
        (request, reply)
    }

    #[test]
    fn cancel_of_another_turn_leaves_the_running_one_alone() {
        let mut control = control();
        let running = TurnId::next();
        let cancel = CancellationToken::new();
        control.begin_turn(running, cancel.clone());

        control.cancel(TurnId::next());

        assert!(!cancel.is_cancelled());
        assert_eq!(
            phase(&control.shared),
            AppPhase::Running { turn_id: running }
        );

        control.cancel(running);

        assert!(cancel.is_cancelled());
        assert_eq!(
            phase(&control.shared),
            AppPhase::Cancelling { turn_id: running }
        );
    }

    #[test]
    fn cancel_after_the_turn_ended_does_nothing() {
        let mut control = control();
        let turn_id = TurnId::next();
        let cancel = CancellationToken::new();
        control.begin_turn(turn_id, cancel.clone());
        control.end_turn();

        control.cancel(turn_id);

        assert!(!cancel.is_cancelled());
    }

    #[test]
    fn reconnect_observes_phase_request_and_revision_together() {
        let mut control = control();
        let id = TurnId::next();
        control.begin_turn(id, CancellationToken::new());
        let before = control.shared.state.borrow().clone();
        let (request, _reply) = loop_limit();
        let request_id = request.request_id;
        assert!(control.submit(id, request));
        let watch = control.shared.state.subscribe();
        let awaiting = watch.borrow().clone();
        assert!(awaiting.revision > before.revision);
        assert_eq!(awaiting.levels.phase, AppPhase::Awaiting { turn_id: id });
        assert!(
            matches!(awaiting.pending_request,Some((turn,oven_proto::AgentEvent::Turn(oven_proto::TurnEvent::LoopLimitReached{request_id:pending,..}))) if turn==id && pending==request_id)
        );
        assert!(Arc::ptr_eq(&before.history, &awaiting.history));
        let mut events = subscribe(&control.shared);
        control.cancel(id);
        let cancelled = watch.borrow().clone();
        assert_eq!(cancelled.levels.phase, AppPhase::Cancelling { turn_id: id });
        assert!(cancelled.pending_request.is_none());
        assert!(cancelled.revision > awaiting.revision);
        assert!(!control.respond(
            request_id,
            UserResponse::LoopLimit(LoopLimitDecision::Continue)
        ));
        control.end_turn();
        assert_eq!(resolved_ids(&mut events), [request_id]);
    }

    #[test]
    fn cancellation_hides_the_request_before_the_turn_ends() {
        let mut control = control();
        let turn_id = TurnId::next();
        control.begin_turn(turn_id, CancellationToken::new());
        let (request, _reply) = loop_limit();
        assert!(control.submit(turn_id, request));
        assert_eq!(
            control
                .shared
                .state
                .borrow()
                .pending_request
                .as_ref()
                .unwrap()
                .0,
            turn_id
        );
        control.cancel(turn_id);
        assert!(control.shared.state.borrow().pending_request.is_none());
    }

    #[test]
    fn a_request_moves_the_phase_to_awaiting_until_it_is_answered() {
        let mut control = control();
        let turn_id = TurnId::next();
        control.begin_turn(turn_id, CancellationToken::new());
        let (request, mut reply) = loop_limit();
        let request_id = request.request_id;

        assert!(control.submit(turn_id, request));
        assert_eq!(phase(&control.shared), AppPhase::Awaiting { turn_id });

        let mut events = subscribe(&control.shared);
        control.respond(request_id, UserResponse::LoopLimit(LoopLimitDecision::Exit));

        assert_eq!(phase(&control.shared), AppPhase::Running { turn_id });
        assert_eq!(reply.try_recv().unwrap(), LoopLimitDecision::Exit);
        assert_eq!(resolved_ids(&mut events), vec![request_id]);

        control.end_turn();
        assert!(resolved_ids(&mut events).is_empty());
    }

    #[test]
    fn a_request_for_a_turn_that_is_not_running_is_refused() {
        let mut control = control();
        control.begin_turn(TurnId::next(), CancellationToken::new());

        assert!(!control.submit(TurnId::next(), loop_limit().0));
    }

    #[test]
    fn a_reply_of_the_wrong_kind_keeps_the_request_open() {
        let mut control = control();
        let turn_id = TurnId::next();
        control.begin_turn(turn_id, CancellationToken::new());
        let (request, mut reply) = loop_limit();
        let request_id = request.request_id;
        control.submit(turn_id, request);

        let mut events = subscribe(&control.shared);
        control.respond(
            request_id,
            UserResponse::Approval(ApprovalDecision::Approved),
        );
        control.respond(request_id, UserResponse::Answer(AnswerResponse::Declined));

        assert_eq!(phase(&control.shared), AppPhase::Awaiting { turn_id });
        assert!(reply.try_recv().is_err());
        assert!(resolved_ids(&mut events).is_empty());

        control.respond(
            request_id,
            UserResponse::LoopLimit(LoopLimitDecision::Continue),
        );

        assert_eq!(reply.try_recv().unwrap(), LoopLimitDecision::Continue);
    }

    #[test]
    fn a_reply_to_another_request_is_ignored() {
        let mut control = control();
        let turn_id = TurnId::next();
        control.begin_turn(turn_id, CancellationToken::new());
        let (request, _reply) = loop_limit();
        control.submit(turn_id, request);

        control.respond(
            UserRequestId::next(),
            UserResponse::LoopLimit(LoopLimitDecision::Exit),
        );

        assert_eq!(phase(&control.shared), AppPhase::Awaiting { turn_id });
    }

    #[test]
    fn respond_with_no_turn_running_does_nothing() {
        let mut control = control();

        control.respond(
            UserRequestId::next(),
            UserResponse::LoopLimit(LoopLimitDecision::Exit),
        );

        assert_eq!(phase(&control.shared), AppPhase::Idle);
    }

    #[test]
    fn ending_a_turn_resolves_the_request_it_was_still_holding() {
        let mut control = control();
        let turn_id = TurnId::next();
        control.begin_turn(turn_id, CancellationToken::new());
        let (request, _reply) = loop_limit();
        let request_id = request.request_id;
        control.submit(turn_id, request);
        let mut events = subscribe(&control.shared);

        control.end_turn();

        assert_eq!(resolved_ids(&mut events), vec![request_id]);
    }

    #[test]
    fn a_later_request_waits_for_the_head() {
        let mut control = control();
        let turn_id = TurnId::next();
        control.begin_turn(turn_id, CancellationToken::new());
        let (first, _reply) = loop_limit();
        let first_id = first.request_id;
        control.submit(turn_id, first);
        let mut events = subscribe(&control.shared);
        let (second, _reply) = loop_limit();
        let second_id = second.request_id;

        assert!(control.submit(turn_id, second));

        assert!(resolved_ids(&mut events).is_empty());
        let exit = UserResponse::LoopLimit(LoopLimitDecision::Exit);
        assert!(!control.respond(second_id, exit.clone()));
        assert!(control.respond(first_id, exit.clone()));
        assert_eq!(resolved_ids(&mut events), vec![first_id]);
        assert!(!control.respond(first_id, exit.clone()));
        assert!(control.respond(second_id, exit));
        assert_eq!(resolved_ids(&mut events), vec![second_id]);
    }

    #[test]
    fn cancelling_compaction_is_idempotent() {
        let mut control = control();
        let cancel = control.begin_compaction();
        let AppPhase::Compacting { id } = phase(&control.shared) else {
            panic!()
        };
        assert!(matches!(
            phase(&control.shared),
            AppPhase::Compacting { .. }
        ));

        control.cancel_compaction(id);
        control.cancel_compaction(id);

        assert!(cancel.is_cancelled());
        control.end_compaction();
        let next = control.begin_compaction();
        control.handle(Command::CancelCompaction { id }).unwrap();
        assert!(!next.is_cancelled());
        assert!(cancel.is_cancelled());
    }
}
