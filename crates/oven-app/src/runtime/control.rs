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
        Self {
            shared,
            config,
            selection: watch::channel(selection).0,
            catalog: oven_models::subscribe(),
            commands,
            writer: None,
            lifecycle: Lifecycle::Idle,
            subagent_revision: 0,
        }
    }

    /// Consume a catalog update or one command. Dropping this future in
    /// select is safe: no await separates a command from its acknowledgement.
    pub(super) async fn next(&mut self) {
        let command = tokio::select! {
            _ = self.catalog.changed() => {
                self.reload_model_metadata();
                // Also repaint open pickers when only an output limit changed.
                self.update_selection(self.selection(), |_| true);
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
        match command {
            Command::Submit { input } => {
                let queued = QueuedInput::new(input);
                self.dispatch(queued.clone(), Delivery::NextTurn, false)?;
                return Ok(CommandResult::Submitted(queued));
            }
            Command::Schedule { input, delivery } => {
                let queued = QueuedInput::new(input);
                let id = queued.id;
                self.dispatch(queued, delivery, true)?;
                return Ok(CommandResult::Accepted(id));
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
                cx.check_operation("task", ToolPermission::External)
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
                self.shared.state.send_if_modified(|state| {
                    Arc::make_mut(&mut state.plugin_status).remove(id).is_some()
                });
            }
        }
    }

    fn dispatch(
        &mut self,
        mut queued: QueuedInput,
        delivery: Delivery,
        deferred: bool,
    ) -> Result<(), AppError> {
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
            levels.mode = mode;
            levels.planning = planning;
            levels.ask_restricted = ask;
            levels.model = model.to_string();
            levels.reasoning_effort = effort;
            levels.context_window = window;
            true
        });
    }

    pub(super) fn mode_command(&self, args: &str) -> Result<(), AppError> {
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

    pub(super) fn apply_policy(&self, outcome: CommandOutcome) -> Result<(), AppError> {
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
        self.update_selection(next, |_| false);
        self.shared
            .notify(format!("{name} {}", if on { "on" } else { "off" }));
        Ok(())
    }

    pub(super) fn set_mode(&self, mode: AgentMode) -> Result<(), AppError> {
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
        self.update_selection(next, |_| false);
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
    fn a_later_request_resolves_the_one_it_replaces() {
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

        assert_eq!(resolved_ids(&mut events), vec![first_id]);
        assert_ne!(first_id, second_id);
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
