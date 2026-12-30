//! Lifecycle owns the live handles. Phase and pending request are published together.
use oven_agent::{CancellationToken, PendingRequest, UserRequest};
use oven_proto::{
    AgentEvent, AppEventKind, AppPhase, ToolEvent, TurnEvent, TurnId, UserRequestId, UserResponse,
};

use super::control::Control;
use oven_proto::{ApprovalDecision, ApprovalScope};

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

    pub(super) async fn wait_closed(&mut self) -> UserRequestId {
        if let Self::Running {
            awaiting: Some(request),
            ..
        } = self
        {
            request.wait_closed().await;
            return request.request_id;
        }
        std::future::pending().await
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
    pub(super) fn publish_lifecycle(&self) {
        self.shared.state.send_modify(|state| {
            state.levels.phase = self.lifecycle.phase();
            state.pending_request = self.lifecycle.pending();
            let p = &mut state.levels.permissions;
            super::permissions::sync_sandbox(p);
            let policy = self.config.permissions.unwrap_or_default();
            p.native_allowed = policy.permits_native();
            p.approval_locked = policy.approval == Some(oven_proto::ApprovalMode::Never);
            p.limited_review_allowed = policy.permits_limited_review();
            let limited = p.settings.limited();
            p.host_exception_allowed = !limited && policy.allow_host_exception == Some(true);
            p.full_access_allowed = !limited && self.approvals.full_root.is_some();
            p.full_access_challenge = self
                .approvals
                .challenge
                .as_ref()
                .filter(|(_, at)| at.elapsed().as_secs() < 60)
                .map(|(token, _)| token.clone());
            p.controller_epoch = self.approvals.controller_epoch;
            p.pending = usize::from(state.pending_request.is_some()) + self.approvals.queue.len();
            p.web_origins = self.approvals.origins.iter().cloned().collect();
        });
    }

    fn transition(&mut self, next: Lifecycle) {
        let old = std::mem::replace(&mut self.lifecycle, next);
        self.approvals.finish();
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
        let epoch = self.selection().epoch();
        let Lifecycle::Running {
            awaiting, cancel, ..
        } = &mut self.lifecycle
        else {
            return false;
        };
        if cancel.is_cancelled() {
            return false;
        }
        let Some(mut request) = awaiting.take_if(|r| r.request_id == request_id) else {
            return false;
        };
        if request.closed() {
            self.advance(Some(request_id));
            return false;
        }
        if let UserRequest::ApproveTool { spec, .. } = &mut request.request {
            if spec.controller_epoch != self.approvals.controller_epoch
                || spec.policy_epoch != epoch
            {
                self.advance(Some(request_id));
                return false;
            }
            if !matches!(&response, UserResponse::Approval(choice) if spec.scope.choices().contains(choice))
            {
                *awaiting = Some(request);
                return false;
            }
            if response == UserResponse::Approval(ApprovalDecision::ReviewHost) {
                spec.scope = ApprovalScope::HostOnce;
                request.request_id = UserRequestId::next();
                self.approvals.queue.push_front(request);
                self.advance(Some(request_id));
                return true;
            }
        }
        match self.approvals.deliver(request, response) {
            Err(request) => {
                *awaiting = Some(request);
                false
            }
            Ok(delivered) => {
                self.advance(Some(request_id));
                delivered
            }
        }
    }

    fn emit_resolved(&self, request_id: UserRequestId) {
        self.shared
            .events
            .emit(AppEventKind::RequestResolved { request_id });
    }

    pub(super) fn submit(&mut self, id: TurnId, mut request: PendingRequest) -> bool {
        let Lifecycle::Running {
            turn_id,
            awaiting,
            cancel,
        } = &self.lifecycle
        else {
            return false;
        };
        if *turn_id != id || cancel.is_cancelled() || request.closed() {
            return false;
        }
        // Limited was explicitly chosen to review each command. Show the
        // complete HostOnce card immediately. Workspace exceptions retain
        // their separate, two-stage opt-in.
        if self.selection().permissions().profile != oven_proto::PermissionProfile::Limited {
            require_host_review(&mut request);
        }
        if let Some(answer) = self.approvals.automatic(&request, &self.selection()) {
            return self.approvals.deliver(request, answer).unwrap_or(false);
        }
        if awaiting.is_some() && self.approvals.queue.len() >= 16 {
            let decline = match &request.request {
                UserRequest::ApproveTool { .. } => {
                    UserResponse::Approval(oven_proto::ApprovalDecision::Rejected)
                }
                UserRequest::Question { .. } => {
                    UserResponse::Answer(oven_proto::AnswerResponse::Declined)
                }
                UserRequest::LoopLimit { .. } => {
                    UserResponse::LoopLimit(oven_proto::LoopLimitDecision::Exit)
                }
            };
            let _ = request.respond(decline);
            self.shared
                .notify("Approval queue full. Request declined.".into());
            return false;
        }
        self.approvals.queue.push_back(request);
        if awaiting.is_none() {
            self.advance(None);
        } else {
            self.publish_lifecycle();
        }
        true
    }

    // Publish the replacement and phase atomically, then resolve the old card
    // before emitting the new one. Invisible items never emit resolved events.
    pub(super) fn advance(&mut self, resolved: Option<UserRequestId>) {
        let selection = self.selection();
        let Lifecycle::Running { awaiting, .. } = &mut self.lifecycle else {
            return;
        };
        *awaiting = None;
        while let Some(mut request) = self.approvals.queue.pop_front() {
            if request.closed() {
                continue;
            }
            if let Some(answer) = self.approvals.automatic(&request, &selection) {
                let _ = self.approvals.deliver(request, answer);
                continue;
            }
            if let UserRequest::ApproveTool { spec, .. } = &mut request.request {
                spec.controller_epoch = self.approvals.controller_epoch;
            }
            *awaiting = Some(request);
            break;
        }
        self.publish_lifecycle();
        if let Some(id) = resolved {
            self.emit_resolved(id);
        }
        if let Some((id, event)) = self.lifecycle.pending() {
            let agent_id = self.shared.state.borrow().levels.agent_id;
            self.shared.events.emit_agent(agent_id, id, event);
        }
    }

    pub(super) fn controller_changed(&mut self, connected: bool) {
        self.shared.watches().clear(&self.shared);
        self.revoke_host();
        self.approvals.controller_epoch += 1;
        self.approvals.disconnected = !connected;
        let native = self.native();
        if native && self.shared.inbox().pause() {
            self.shared.notify("Queued Native inputs paused after control changed. Withdraw and resend any you still want to run.".into());
        }
        let restricted = self.selection().permissions().guard_context();
        if restricted && !self.approvals.unattended {
            self.shared.subagents.cancel_all();
        }
        self.approvals.origins.clear();
        if let Lifecycle::Running {
            turn_id, awaiting, ..
        } = &mut self.lifecycle
        {
            if native
                || self.approvals.issued
                || restricted && awaiting.is_none() && !self.approvals.unattended
            {
                let id = *turn_id;
                self.cancel(id);
            } else if let Some(mut old) = awaiting.take() {
                let previous = old.request_id;
                old.request_id = UserRequestId::next();
                require_host_review(&mut old);
                self.approvals.queue.push_front(old);
                self.advance(Some(previous));
                return;
            }
        }
        self.publish_lifecycle();
    }
}

fn require_host_review(request: &mut PendingRequest) {
    if let UserRequest::ApproveTool { spec, .. } = &mut request.request
        && spec.scope == ApprovalScope::HostOnce
    {
        spec.scope = ApprovalScope::HostReview;
    }
}

fn requested_event(request: &PendingRequest) -> AgentEvent {
    let request_id = request.request_id;
    match &request.request {
        UserRequest::ApproveTool {
            spec,
            call_id,
            name,
            view,
            ..
        } => AgentEvent::Tool(ToolEvent::ApprovalRequested {
            spec: Some(spec.as_ref().clone()),
            request_id,
            call_id: *call_id,
            name: name.clone(),
            view: if spec.scope == ApprovalScope::HostReview {
                oven_proto::ToolView::named("Command hidden until review")
            } else {
                view.clone()
            },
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
