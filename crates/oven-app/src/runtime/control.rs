//! Runtime-owned state. Frontends send commands and observe snapshots.
//! Only the driver holds the response senders and cancellation tokens.
use super::model::OverlayWriter;
use oven_agent::{CancellationToken, PendingRequest, Selection, UserRequest};
use oven_proto::{
    AgentEvent, AgentId, AgentMode, AppEventKind, AppPhase, ToolEvent, TurnEvent, TurnId,
    UserRequestId, UserResponse,
};
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot, watch};

use super::shared::Shared;
use crate::core::config::AppConfig;

/// The turn that is running now: how to stop it, and the one request it is
/// waiting on the user for.
struct ActiveTurn {
    turn_id: TurnId,
    cancel: CancellationToken,
    awaiting: Option<PendingRequest>,
}

/// Only the runtime consumes these messages, including while a turn is suspended.
pub(crate) enum ControlCommand {
    Model {
        args: String,
        done: oneshot::Sender<()>,
    },
    Mode {
        mode: AgentMode,
        done: oneshot::Sender<()>,
    },
    Cancel(TurnId),
    CancelCompaction(TurnId),
    StopSubagent(AgentId),
    StopSubagents,
    Respond {
        id: UserRequestId,
        response: UserResponse,
        done: oneshot::Sender<bool>,
    },
}

/// Mutable state owned exclusively by the conversation driver.
pub(super) struct Control {
    pub shared: Arc<Shared>,
    pub config: AppConfig,
    pub selection: watch::Sender<Selection>,
    commands: mpsc::UnboundedReceiver<ControlCommand>,
    pub(super) writer: Option<OverlayWriter>,
    turn: Option<ActiveTurn>,
    compact_cancel: Option<CancellationToken>,
    subagent_revision: u64,
}

impl Control {
    fn stop_subagent(&mut self, id: AgentId) {
        if !self.shared.subagents.cancel(id) {
            self.shared
                .events
                .emit_error(format!("no subagent {id:?} to stop"));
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
        commands: mpsc::UnboundedReceiver<ControlCommand>,
    ) -> Self {
        Self {
            shared,
            config,
            selection: watch::channel(selection).0,
            commands,
            writer: None,
            turn: None,
            compact_cancel: None,
            subagent_revision: 0,
        }
    }

    /// Consumes exactly one command. Dropping this future in select is safe:
    /// no await separates receiving the command from acknowledging it.
    pub(super) async fn next(&mut self) {
        let Some(command) = self.commands.recv().await else {
            return std::future::pending().await;
        };
        self.handle(command);
    }

    /// Keep polling the same operation across commands, including writes
    /// that must finish even if the turn was cancelled.
    pub(super) async fn drive<F: Future>(&mut self, work: F) -> F::Output {
        tokio::pin!(work);
        loop {
            tokio::select! {
                biased;
                () = self.next() => {}
                result = &mut work => return result,
            }
        }
    }

    fn handle(&mut self, command: ControlCommand) {
        match command {
            ControlCommand::Model { args, done } => {
                self.model_command(&args);
                let _ = done.send(());
            }
            ControlCommand::Mode { mode, done } => {
                self.set_mode(mode);
                let _ = done.send(());
            }
            ControlCommand::Cancel(id) => self.cancel(id),
            ControlCommand::StopSubagent(id) => self.stop_subagent(id),
            ControlCommand::StopSubagents => self.stop_subagents(),
            ControlCommand::CancelCompaction(id) => self.cancel_compaction(id),
            ControlCommand::Respond { id, response, done } => {
                let _ = done.send(self.respond(id, response));
            }
        }
    }

    pub(crate) fn begin_turn(&mut self, turn_id: TurnId, cancel: CancellationToken) {
        self.turn = Some(ActiveTurn {
            turn_id,
            cancel,
            awaiting: None,
        });
        self.shared.set_phase(AppPhase::Running { turn_id });
    }

    pub(crate) fn end_turn(&mut self) {
        self.shared.pending.send_replace(None);
        let pending = self.turn.take().and_then(|turn| turn.awaiting);
        if let Some(request) = pending {
            self.emit_resolved(request.request_id);
        }
    }

    fn cancel(&mut self, turn_id: TurnId) {
        let turn = &self.turn;
        let Some(active) = turn
            .as_ref()
            .filter(|active| active.turn_id == turn_id && !active.cancel.is_cancelled())
        else {
            return;
        };
        self.shared.set_phase(AppPhase::Cancelling { turn_id });
        self.shared.pending.send_replace(None);
        active.cancel.cancel();
    }

    /// Marks the driver busy summarizing and returns the token cancel uses.
    pub(crate) fn begin_compaction(&mut self) -> CancellationToken {
        let cancel = CancellationToken::new();
        self.compact_cancel = Some(cancel.clone());
        self.shared.compaction.send_replace(Some(TurnId::next()));
        self.shared.set_phase(AppPhase::Compacting);
        cancel
    }

    pub(crate) fn end_compaction(&mut self) {
        self.shared.compaction.send_replace(None);
        self.compact_cancel = None;
    }

    /// Aborts the summary request when one is in flight. A second call, or a
    /// call with nothing compacting, does nothing.
    fn cancel_compaction(&mut self, id: TurnId) {
        if *self.shared.compaction.borrow() == Some(id)
            && let Some(cancel) = self.compact_cancel.as_ref()
        {
            cancel.cancel();
        }
    }

    /// Delivers the answer to the request the turn is waiting on. `false` when
    /// no such request is open, or when the answer does not fit it.
    fn respond(&mut self, request_id: UserRequestId, response: UserResponse) -> bool {
        let turn = &mut self.turn;
        let Some(active) = turn.as_mut().filter(|active| !active.cancel.is_cancelled()) else {
            return false;
        };
        let Some(request) = active
            .awaiting
            .take_if(|request| request.request_id == request_id)
        else {
            return false;
        };
        let turn_id = active.turn_id;
        match request.respond(response) {
            Ok(()) => {
                self.shared.pending.send_replace(None);
                self.shared.move_phase(
                    AppPhase::Awaiting { turn_id },
                    AppPhase::Running { turn_id },
                );
                self.emit_resolved(request_id);
                true
            }
            Err(request) => {
                active.awaiting = Some(request);
                false
            }
        }
    }

    fn emit_resolved(&self, request_id: UserRequestId) {
        self.shared
            .events
            .emit(AppEventKind::RequestResolved { request_id });
    }

    pub(crate) fn set_mode(&mut self, mode: AgentMode) {
        self.selection.send_modify(|s| s.set_mode(mode));
        self.shared
            .state
            .send_modify(|state| state.levels.mode = mode);
    }

    pub(super) fn submit(&mut self, turn_id: TurnId, request: PendingRequest) -> bool {
        let event = requested_event(&request);
        let turn = &mut self.turn;
        let Some(active) = turn
            .as_mut()
            .filter(|active| active.turn_id == turn_id && !active.cancel.is_cancelled())
        else {
            return false;
        };
        self.shared
            .pending
            .send_replace(Some((turn_id, event.clone())));
        let replaced = active
            .awaiting
            .replace(request)
            .map(|pending| pending.request_id);
        self.shared.move_phase(
            AppPhase::Running { turn_id },
            AppPhase::Awaiting { turn_id },
        );
        if let Some(request_id) = replaced {
            self.emit_resolved(request_id);
        }
        let agent_id = self.shared.state.borrow().levels.agent_id;
        self.shared.events.emit_agent(agent_id, turn_id, event);
        true
    }
}

fn requested_event(request: &PendingRequest) -> AgentEvent {
    let request_id = request.request_id;
    match &request.request {
        UserRequest::ApproveTool {
            call_id,
            name,
            view,
            ..
        } => AgentEvent::Tool(ToolEvent::ApprovalRequested {
            request_id,
            call_id: *call_id,
            name: name.clone(),
            view: view.clone(),
        }),
        UserRequest::LoopLimit { max_iters, .. } => AgentEvent::Turn(TurnEvent::LoopLimitReached {
            request_id,
            max_iters: *max_iters,
        }),
        UserRequest::Question { question, .. } => AgentEvent::Tool(ToolEvent::QuestionAsked {
            request_id,
            question: question.clone(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::subagent::Subagents;
    use crate::core::event::EventBus;
    use crate::core::state::app_state;
    use crate::runtime::pending::TurnInbox;
    use oven_agent::Agent;
    use oven_llm::Router;
    use oven_proto::{AnswerResponse, AppEvent, ApprovalDecision, LoopLimitDecision, SessionState};
    use tokio::sync::{mpsc, watch};

    fn control() -> Control {
        let agent = Agent::new(Router::new(), Vec::new());
        let state = app_state(
            &agent,
            Default::default(),
            Vec::new(),
            SessionState::default(),
        );
        let (state, _) = watch::channel(state);
        let shared = Shared::new(
            state,
            EventBus::new(),
            Subagents::bare(agent.id(), agent.router_handle()),
            &agent,
            None,
            Arc::new(TurnInbox::default()),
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
    fn cancellation_hides_the_request_before_the_turn_ends() {
        let mut control = control();
        let turn_id = TurnId::next();
        control.begin_turn(turn_id, CancellationToken::new());
        let (request, _reply) = loop_limit();
        assert!(control.submit(turn_id, request));
        assert_eq!(control.shared.pending_request().unwrap().0, turn_id);
        control.cancel(turn_id);
        assert!(control.shared.pending_request().is_none());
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
        let id = control.shared.compaction.borrow().unwrap();
        assert!(matches!(phase(&control.shared), AppPhase::Compacting));

        control.cancel_compaction(id);
        control.cancel_compaction(id);

        assert!(cancel.is_cancelled());
        control.end_compaction();
        let next = control.begin_compaction();
        control.handle(ControlCommand::CancelCompaction(id));
        assert!(!next.is_cancelled());
        assert!(cancel.is_cancelled());
    }
}
