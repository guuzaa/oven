//! Owned by one driver, never shared via the workspace or persisted in history.
use super::{control::Control, lifecycle::Lifecycle};
use crate::core::error::AppError;
use oven_agent::{PendingRequest, Selection, UserRequest};
use oven_proto::{
    ApprovalDecision, ApprovalMode, ApprovalScope, PermissionProfile, Principal, UserResponse,
};
use std::collections::{BTreeSet, VecDeque};

#[derive(Default)]
pub(super) struct Approvals {
    pub queue: VecDeque<PendingRequest>,
    pub origins: BTreeSet<String>,
    denied: Vec<(String, ApprovalScope, String)>,
    pub controller_epoch: u64,
    pub disconnected: bool,
    pub unattended: bool,
    pub issued: bool,
}

impl Approvals {
    pub fn finish(&mut self) {
        self.queue.clear();
        self.denied.clear();
        self.issued = false;
    }

    pub fn automatic(
        &self,
        pending: &PendingRequest,
        selection: &Selection,
    ) -> Option<UserResponse> {
        use ApprovalDecision::*;
        use UserResponse::*;
        let absent = self.disconnected || self.unattended;
        match &pending.request {
            UserRequest::Question { .. } if absent => {
                Some(Answer(oven_proto::AnswerResponse::Declined))
            }
            UserRequest::LoopLimit { .. } if absent => {
                Some(LoopLimit(oven_proto::LoopLimitDecision::Exit))
            }
            UserRequest::ApproveTool {
                name, spec, view, ..
            } => {
                if absent
                    || selection.permissions().approval == ApprovalMode::Never
                    || spec.policy_epoch != selection.epoch()
                    || self.denied.iter().any(|(n, s, v)| {
                        n == name
                            && (s == &spec.scope
                                || matches!(
                                    (s, &spec.scope),
                                    (ApprovalScope::HostOnce, ApprovalScope::HostReview)
                                        | (ApprovalScope::HostReview, ApprovalScope::HostOnce)
                                ))
                            && v == &view.summary
                    })
                {
                    return Some(Approval(Rejected));
                }
                if let ApprovalScope::WebGet { origin } = &spec.scope {
                    if name != "web_fetch"
                        || spec.principal != Principal::Agent
                        || selection.permissions().profile != PermissionProfile::Workspace
                    {
                        return Some(Approval(Rejected));
                    }
                    if self.origins.contains(origin) {
                        return Some(Approval(Approved));
                    }
                }
                None
            }
            _ => None,
        }
    }

    // Only a successful send can create a grant. Both send and registration
    // happen in one driver mailbox turn, before the next request is checked.
    pub fn deliver(
        &mut self,
        pending: PendingRequest,
        response: UserResponse,
    ) -> Result<bool, PendingRequest> {
        if let (UserRequest::ApproveTool { spec, .. }, UserResponse::Approval(choice)) =
            (&pending.request, &response)
        {
            if !spec.scope.choices().contains(choice) || *choice == ApprovalDecision::ReviewHost {
                return Err(pending);
            }
            let UserRequest::ApproveTool {
                responder,
                name,
                spec,
                view,
                ..
            } = pending.request
            else {
                unreachable!()
            };
            if responder.send(*choice).is_err() {
                return Ok(false);
            }
            if *choice == ApprovalDecision::Rejected {
                self.denied.push((name, spec.scope, view.summary));
            } else {
                self.issued = true;
                if *choice == ApprovalDecision::AllowSessionOrigin
                    && let ApprovalScope::WebGet { origin } = spec.scope
                {
                    self.origins.insert(origin);
                }
            }
            return Ok(true);
        }
        pending.respond(response).map(|_| true)
    }
}

impl Control {
    pub(super) fn change_policy(&mut self, next: Selection) {
        if next.epoch() != self.selection().epoch() {
            self.shared.subagents.set_parent(&next);
            self.approvals.origins.clear();
            if let Lifecycle::Running {
                turn_id, awaiting, ..
            } = &self.lifecycle
                && (next.permissions().restricted()
                    || awaiting.is_some()
                    || self.approvals.issued
                    || next.permissions() != self.selection().permissions())
            {
                self.cancel(*turn_id);
            }
            self.publish_lifecycle();
        }
        self.update_selection(next, |_| false);
    }

    pub(super) fn reset_grants(&mut self) {
        self.approvals.origins.clear();
        self.publish_lifecycle();
    }

    pub(super) fn permissions_command(&mut self, args: &str) -> Result<(), AppError> {
        let mut next = self.selection();
        let mut settings = next.permissions();
        let previous = settings;
        match args.trim() {
            "" => {}
            "read-only" => {
                settings.profile = PermissionProfile::ReadOnly;
                settings.allow_host_exception = false;
            }
            "workspace" if settings.profile != PermissionProfile::ReadOnly => {
                settings.profile = PermissionProfile::Workspace;
                settings.allow_host_exception = false;
            }
            "host-once" if settings.profile == PermissionProfile::Workspace => {
                settings.allow_host_exception = true;
            }
            "never" => settings.approval = ApprovalMode::Never,
            "on-request" => settings.approval = ApprovalMode::OnRequest,
            "retry" => self.approvals.denied.clear(),
            "revoke" => self.approvals.origins.clear(),
            arg if arg.starts_with("revoke ") => {
                if !self.approvals.origins.remove(arg[7..].trim()) {
                    return Err(AppError::Runtime("Unknown web_fetch origin".into()));
                }
            }
            _ => return Err(AppError::Runtime("Use /permissions [read-only | workspace | host-once (Workspace only) | never | on-request | revoke [origin] | retry]. Read Only lasts until this session ends.".into())),
        }
        if previous != settings {
            next.set_permissions(settings);
            self.change_policy(next);
        } else if args.trim().starts_with("revoke") {
            // Conservative until operation-specific cancellation lands with the runner.
            if let Lifecycle::Running { turn_id, .. } = &self.lifecycle
                && self.approvals.issued
            {
                self.cancel(*turn_id);
            }
            self.publish_lifecycle();
        }
        let backend = match oven_host::mxc_status() {
            Some(Ok(())) => "ready (offline staging)".to_owned(),
            Some(Err(reason)) => format!("unavailable ({reason})"),
            None => "not yet probed".into(),
        };
        #[cfg(windows)]
        let backend = if oven_host::container_ui_enabled() {
            format!("{backend} (container UI enabled, clipboard and input injection disabled)")
        } else {
            format!("{backend} (UI disabled)")
        };
        self.shared.notify(format!("Permissions {:?} · {:?} · Ask {} · MXC {backend} · host exception {} · web_fetch grants {:?}",
            settings.profile,settings.approval,self.selection().ask(),settings.allow_host_exception,self.approvals.origins));
        Ok(())
    }
}
