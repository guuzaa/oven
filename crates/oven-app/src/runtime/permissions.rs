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
    pub legacy_context: bool,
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
            tracing::debug!(
                request_id=?pending.request_id,operation_id=?spec.operation_id,
                principal=?spec.principal,controller_epoch=self.controller_epoch,
                policy_epoch=spec.policy_epoch,decision=?choice,"approval delivered"
            );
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
        if settings.restricted()
            && !previous.restricted()
            && (self.approvals.legacy_context
                || !self.shared.state.borrow().plugins.is_empty()
                || !matches!(self.lifecycle, Lifecycle::Idle))
        {
            return Err(AppError::Runtime("Legacy context or extensions already loaded, or session busy. Start a new session with [permissions] in ~/.oven/config.toml before opening the workspace.".into()));
        }
        if let Some(policy) = self.config.permissions
            && ((settings.allow_host_exception && policy.allow_host_exception != Some(true))
                || (policy.approval == Some(ApprovalMode::Never)
                    && settings.approval != ApprovalMode::Never))
        {
            return Err(AppError::Runtime(
                "Blocked by startup permission policy".into(),
            ));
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
        let boundary = match settings.profile {
            PermissionProfile::Workspace => {
                "Ordinary workspace files can be overwritten. Commands run in an offline copy. Public HTTPS GET needs approval."
            }
            PermissionProfile::ReadOnly => {
                "Ordinary workspace reads only. No model commands, writes or web requests."
            }
            _ => {
                "Host access. Project configuration, extensions and tools may use local credentials and network."
            }
        };
        let startup = if self.config.permissions.is_some() {
            "restricted startup"
        } else {
            "Legacy startup"
        };
        let disabled = if settings.restricted() {
            "Protected paths omitted. MCP, plugins, browser tools, skills, memory, automatic Git and project provider overrides disabled. "
        } else {
            ""
        };
        let host = if settings.allow_host_exception {
            "armed, separate approval for each command"
        } else if self
            .config
            .permissions
            .is_some_and(|p| p.allow_host_exception != Some(true))
        {
            "disabled by configuration"
        } else {
            "off"
        };
        self.shared.notify(format!(
            "Permissions {:?} · {:?} · Ask {} · {startup}\n{boundary}\n{disabled}Model requests may include file and tool output. Manual shell commands use the host.\nMXC {backend} · host exception {host} · pending {} · web_fetch grants {:?}",
            settings.profile,settings.approval,self.selection().ask(),self.shared.state.borrow().levels.permissions.pending,self.approvals.origins));
        Ok(())
    }
}
