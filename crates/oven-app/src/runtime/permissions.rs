//! Owned by one driver, never shared via the workspace or persisted in history.
use super::{control::Control, lifecycle::Lifecycle};
use crate::core::error::AppError;
use oven_agent::{PendingRequest, Selection, UserRequest};
use oven_proto::{
    ApprovalDecision, ApprovalMode, ApprovalScope, PermissionProfile, PermissionReceipt,
    PermissionState, Principal, SandboxIssue, SandboxStatus, UserResponse,
};
use std::collections::{BTreeSet, VecDeque};

fn sandbox_issue(reason: &str) -> Option<SandboxIssue> {
    if reason.contains("Windows ProcessContainer is unavailable: PSEC is not enabled")
        || reason.contains("Windows ProcessContainer requires native PSEC denied-path support")
    {
        Some(SandboxIssue::WindowsPsec)
    } else if reason.contains("PowerShell initialization failed (0xC0000142) with UI disabled") {
        Some(SandboxIssue::PowerShellUi)
    } else if reason.contains("bwrap: loopback: Failed RTM_NEWADDR: Operation not permitted") {
        Some(SandboxIssue::LinuxLoopback)
    } else if reason.starts_with("MXC: cannot bind isolation probe loopback listener:") {
        Some(SandboxIssue::LoopbackListener)
    } else if reason.contains("Operation not permitted") || reason.contains("Permission denied") {
        Some(SandboxIssue::PermissionDenied)
    } else {
        None
    }
}

pub(super) fn sync_sandbox(p: &mut PermissionState) -> bool {
    let previous = (p.sandbox_status(), p.sandbox_issue);
    let status = crate::sandbox_status();
    p.set_sandbox_status(status);
    if status == SandboxStatus::Failed
        && let Some(Err(reason)) = oven_host::mxc_status()
    {
        p.sandbox_issue = sandbox_issue(&reason);
    }
    previous != (status, p.sandbox_issue)
}

fn diagnostics(p: &PermissionState) -> String {
    let mut text = match p.sandbox_issue {
        Some(SandboxIssue::PowerShellUi) => "PowerShell failed to initialize (0xC0000142) with container UI disabled. To opt in, set OVEN_MXC_WINDOWS_CONTAINER_UI=1 before restarting the Oven server.\n",
        Some(SandboxIssue::WindowsPsec) => "Windows ProcessContainer lacks the required PSEC isolation features on this system.\n",
        Some(SandboxIssue::LinuxLoopback) => "The host denied Bubblewrap loopback setup.\n",
        Some(SandboxIssue::LoopbackListener) => "Oven could not open a local loopback listener to verify network isolation. Check the server's local socket permissions.\n",
        Some(SandboxIssue::PermissionDenied) => "The host denied the isolation check. Verify system permissions for the Oven server.\n",
        None => "",
    }.to_owned();
    if p.sandbox_status() == SandboxStatus::Unsupported {
        text.push_str("This system or build does not support MXC isolation.\n");
    }
    #[cfg(windows)]
    text.push_str(if oven_host::container_ui_enabled() {
        "Windows container UI enabled by the server owner.\n"
    } else {
        "Windows container UI disabled.\n"
    });
    text
}

#[derive(Default)]
pub(super) struct Approvals {
    pub permission_source: String,
    pub legacy_context: bool,
    pub full_root: Option<(std::path::PathBuf, oven_host::GuardedRoot)>,
    pub challenge: Option<(String, std::time::Instant)>,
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
    pub(super) fn revoke_host(&mut self) {
        self.approvals.challenge = None;
        let mut next = self.selection();
        let mut settings = next.permissions();
        if settings.profile == PermissionProfile::FullAccess || settings.allow_host_exception {
            settings.profile = PermissionProfile::Workspace;
            settings.allow_host_exception = false;
            next.set_permissions(settings);
            self.change_policy(next);
        }
    }

    pub(super) fn change_policy(&mut self, mut next: Selection) {
        self.approvals.challenge = None;
        let mut settings = next.permissions();
        let full = settings.profile == PermissionProfile::FullAccess;
        if (full || settings.allow_host_exception) && (next.ask() || next.planning())
            || full && next.mode() != oven_proto::AgentMode::Agent
        {
            settings.profile = PermissionProfile::Workspace;
            settings.allow_host_exception = false;
            next.set_permissions(settings);
        }
        if next.epoch() != self.selection().epoch() {
            if next.permissions() != self.selection().permissions() {
                self.shared.watches().cancel_active(&self.shared);
            }
            self.shared.subagents.set_parent(&next);
            self.approvals.origins.clear();
            if let Lifecycle::Running {
                turn_id, awaiting, ..
            } = &self.lifecycle
                && (next.permissions().restricted()
                    || self.native()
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
        self.shared.watches().clear(&self.shared);
        self.revoke_host();
        self.approvals.origins.clear();
        self.publish_lifecycle();
    }

    pub(super) fn permissions_command(&mut self, args: &str) -> Result<(), AppError> {
        let mut next = self.selection();
        let mut settings = next.permissions();
        let previous = settings;
        let args = args.trim();
        let challenge = self.approvals.challenge.take();
        if challenge.is_some() {
            self.publish_lifecycle();
        }
        if args == "cancel-full" {
            return Ok(());
        }
        let idle_controller = matches!(self.lifecycle, Lifecycle::Idle)
            && !self.approvals.disconnected
            && !self.shared.inbox().has_input()
            && self.shared.subagents.active() == 0;
        if args == "host-once" && (!idle_controller || next.ask() || next.planning()) {
            return Err(AppError::Runtime(
                "Finish active tasks and leave Ask and Plan before enabling host command review."
                    .into(),
            ));
        }
        let request_full = matches!(args, "full-access" | "full-access-ui");
        if settings.limited()
            && (request_full
                || args.starts_with("confirm-full ")
                || matches!(args, "workspace" | "host-once"))
        {
            return Err(AppError::Runtime(
                "The project limits command access. Change the project environment to use another policy.".into(),
            ));
        }
        if request_full || args.starts_with("confirm-full ") {
            let Some((path, guard)) = self.approvals.full_root.as_ref() else {
                return Err(AppError::Runtime("Full Access disabled. Requires allow_full_access=true in user configuration and a valid workspace.".into()));
            };
            if settings.profile != PermissionProfile::Workspace
                || settings.approval == ApprovalMode::Never
                || self.config.permissions.and_then(|p| p.allow_full_access) != Some(true)
                || next.ask()
                || next.planning()
                || next.mode() != oven_proto::AgentMode::Agent
                || !idle_controller
                || !guard.still_at(path)
            {
                return Err(AppError::Runtime("Full Access requires user allow_full_access=true, an idle controller in Workspace Agent mode, On Request and the original workspace.".into()));
            }
            if request_full {
                let token = uuid::Uuid::new_v4().simple().to_string()[..12].to_owned();
                if args == "full-access" {
                    self.shared.notify(format!(
                    "Full Access for {:?}. The primary agent can run unsandboxed commands, access any file, credentials and network as you. Effects cannot be undone. To enable until revocation or controller change, type /permissions confirm-full {token} within 60 seconds. Cancel with /permissions revoke.",
                    guard.path()));
                }
                self.approvals.challenge = Some((token, std::time::Instant::now()));
                self.publish_lifecycle();
                return Ok(());
            }
            if !challenge.is_some_and(|(token, at)| {
                at.elapsed().as_secs() < 60
                    && args.strip_prefix("confirm-full ") == Some(token.as_str())
            }) {
                return Err(AppError::Runtime(
                    "Full Access confirmation missing or expired".into(),
                ));
            }
        }
        let receipt = match args {
            "" => {
                self.report_permissions();
                return Ok(());
            }
            "read-only" => {
                settings.profile = PermissionProfile::ReadOnly;
                settings.allow_host_exception = false;
                PermissionReceipt::ReadOnly
            }
            "workspace" if settings.profile != PermissionProfile::ReadOnly => {
                settings.profile = PermissionProfile::Workspace;
                settings.allow_host_exception = false;
                PermissionReceipt::Workspace
            }
            "host-once" if settings.profile == PermissionProfile::Workspace && settings.approval != ApprovalMode::Never => {
                settings.allow_host_exception = true;
                PermissionReceipt::HostReview
            }
            arg if arg.starts_with("confirm-full ") => {
                settings.profile = PermissionProfile::FullAccess;
                settings.allow_host_exception = false;
                PermissionReceipt::FullAccess
            }
            "never" => {
                settings.approval = ApprovalMode::Never;
                PermissionReceipt::Never
            }
            "on-request" => {
                settings.approval = ApprovalMode::OnRequest;
                PermissionReceipt::OnRequest
            }
            "retry" => {
                self.approvals.denied.clear();
                PermissionReceipt::Retry
            }
            "revoke" => {
                self.approvals.origins.clear();
                PermissionReceipt::Revoke
            }
            arg if arg.starts_with("revoke ") => {
                if !self.approvals.origins.remove(arg[7..].trim()) {
                    return Err(AppError::Runtime("Unknown web_fetch origin".into()));
                }
                PermissionReceipt::RevokeOrigin
            }
            _ => return Err(AppError::Runtime("Use /permissions [read-only | workspace | host-once | full-access | never | on-request | revoke [origin] | retry]. Read Only lasts until this session ends.".into())),
        };
        if matches!(args, "never" | "revoke") {
            settings.allow_host_exception = false;
            if settings.profile == PermissionProfile::FullAccess {
                settings.profile = PermissionProfile::Workspace;
            }
        }
        if settings.restricted()
            && previous.profile == PermissionProfile::Legacy
            && (self.approvals.legacy_context
                || !self.shared.state.borrow().plugins.is_empty()
                || !matches!(self.lifecycle, Lifecycle::Idle))
        {
            return Err(AppError::Runtime("Legacy context or extensions already loaded, or session busy. Start a new session with [permissions] in ~/.oven/config.toml before opening the workspace.".into()));
        }
        let policy = self.config.permissions.unwrap_or_default();
        if (settings.allow_host_exception && policy.allow_host_exception != Some(true))
            || (policy.approval == Some(ApprovalMode::Never)
                && settings.approval != ApprovalMode::Never)
        {
            return Err(AppError::Runtime(
                "Blocked by startup permission policy".into(),
            ));
        }
        if previous != settings {
            next.set_permissions(settings);
            self.change_policy(next);
        } else if args.starts_with("revoke") {
            // Conservative until operation-specific cancellation lands with the runner.
            if let Lifecycle::Running { turn_id, .. } = &self.lifecycle
                && self.approvals.issued
            {
                self.cancel(*turn_id);
            }
            self.publish_lifecycle();
        }
        self.shared.notify(receipt.text().into());
        Ok(())
    }

    fn report_permissions(&self) {
        let policy = self.config.permissions.unwrap_or_default();
        let selection = self.selection();
        let settings = selection.permissions();
        let sandbox = crate::sandbox_status();
        let boundary = match settings.profile {
            PermissionProfile::Limited | PermissionProfile::FilesOnly if selection.ask() => {
                "Files Only. Ask disables file writes. No agent commands or web requests."
            }
            PermissionProfile::Limited
                if !selection.planning() && settings.approval == ApprovalMode::OnRequest =>
            {
                "Limited. Edit ordinary workspace files. Each command requires separate approval to run on your host with access to files, credentials and network. Network tools are disabled."
            }
            PermissionProfile::FilesOnly if !policy.permits_limited_review() => {
                "Files Only. Command review disabled by startup policy. Check sandbox, approval and allow_host_exception above. No web requests."
            }
            PermissionProfile::FilesOnly | PermissionProfile::Limited => {
                "Files Only. Ordinary workspace files can be edited. No agent commands or web requests."
            }
            PermissionProfile::Workspace
                if sandbox == crate::SandboxStatus::Unsupported && selection.ask() =>
            {
                "This system does not support the command sandbox. Ask allows file reads only."
            }
            PermissionProfile::Workspace if selection.ask() => {
                "Ask is active. Each command needs approval and a working offline sandbox. Host fallback and file writes are disabled."
            }
            PermissionProfile::Native if selection.ask() => {
                "Native Ask requires approval for each command. Approved commands run as you with access to files, credentials and network. File tools cannot write."
            }
            PermissionProfile::Native => {
                "Native commands run as you. Project integrations can access files, credentials and network. Change the project environment and reopen to restrict access."
            }
            PermissionProfile::Workspace => match sandbox {
                crate::SandboxStatus::Unchecked => {
                    "Ordinary workspace files can be overwritten. Command sandbox not checked yet. Public web requests need approval."
                }
                crate::SandboxStatus::Failed => {
                    "MXC isolation check failed. File tools can still edit ordinary workspace files. Repair MXC and restart the Oven server to check again. Public web requests need approval."
                }
                crate::SandboxStatus::Ready => {
                    "Ordinary workspace files can be overwritten. Commands have no network access. Public web requests need approval."
                }
                crate::SandboxStatus::Unsupported => {
                    "This system does not support the command sandbox. File tools can still edit workspace files. Use oven environment set to change the project environment."
                }
            },
            PermissionProfile::ReadOnly => {
                "Ordinary workspace reads only. No model commands, writes or web requests."
            }
            PermissionProfile::FullAccess => {
                "Full Access: primary agent commands run directly on the host with your files, credentials and network. Revoke with /permissions workspace."
            }
            _ => {
                "Host access. Project configuration, extensions and tools may use local credentials and network."
            }
        };
        let effective = match settings.profile {
            PermissionProfile::Native => "Native",
            PermissionProfile::ReadOnly => "Read Only",
            PermissionProfile::Limited
                if settings.approval == ApprovalMode::Never
                    || selection.planning()
                    || selection.ask() =>
            {
                "Files Only"
            }
            PermissionProfile::Limited => "Limited",
            PermissionProfile::FilesOnly => "Files Only",
            PermissionProfile::Workspace
                if sandbox.unavailable() && !settings.allow_host_exception =>
            {
                "Workspace (no commands)"
            }
            PermissionProfile::Workspace => "Sandbox",
            PermissionProfile::FullAccess => "Full Access",
            PermissionProfile::Legacy => "Legacy",
        };
        let startup = &self.approvals.permission_source;
        let disabled = if !settings.integrations() {
            "MCP, plugins, browser tools, skills, memory, automatic Git and project provider overrides disabled. "
        } else {
            ""
        };
        let host = if settings.profile == PermissionProfile::FullAccess {
            "not applicable (Full Access)"
        } else if settings.profile == PermissionProfile::Limited
            && settings.approval == ApprovalMode::OnRequest
            && !selection.planning()
            && !selection.ask()
        {
            "review each command in the current interactive turn"
        } else if settings.limited() {
            "disabled by policy or mode"
        } else if settings.allow_host_exception {
            "armed, separate approval for each command"
        } else if policy.allow_host_exception != Some(true) {
            "disabled by configuration"
        } else if settings.profile == PermissionProfile::Workspace
            && settings.approval == ApprovalMode::OnRequest
            && !selection.ask()
            && !selection.planning()
        {
            "off, use /permissions host-once when idle, then request the command again for review"
        } else {
            "disabled by policy or mode"
        };
        let access = if settings.profile == PermissionProfile::FullAccess {
            "active, /permissions revoke to return to Workspace"
        } else if policy.allow_full_access == Some(true)
            && settings.profile == PermissionProfile::Workspace
            && settings.approval != ApprovalMode::Never
            && !selection.ask()
            && !selection.planning()
            && selection.mode() == oven_proto::AgentMode::Agent
        {
            "off, /permissions full-access requires interactive confirmation"
        } else {
            "disabled by policy or mode"
        };
        let diagnostic = diagnostics(&self.shared.state.borrow().levels.permissions);
        self.shared.notify(format!(
            "Permissions {:?} · {:?} · Ask {} · Effective environment {effective}\n{startup}\n{boundary}\n{diagnostic}{disabled}Model requests may include file and tool output. Manual shell commands use the host.\nOne-time host commands {host} · Full Access {access} · pending {} · web_fetch grants {:?}",
            settings.profile,settings.approval,selection.ask(),self.shared.state.borrow().levels.permissions.pending,self.approvals.origins));
    }
}

#[cfg(test)]
mod tests {
    use super::{SandboxIssue, diagnostics, sandbox_issue};
    use oven_proto::PermissionState;

    #[test]
    fn only_known_mxc_causes_reach_user_diagnostics() {
        for (reason, expected) in [
            (
                "PowerShell initialization failed (0xC0000142) with UI disabled",
                Some(SandboxIssue::PowerShellUi),
            ),
            (
                "Windows ProcessContainer is unavailable: PSEC is not enabled",
                Some(SandboxIssue::WindowsPsec),
            ),
            (
                "Windows ProcessContainer requires native PSEC denied-path support for this request",
                Some(SandboxIssue::WindowsPsec),
            ),
            (
                "bwrap: loopback: Failed RTM_NEWADDR: Operation not permitted",
                Some(SandboxIssue::LinuxLoopback),
            ),
            (
                "Operation not permitted",
                Some(SandboxIssue::PermissionDenied),
            ),
            (
                "cannot bind isolation probe loopback listener: Operation not permitted",
                Some(SandboxIssue::LoopbackListener),
            ),
            ("unexpected error", None),
        ] {
            let issue = sandbox_issue(&format!("MXC: {reason} at private-project-path"));
            assert_eq!(issue, expected);
            let message = diagnostics(&PermissionState {
                sandbox_issue: issue,
                ..Default::default()
            });
            assert!(!message.contains("private-project-path"));
            assert_eq!(
                message.contains("OVEN_MXC_WINDOWS_CONTAINER_UI=1"),
                issue == Some(SandboxIssue::PowerShellUi)
            );
        }
    }
}
