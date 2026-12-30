//! What a tool may do to the workspace.

use serde::{Deserialize, Serialize};

/// What a tool may do to the workspace. The mode decides what each
/// permission means: an ask-mode session may read and ask before it writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolPermission {
    #[default]
    Read,
    Write,
    Execute,
    External,
    Delegate,
}

use crate::{ApprovalDecision, UserRequestId};

/// Legacy is the pre-MXC rollout state. It cannot be selected by a tool or
/// restored from a transcript. FullAccess activation is reserved for a trusted UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionProfile {
    Legacy,
    ReadOnly,
    #[default]
    #[serde(alias = "sandbox")]
    Workspace,
    /// Limited project with explicit, per-command host review.
    Limited,
    /// Stricter projection when review is prohibited or nobody can approve.
    FilesOnly,
    Native,
    FullAccess,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalMode {
    #[default]
    #[serde(alias = "on-request")]
    OnRequest,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PermissionSettings {
    pub profile: PermissionProfile,
    pub approval: ApprovalMode,
    pub allow_host_exception: bool,
}

/// Protocol v4 carries plain-text notices. Old clients and TUI can display the
/// entire receipt. The exact match below is for presentation only; authority
/// always comes from the current permission snapshot and controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionReceipt {
    ReadOnly,
    Workspace,
    HostReview,
    FullAccess,
    Never,
    OnRequest,
    Retry,
    Revoke,
    RevokeOrigin,
}

impl PermissionReceipt {
    pub fn text(self) -> &'static str {
        match self {
            Self::ReadOnly => "Read Only enabled for this session.",
            Self::Workspace => "Workspace access enabled.",
            Self::HostReview => {
                "Host review enabled. Request a command again for one-time approval."
            }
            Self::FullAccess => {
                "Full Access enabled. The primary agent can run host commands. /permissions revoke"
            }
            Self::Never => "Requests requiring approval will be denied.",
            Self::OnRequest => "On-request approval enabled.",
            Self::Retry => "Prior refusals cleared. Request the operation again.",
            Self::Revoke => "Temporary grants revoked.",
            Self::RevokeOrigin => "Website grant revoked.",
        }
    }

    pub fn from_notice(text: &str) -> Option<Self> {
        [
            Self::ReadOnly,
            Self::Workspace,
            Self::HostReview,
            Self::FullAccess,
            Self::Never,
            Self::OnRequest,
            Self::Retry,
            Self::Revoke,
            Self::RevokeOrigin,
        ]
        .into_iter()
        .find(|v| v.text() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxStatus {
    #[default]
    Unchecked,
    Ready,
    Unsupported,
    Failed,
}

impl SandboxStatus {
    pub fn unavailable(self) -> bool {
        matches!(self, Self::Unsupported | Self::Failed)
    }
}

/// Only allowlisted probe results cross the session boundary. SDK errors
/// can contain host paths, process arguments or environment details.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxIssue {
    WindowsPsec,
    PowerShellUi,
    LinuxLoopback,
    LoopbackListener,
    PermissionDenied,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PermissionState {
    pub settings: PermissionSettings,
    pub controller_epoch: u64,
    pub pending: usize,
    pub web_origins: Vec<String>,
    pub sandbox_available: bool,
    pub sandbox_probed: bool,
    pub sandbox_unsupported: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sandbox_issue: Option<SandboxIssue>,
    pub native_allowed: bool,
    pub limited_review_allowed: bool,
    pub approval_locked: bool,
    pub host_exception_allowed: bool,
    pub full_access_allowed: bool,
    /// Only the current controller receives an outstanding one-shot challenge.
    pub full_access_challenge: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Principal {
    Agent,
    Plugin,
    Subagent,
    Automation,
    ManualShell,
    Maintenance,
}

/// Derived by the host, never deserialized from model arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedAction {
    Read,
    Write,
    Process,
    OfflineProcess,
    Delegate,
    PublicGet { origin: String },
    Unmanaged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecutionOutcome<T> {
    Completed(T),
    Denied(&'static str),
    Failed(String),
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PermissionDecision {
    Allow,
    Ask(ApprovalScope),
    Deny(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ApprovalScope {
    Once,
    HostReview,
    HostOnce,
    WebGet { origin: String },
}

impl ApprovalScope {
    pub fn choices(&self) -> &'static [ApprovalDecision] {
        use ApprovalDecision::*;
        match self {
            Self::Once => &[Rejected, Approved],
            Self::HostReview => &[Rejected, ReviewHost],
            Self::HostOnce => &[Rejected, ConfirmHostOnce],
            Self::WebGet { .. } => &[Rejected, Approved, AllowSessionOrigin],
        }
    }

    pub fn warning(&self) -> String {
        match self {
            Self::Once => "Allow only this operation?".into(),
            Self::HostReview => "Host execution requested. Review the full command before deciding. Nothing has started.".into(),
            Self::HostOnce => "Unsandboxed host command and children can access your files, credentials and network.".into(),
            Self::WebGet { origin } => format!("Send HTTPS GET to {origin}. The URL may send private data. Session access covers every path and query on this origin for web_fetch."),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalSpec {
    pub operation_id: UserRequestId,
    pub principal: Principal,
    pub policy_epoch: u64,
    pub controller_epoch: u64,
    pub scope: ApprovalScope,
}

impl PermissionState {
    // Keep the original two fields readable by v5 clients.
    pub fn set_sandbox_status(&mut self, status: SandboxStatus) {
        self.sandbox_issue = None;
        self.sandbox_probed = status != SandboxStatus::Unchecked;
        self.sandbox_available = status == SandboxStatus::Ready;
        self.sandbox_unsupported = status == SandboxStatus::Unsupported;
    }

    pub fn sandbox_status(&self) -> SandboxStatus {
        if self.sandbox_unsupported {
            SandboxStatus::Unsupported
        } else if !self.sandbox_probed {
            SandboxStatus::Unchecked
        } else if self.sandbox_available {
            SandboxStatus::Ready
        } else {
            SandboxStatus::Failed
        }
    }

    pub fn limited_workspace(&self) -> bool {
        self.settings.profile == PermissionProfile::Workspace
            && self.sandbox_status().unavailable()
            && !self.settings.allow_host_exception
    }

    pub fn startup_notice(&self) -> Option<&'static str> {
        if self.settings.profile == PermissionProfile::Workspace
            && self.settings.allow_host_exception
            && self.sandbox_status().unavailable()
        {
            return Some(
                "Command isolation unavailable. Each host command requires separate review and approval. /permissions",
            );
        }
        if self.limited_workspace() {
            return Some(if self.sandbox_unsupported {
                "This system cannot isolate commands. Workspace file edits still work. Use oven environment set to change the project environment."
            } else {
                "The command sandbox check failed. Workspace file edits still work. See /permissions."
            });
        }
        self.settings.startup_notice()
    }

    /// Shared compact indicator for Desktop and TUI. Keep origins out of
    /// the status line. The controller can inspect them with /permissions.
    pub fn status(&self) -> String {
        let mut label = self.settings.status();
        if self.limited_workspace() {
            label.push_str(" · No commands");
        }
        if !self.web_origins.is_empty() {
            label.push_str(&format!(" · HTTPS ×{}", self.web_origins.len()));
        }
        if self.pending > 0 {
            label.push_str(&format!(" · Pending {}", self.pending));
        }
        label
    }
}

impl PermissionSettings {
    pub fn limited(self) -> bool {
        matches!(
            self.profile,
            PermissionProfile::Limited | PermissionProfile::FilesOnly
        )
    }

    /// This controls tool visibility only. The host rechecks every operation.
    pub fn commands_available(self, sandbox: SandboxStatus, ask: bool) -> bool {
        match self.profile {
            PermissionProfile::ReadOnly | PermissionProfile::FilesOnly => false,
            PermissionProfile::Limited => !ask && self.approval == ApprovalMode::OnRequest,
            PermissionProfile::Workspace => {
                !sandbox.unavailable()
                    || (self.allow_host_exception
                        && !ask
                        && self.approval == ApprovalMode::OnRequest)
            }
            _ => true,
        }
    }

    /// Full Access elevates explicit primary-agent operations only. It must
    /// never re-enable implicit inputs, scripts or background integrations.
    pub fn guard_context(self) -> bool {
        self.profile != PermissionProfile::Legacy
    }

    pub fn integrations(self) -> bool {
        matches!(
            self.profile,
            PermissionProfile::Legacy | PermissionProfile::Native
        )
    }

    /// Keep the entire /permissions reply visible in interactive clients.
    /// The controller independently validates the challenge and its deadline.
    pub fn notice_duration(text: &str) -> Option<std::time::Duration> {
        if text.starts_with("Full Access for ") {
            Some(std::time::Duration::from_secs(60))
        } else if text.starts_with("Permissions ") {
            Some(std::time::Duration::from_secs(20))
        } else {
            None
        }
    }

    pub fn startup_notice(self) -> Option<&'static str> {
        match self.profile {
            PermissionProfile::Native => Some(
                "Native runs commands as you, with access to your files, credentials and network. /permissions",
            ),
            PermissionProfile::Workspace => Some(
                "Workspace allows file edits. Commands have no network access. File contents may reach the model. /permissions",
            ),
            PermissionProfile::FilesOnly => Some(
                "Files Only allows workspace file edits. No agent commands or web requests. File contents may reach the model. /permissions",
            ),
            PermissionProfile::Limited if self.approval == ApprovalMode::Never => Some(
                "Limited allows workspace file edits. Command approvals are disabled. /permissions",
            ),
            PermissionProfile::Limited => Some(
                "Limited allows workspace file edits. Each host command requires your approval and can access files, credentials and the network. /permissions",
            ),
            PermissionProfile::ReadOnly => Some(
                "Read Only: file contents may reach the model. No agent writes or commands. /permissions",
            ),
            PermissionProfile::FullAccess => Some(
                "Full Access uses your host files, credentials and network. /permissions revoke",
            ),
            PermissionProfile::Legacy => None,
        }
    }

    pub fn restricted(self) -> bool {
        matches!(
            self.profile,
            PermissionProfile::ReadOnly
                | PermissionProfile::Workspace
                | PermissionProfile::FilesOnly
                | PermissionProfile::Limited
        )
    }

    pub fn status(self) -> String {
        let mut label: String = match self.profile {
            PermissionProfile::Legacy => " · Legacy host".into(),
            PermissionProfile::Workspace => " · Workspace".into(),
            PermissionProfile::FilesOnly => " · Files Only".into(),
            PermissionProfile::Limited => " · Limited".into(),
            PermissionProfile::Native => " · Native".into(),
            PermissionProfile::ReadOnly => " · Read Only".into(),
            PermissionProfile::FullAccess => " · Full Access".into(),
        };
        if self.allow_host_exception {
            label.push_str(" · Host prompts");
        }
        if self.approval == ApprovalMode::Never {
            label.push_str(" · Never");
        }
        label
    }

    /// The mode, declaration and role gates run first. OfflineProcess is
    /// constructed by the host only after an MXC capability probe.
    pub fn decide(
        self,
        principal: Principal,
        action: ResolvedAction,
        ask: bool,
        interactive: bool,
    ) -> PermissionDecision {
        use PermissionDecision::*;
        use PermissionProfile::*;
        use ResolvedAction::*;
        if self.profile == Native
            && (!interactive || !matches!(principal, Principal::Agent | Principal::Plugin))
        {
            return Deny("native_requires_controller");
        }
        if self.profile == FullAccess
            && (principal != Principal::Agent
                || !interactive
                || self.approval == ApprovalMode::Never
                || ask)
        {
            return Deny("full_access_requires_controller");
        }
        let restricted = self.restricted();
        if restricted
            && !matches!(
                principal,
                Principal::Agent | Principal::Automation | Principal::Subagent
            )
        {
            return Deny("unmanaged_principal");
        }
        let scope = match action {
            Read => return Allow,
            Process if self.profile == Native && principal == Principal::Plugin => {
                ApprovalScope::Once
            }
            _ if self.profile == Native && principal == Principal::Plugin => {
                return Deny("plugin_operation_unavailable");
            }
            Delegate if principal == Principal::Subagent || ask => {
                return Deny("delegation_unavailable");
            }
            Delegate => return Allow,
            _ if self.profile == ReadOnly => return Deny("read_only"),
            Process if self.profile == Limited && !ask => ApprovalScope::HostOnce,
            _ if matches!(self.profile, FilesOnly | Limited) && action != Write => {
                return Deny("files_only");
            }
            Process if ask && self.profile == Native => ApprovalScope::Once,
            OfflineProcess if ask && self.profile == Workspace => ApprovalScope::Once,
            _ if ask && self.profile != Legacy => return Deny("ask_restricted"),
            Process if ask => ApprovalScope::HostOnce,
            _ if !restricted => return Allow,
            Write | OfflineProcess => return Allow,
            Process if self.allow_host_exception => ApprovalScope::HostOnce,
            Process => return Deny("sandbox_unavailable"),
            PublicGet { origin } => ApprovalScope::WebGet { origin },
            Unmanaged => return Deny("unmanaged_operation"),
        };
        if self.approval == ApprovalMode::Never
            || !interactive
            || !matches!(principal, Principal::Agent | Principal::Plugin)
        {
            Deny("approval_unavailable")
        } else {
            Ask(scope)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PermissionDecision::*;
    use Principal::*;
    use ResolvedAction::*;

    #[test]
    fn sandbox_status_and_tool_visibility_preserve_explicit_host_review() {
        use SandboxStatus::*;
        let mut p = PermissionState::default();
        for status in [Unchecked, Ready, Unsupported, Failed] {
            p.set_sandbox_status(status);
            let copy: PermissionState =
                serde_json::from_value(serde_json::to_value(&p).unwrap()).unwrap();
            assert_eq!(copy.sandbox_status(), status);
            assert_eq!(copy.limited_workspace(), status.unavailable());
            let settings = copy.settings;
            assert_eq!(
                settings.commands_available(status, false),
                !status.unavailable()
            );
            let review = PermissionSettings {
                allow_host_exception: true,
                ..settings
            };
            assert!(review.commands_available(status, false));
            assert_eq!(
                review.commands_available(status, true),
                !status.unavailable()
            );
            assert_eq!(
                PermissionSettings {
                    approval: ApprovalMode::Never,
                    ..review
                }
                .commands_available(status, false),
                !status.unavailable()
            );
            for profile in [PermissionProfile::Native, PermissionProfile::FullAccess] {
                assert!(
                    PermissionSettings {
                        profile,
                        ..settings
                    }
                    .commands_available(status, false)
                );
            }
        }
        let old: PermissionState =
            serde_json::from_str(r#"{"sandbox_probed":true,"sandbox_available":false}"#).unwrap();
        assert_eq!(old.sandbox_status(), Failed);
        assert_eq!(old.sandbox_issue, None);
        assert!(!old.native_allowed);
    }

    #[test]
    fn probe_diagnostics_round_trip_without_changing_access_or_surviving_a_new_status() {
        let mut state = PermissionState::default();
        state.set_sandbox_status(SandboxStatus::Failed);
        for issue in [
            SandboxIssue::WindowsPsec,
            SandboxIssue::PowerShellUi,
            SandboxIssue::LinuxLoopback,
            SandboxIssue::LoopbackListener,
            SandboxIssue::PermissionDenied,
        ] {
            state.sandbox_issue = Some(issue);
            let mut copy: PermissionState =
                serde_json::from_value(serde_json::to_value(&state).unwrap()).unwrap();
            assert_eq!(copy, state);
            assert!(
                !copy
                    .settings
                    .commands_available(copy.sandbox_status(), false)
            );
            copy.set_sandbox_status(SandboxStatus::Ready);
            assert_eq!(copy.sandbox_issue, None);
            assert!(
                serde_json::to_value(copy)
                    .unwrap()
                    .get("sandbox_issue")
                    .is_none()
            );
        }
    }

    #[test]
    fn limited_only_requests_a_live_agents_approval_for_a_specific_host_command() {
        let mut settings = PermissionSettings {
            profile: PermissionProfile::Limited,
            ..Default::default()
        };
        assert!(settings.restricted());
        assert!(!settings.integrations());
        assert!(settings.commands_available(SandboxStatus::Unsupported, false));
        assert!(!settings.commands_available(SandboxStatus::Ready, true));
        assert_eq!(
            settings.decide(Agent, Process, false, true),
            Ask(ApprovalScope::HostOnce)
        );
        for role in [
            Agent,
            Automation,
            Subagent,
            Maintenance,
            Plugin,
            ManualShell,
        ] {
            assert!(matches!(
                settings.decide(role, Process, false, false),
                Deny(_)
            ));
            assert!(matches!(
                settings.decide(role, Process, true, true),
                Deny(_)
            ));
            assert!(matches!(
                settings.decide(role, OfflineProcess, false, true),
                Deny(_)
            ));
            if role != Agent {
                assert!(matches!(
                    settings.decide(role, Process, false, true),
                    Deny(_)
                ));
            }
        }
        assert_eq!(settings.decide(Agent, Write, false, true), Allow);
        settings.approval = ApprovalMode::Never;
        assert!(!settings.commands_available(SandboxStatus::Ready, false));
        assert!(matches!(
            settings.decide(Agent, Process, false, true),
            Deny(_)
        ));
    }

    #[test]
    fn files_only_cannot_acquire_commands_or_web_grants_even_if_mxc_recovers() {
        let settings = PermissionSettings {
            profile: PermissionProfile::FilesOnly,
            allow_host_exception: true,
            ..Default::default()
        };
        assert!(settings.restricted());
        assert!(!settings.integrations());
        assert!(!settings.commands_available(SandboxStatus::Ready, false));
        for role in [Agent, Automation, Subagent] {
            assert_eq!(settings.decide(role, Read, false, true), Allow);
            assert_eq!(settings.decide(role, Write, false, true), Allow);
            assert!(matches!(settings.decide(role, Write, true, true), Deny(_)));
            for action in [
                Process,
                OfflineProcess,
                PublicGet {
                    origin: "https://docs.rs".into(),
                },
                Unmanaged,
            ] {
                assert!(matches!(
                    settings.decide(role, action, false, true),
                    Deny(_)
                ));
            }
        }
    }

    #[test]
    fn native_commands_require_a_controller_and_ask_approves_one_operation() {
        let native = PermissionSettings {
            profile: PermissionProfile::Native,
            ..Default::default()
        };
        assert!(native.integrations());
        assert_eq!(native.decide(Agent, Process, false, true), Allow);
        assert_eq!(
            native.decide(Agent, Process, true, true),
            Ask(ApprovalScope::Once)
        );
        assert_eq!(native.decide(Plugin, Read, false, true), Allow);
        assert_eq!(
            native.decide(Plugin, Process, false, true),
            Ask(ApprovalScope::Once)
        );
        for action in [Write, Delegate, Unmanaged] {
            assert!(matches!(
                native.decide(Plugin, action, false, true),
                Deny(_)
            ));
        }
        for role in [Automation, Subagent, Maintenance, ManualShell] {
            for action in [Process, Write, Delegate, Unmanaged] {
                assert!(matches!(native.decide(role, action, false, true), Deny(_)));
            }
        }
        for action in [Process, Write, Delegate, Unmanaged] {
            assert!(matches!(
                native.decide(Agent, action, false, false),
                Deny(_)
            ));
        }
        for action in [Write, Delegate, Unmanaged] {
            assert!(matches!(native.decide(Agent, action, true, true), Deny(_)));
        }
        for (profile, command) in [
            (PermissionProfile::Native, Process),
            (PermissionProfile::Workspace, OfflineProcess),
        ] {
            let never = PermissionSettings {
                profile,
                approval: ApprovalMode::Never,
                ..native
            };
            assert_eq!(
                never.decide(Agent, command, true, true),
                Deny("approval_unavailable")
            );
        }
    }

    #[test]
    fn policy_is_an_intersection() {
        let workspace = PermissionSettings {
            profile: PermissionProfile::Workspace,
            ..Default::default()
        };
        let read_only = PermissionSettings {
            profile: PermissionProfile::ReadOnly,
            ..workspace
        };
        let exception = PermissionSettings {
            allow_host_exception: true,
            ..workspace
        };
        let web = PublicGet {
            origin: "https://docs.rs".into(),
        };
        assert_eq!(
            workspace.decide(Agent, Process, false, true),
            Deny("sandbox_unavailable")
        );
        assert_eq!(
            exception.decide(Agent, Process, false, true),
            Ask(ApprovalScope::HostOnce)
        );
        assert_eq!(workspace.decide(Agent, Write, false, true), Allow);
        assert_eq!(read_only.decide(Agent, Read, false, false), Allow);
        assert_eq!(
            workspace.decide(Subagent, OfflineProcess, false, false),
            Allow
        );
        assert_eq!(
            workspace.decide(Automation, OfflineProcess, false, false),
            Allow
        );
        assert_eq!(read_only.decide(Agent, Delegate, false, false), Allow);
        assert!(matches!(
            workspace.decide(Subagent, Delegate, false, true),
            Deny(_)
        ));
        assert_eq!(
            read_only.decide(Agent, OfflineProcess, false, true),
            Deny("read_only")
        );
        assert_eq!(
            exception.decide(Agent, OfflineProcess, true, true),
            Ask(ApprovalScope::Once)
        );
        for action in [Write, Process, web.clone(), Unmanaged] {
            assert!(matches!(
                read_only.decide(Agent, action.clone(), false, true),
                Deny(_)
            ));
            assert!(matches!(
                exception.decide(Agent, action, true, true),
                Deny(_)
            ));
        }
        for principal in [Automation, Subagent, Plugin, Maintenance, ManualShell] {
            assert!(matches!(
                exception.decide(principal, Process, false, false),
                Deny(_)
            ));
            assert!(matches!(
                workspace.decide(principal, web.clone(), false, false),
                Deny(_)
            ));
        }
        let never = PermissionSettings {
            approval: ApprovalMode::Never,
            ..exception
        };
        assert_eq!(
            never.decide(Agent, Process, false, true),
            Deny("approval_unavailable")
        );
        assert_eq!(
            never.decide(Agent, web, false, true),
            Deny("approval_unavailable")
        );
    }

    #[test]
    fn host_commands_require_interactive_primary_agent_and_never_skip_confirmation() {
        use ApprovalMode::{Never, OnRequest};
        use PermissionProfile::{ReadOnly, Workspace};

        let roles = [
            Agent,
            Plugin,
            Subagent,
            Automation,
            ManualShell,
            Maintenance,
        ];
        let modes = [
            (Workspace, OnRequest),
            (ReadOnly, OnRequest),
            (Workspace, Never),
            (ReadOnly, Never),
        ];
        let policies = modes.into_iter().flat_map(|(profile, approval)| {
            [false, true].map(|allow_host_exception| PermissionSettings {
                profile,
                approval,
                allow_host_exception,
            })
        });
        for settings in policies {
            for principal in roles {
                for (ask, interactive) in
                    [(false, false), (false, true), (true, false), (true, true)]
                {
                    let prompt = settings.profile == Workspace
                        && settings.approval == OnRequest
                        && settings.allow_host_exception
                        && principal == Agent
                        && !ask
                        && interactive;
                    let decision = settings.decide(principal, Process, ask, interactive);
                    assert!(
                        matches!(
                            (&decision, prompt),
                            (Ask(ApprovalScope::HostOnce), true) | (Deny(_), false)
                        ),
                        "{settings:?} {principal:?} ask={ask} interactive={interactive}: {decision:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn old_approval_events_decode_without_grant_metadata() {
        let event = crate::ToolEvent::ApprovalRequested {
            request_id: UserRequestId::next(),
            call_id: crate::ToolCallId::next(),
            name: "legacy".into(),
            view: crate::ToolView::named("example"),
            spec: None,
        };
        let wire = serde_json::to_string(&event).unwrap();
        assert!(!wire.contains("spec"));
        assert!(matches!(
            serde_json::from_str::<crate::ToolEvent>(&wire).unwrap(),
            crate::ToolEvent::ApprovalRequested { spec: None, .. }
        ));
    }

    #[test]
    fn server_membership_is_not_a_wire_command() {
        assert!(
            serde_json::from_str::<crate::Command>(
                r#"{"kind":"controller_changed","connected":true}"#
            )
            .is_err()
        );
        assert_eq!(crate::local::VERSION, 5);
    }
}
