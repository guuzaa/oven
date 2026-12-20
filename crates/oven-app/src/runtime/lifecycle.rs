//! Lifecycle owns the live handles. Phase and pending request are published together.
use oven_agent::{CancellationToken, PendingRequest, UserRequest};
use oven_proto::{
    AgentEvent, AppEventKind, AppPhase, ToolEvent, TurnEvent, TurnId, UserRequestId, UserResponse,
};

use super::control::Control;

pub(super) enum Lifecycle {
    Idle,
    Preparing,
    Running {
        turn_id: TurnId,
        cancel: CancellationToken,
        awaiting: Option<PendingRequest>,
    },
    Cancelling(TurnId),
    Finishing,
    Compacting {
        id: TurnId,
        cancel: CancellationToken,
    },
    ShuttingDown,
}

impl Lifecycle {
    pub(super) fn phase(&self) -> AppPhase {
        match self {
            Self::Idle => AppPhase::Idle,
            Self::Preparing => AppPhase::Preparing,
            Self::Running {
                turn_id,
                awaiting: Some(_),
                ..
            } => AppPhase::Awaiting { turn_id: *turn_id },
            Self::Running { turn_id, .. } => AppPhase::Running { turn_id: *turn_id },
            Self::Cancelling(turn_id) => AppPhase::Cancelling { turn_id: *turn_id },
            Self::Finishing => AppPhase::Finishing,
            Self::Compacting { id, .. } => AppPhase::Compacting { id: *id },
            Self::ShuttingDown => AppPhase::ShuttingDown,
        }
    }

    fn pending(&self) -> Option<(TurnId, AgentEvent)> {
        match self {
            Self::Running {
                turn_id,
                awaiting: Some(request),
                ..
            } => Some((*turn_id, requested_event(request))),
            _ => None,
        }
    }
}

impl Control {
    fn publish_lifecycle(&self) {
        self.shared.state.send_modify(|state| {
            state.levels.phase = self.lifecycle.phase();
            state.pending_request = self.lifecycle.pending();
        });
    }

    fn transition(&mut self, next: Lifecycle) {
        let old = std::mem::replace(&mut self.lifecycle, next);
        self.publish_lifecycle();
        if let Lifecycle::Running {
            awaiting: Some(request),
            ..
        } = old
        {
            self.emit_resolved(request.request_id);
        }
    }

    pub(super) fn prepare_input(&mut self) {
        self.transition(Lifecycle::Preparing);
    }

    pub(super) fn finish_input(&mut self) {
        // A rejected input or a local command never entered a turn.
        if matches!(self.lifecycle, Lifecycle::Preparing) {
            self.settle();
        }
    }

    pub(super) fn begin_turn(&mut self, turn_id: TurnId, cancel: CancellationToken) {
        self.transition(Lifecycle::Running {
            turn_id,
            cancel,
            awaiting: None,
        });
    }

    pub(super) fn end_turn(&mut self) {
        if !matches!(self.lifecycle, Lifecycle::ShuttingDown) {
            self.transition(Lifecycle::Finishing);
        }
    }

    pub(super) fn settle(&mut self) {
        if self.shared.shutdown.is_cancelled() {
            self.shutting_down();
        } else {
            self.transition(Lifecycle::Idle);
        }
    }

    pub(super) fn shutting_down(&mut self) {
        self.transition(Lifecycle::ShuttingDown);
    }

    pub(super) fn cancel(&mut self, id: TurnId) {
        if let Lifecycle::Running {
            turn_id, cancel, ..
        } = &self.lifecycle
            && *turn_id == id
        {
            cancel.cancel();
            self.transition(Lifecycle::Cancelling(id));
        }
    }

    pub(super) fn begin_compaction(&mut self) -> CancellationToken {
        let cancel = CancellationToken::new();
        self.transition(Lifecycle::Compacting {
            id: TurnId::next(),
            cancel: cancel.clone(),
        });
        cancel
    }

    pub(super) fn end_compaction(&mut self) {
        self.settle();
    }

    pub(super) fn cancel_compaction(&self, target: TurnId) {
        if let Lifecycle::Compacting { id, cancel } = &self.lifecycle
            && *id == target
        {
            cancel.cancel();
        }
    }

    pub(super) fn respond(&mut self, request_id: UserRequestId, response: UserResponse) -> bool {
        let Lifecycle::Running { awaiting, .. } = &mut self.lifecycle else {
            return false;
        };
        let Some(request) = awaiting.take_if(|r| r.request_id == request_id) else {
            return false;
        };
        if let Err(request) = request.respond(response) {
            *awaiting = Some(request);
            return false;
        }
        self.publish_lifecycle();
        self.emit_resolved(request_id);
        true
    }

    fn emit_resolved(&self, request_id: UserRequestId) {
        self.shared
            .events
            .emit(AppEventKind::RequestResolved { request_id });
    }

    pub(super) fn submit(&mut self, id: TurnId, request: PendingRequest) -> bool {
        let Lifecycle::Running {
            turn_id, awaiting, ..
        } = &mut self.lifecycle
        else {
            return false;
        };
        if *turn_id != id {
            return false;
        }
        let event = requested_event(&request);
        let replaced = awaiting.replace(request);
        self.publish_lifecycle();
        if let Some(old) = replaced {
            self.emit_resolved(old.request_id);
        }
        let agent_id = self.shared.state.borrow().levels.agent_id;
        self.shared.events.emit_agent(agent_id, id, event);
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
