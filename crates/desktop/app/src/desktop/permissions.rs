//! A session menu only submits requests. The runtime owns policy and grants.
use super::{Desktop, Key, Locale, Panel, Section, Session, commands::keyboard::next_index};
use crate::model::Frame;
use gpui::{Context, Keystroke, ScrollHandle};
use oven_app::{
    AgentMode, ApprovalMode, PermissionProfile as Profile, PermissionReceipt, PermissionState,
    SandboxIssue,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    Main,
    Access,
    Approval,
    Grants,
    Info,
    Read,
    Full,
}

pub(super) struct Menu {
    pub page: Page,
    pub cursor: usize,
    pub scroll: ScrollHandle,
    previous: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Action {
    Open(Page),
    Project,
    Modes,
    Close,
    Submit(String),
    Disabled,
}

pub(super) struct Row {
    pub id: &'static str,
    pub label: String,
    pub description: Option<String>,
    pub action: Action,
    pub selected: bool,
    pub danger: bool,
}

impl Row {
    fn new(id: &'static str, label: &str, action: Action) -> Self {
        Self {
            id,
            label: label.into(),
            description: None,
            action,
            selected: false,
            danger: false,
        }
    }
    fn hint(mut self, hint: &str) -> Self {
        self.description = Some(hint.into());
        self
    }
    fn checked(mut self, selected: bool) -> Self {
        self.selected = selected;
        if selected {
            self.action = Action::Disabled;
        }
        self
    }
    fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
}

pub(super) fn profile_key(profile: Profile) -> Key {
    match profile {
        Profile::ReadOnly => Key::PermissionRead,
        Profile::FilesOnly => Key::ProjectFilesOnly,
        Profile::Limited => Key::ProjectLimited,
        Profile::Workspace => Key::PermissionWorkspace,
        Profile::Native => Key::ProjectNative,
        Profile::FullAccess | Profile::Legacy => Key::PermissionFull,
    }
}

pub(super) fn effective_key(p: &PermissionState) -> Key {
    if p.limited_workspace()
        || (p.settings.profile == Profile::Limited && p.settings.approval == ApprovalMode::Never)
    {
        Key::ProjectFilesOnly
    } else {
        profile_key(p.settings.profile)
    }
}

fn sandbox_hint(issue: Option<SandboxIssue>) -> Option<Key> {
    Some(match issue? {
        SandboxIssue::PowerShellUi => Key::PermissionSandboxPowerShell,
        SandboxIssue::WindowsPsec => Key::PermissionSandboxPsec,
        SandboxIssue::LinuxLoopback => Key::PermissionSandboxLoopback,
        SandboxIssue::LoopbackListener => Key::PermissionSandboxListener,
        SandboxIssue::PermissionDenied => Key::PermissionSandboxDenied,
    })
}

pub(super) fn workspace_hint(levels: &oven_app::AppLevels) -> Key {
    let p = &levels.permissions;
    if p.settings.limited() {
        if levels.ask_restricted {
            Key::ProjectReadHint
        } else if !p.limited_review_allowed {
            Key::ProjectReviewBlocked
        } else if levels.planning
            || p.settings.approval == ApprovalMode::Never
            || p.settings.profile == Profile::FilesOnly
        {
            Key::ProjectFilesHint
        } else {
            Key::ProjectLimitedHint
        }
    } else if p.settings.allow_host_exception && p.sandbox_status().unavailable() {
        Key::PermissionHostHint
    } else if p.sandbox_unsupported {
        Key::PermissionUnsupported
    } else if p.sandbox_status().unavailable() {
        sandbox_hint(p.sandbox_issue).unwrap_or(Key::PermissionUnavailable)
    } else {
        Key::PermissionWorkspaceHint
    }
}

pub(super) fn native_hint(levels: &oven_app::AppLevels) -> Key {
    if levels.ask_restricted {
        Key::PermissionNativeAsk
    } else {
        Key::PermissionNative
    }
}

pub(super) fn mode_label(levels: &oven_app::AppLevels) -> String {
    let mut label = super::view::mode_info(levels.mode).0;
    if levels.ask_restricted {
        label.push_str(" · Ask");
    } else if levels.planning {
        label.push_str(" · Plan");
    }
    label
}

fn approval_key(p: &PermissionState) -> Key {
    match p.settings.approval {
        ApprovalMode::Never => Key::PermissionNever,
        ApprovalMode::OnRequest => Key::PermissionAsk,
    }
}

pub(super) fn receipt_label(
    c: &Session,
    receipt: PermissionReceipt,
    lang: Locale,
) -> Option<String> {
    use PermissionReceipt::*;
    let p = &c.frame.levels.permissions;
    let settings = p.settings;
    let t = |key| lang.get(key);
    // A receipt can precede the snapshot, outlive a grant or be ordinary plugin
    // text. Do not announce access based on a matching string alone.
    if c.read_only() || c.detached() {
        return None;
    }
    let host = settings.approval == ApprovalMode::OnRequest
        && !c.frame.levels.ask_restricted
        && !c.frame.levels.planning;
    Some(match receipt {
        FullAccess if host && settings.profile == Profile::FullAccess => {
            t(Key::PermissionFullEnabled).into()
        }
        HostReview
            if host && settings.profile == Profile::Workspace && settings.allow_host_exception =>
        {
            t(Key::PermissionHostEnabled).into()
        }
        ReadOnly if settings.profile == Profile::ReadOnly => {
            format!("{} · {}", t(Key::PermissionProfile), t(Key::PermissionRead))
        }
        Workspace if settings.profile == Profile::Workspace && !settings.allow_host_exception => {
            format!(
                "{} · {}",
                t(Key::PermissionProfile),
                t(Key::PermissionWorkspace)
            )
        }
        Never | OnRequest if (receipt == Never) == (settings.approval == ApprovalMode::Never) => {
            format!("{} · {}", t(Key::PermissionApproval), t(approval_key(p)))
        }
        Retry => t(Key::PermissionRetry).into(),
        Revoke if grant_count(p) == 0 => t(Key::PermissionRevoked).into(),
        RevokeOrigin => t(Key::PermissionOriginRevoked).into(),
        _ => return None,
    })
}

fn grant_count(p: &PermissionState) -> usize {
    p.web_origins.len()
        + usize::from(p.settings.allow_host_exception)
        + usize::from(p.settings.profile == Profile::FullAccess)
}

fn submit(arg: &str) -> Action {
    Action::Submit(arg.into())
}

impl Menu {
    fn main_rows(&self, c: &Session, lang: Locale) -> Vec<Row> {
        let t = |key| lang.get(key);
        let mut info = Row::new(
            "permission-info",
            t(Key::PermissionInfo),
            Action::Open(Page::Info),
        );
        if c.sandbox_unavailable() {
            info = info.hint(t(workspace_hint(&c.frame.levels)));
        }
        vec![
            Row::new("permission-modes", t(Key::MenuMode), Action::Modes),
            Row::new(
                "permission-access",
                t(Key::PermissionProfile),
                Action::Open(Page::Access),
            ),
            Row::new(
                "permission-approval",
                t(Key::PermissionApproval),
                Action::Open(Page::Approval),
            ),
            Row::new(
                "permission-grants",
                t(Key::PermissionGrants),
                Action::Open(Page::Grants),
            ),
            info,
            Row::new(
                "permission-project",
                t(Key::ProjectEnvironment),
                Action::Project,
            ),
        ]
    }

    pub fn value(&self, row: &Row, frame: &Frame, lang: Locale) -> Option<String> {
        let p = &frame.levels.permissions;
        if self.page != Page::Main {
            return None;
        }
        Some(match row.action {
            Action::Modes => mode_label(&frame.levels),
            Action::Open(Page::Access) => lang.get(effective_key(p)).into(),
            Action::Open(Page::Approval) => lang.get(approval_key(p)).into(),
            Action::Open(Page::Grants) => grant_count(p).to_string(),
            _ => return None,
        })
    }

    fn access_rows(&self, frame: &Frame, lang: Locale) -> Vec<Row> {
        let l = &frame.levels;
        let p = &l.permissions;
        let profile = p.settings.profile;
        let t = |key| lang.get(key);
        let allow = p.full_access_allowed
            && profile == Profile::Workspace
            && l.phase.is_idle()
            && !l.ask_restricted
            && !l.planning
            && l.mode == AgentMode::Agent
            && p.settings.approval == ApprovalMode::OnRequest;
        let full = profile == Profile::FullAccess;
        vec![
            Row::new(
                "permission-back",
                t(Key::PermissionMenu),
                Action::Open(Page::Main),
            ),
            Row::new(
                "permission-read",
                t(Key::PermissionRead),
                Action::Open(Page::Read),
            )
            .hint(t(Key::PermissionReadHint))
            .checked(profile == Profile::ReadOnly),
            Row::new(
                "permission-workspace",
                t(
                    if matches!(
                        profile,
                        Profile::FilesOnly | Profile::Limited | Profile::Workspace
                    ) {
                        effective_key(p)
                    } else {
                        Key::PermissionWorkspace
                    },
                ),
                if full || profile == Profile::Native {
                    submit("workspace")
                } else {
                    Action::Disabled
                },
            )
            .hint(t(if profile == Profile::ReadOnly {
                Key::PermissionLocked
            } else if profile == Profile::Native {
                Key::PermissionSessionSandbox
            } else {
                workspace_hint(l)
            }))
            .checked(matches!(
                profile,
                Profile::Workspace | Profile::Limited | Profile::FilesOnly
            )),
            if profile == Profile::Native {
                Row::new("permission-native", t(Key::ProjectNative), Action::Disabled)
                    .hint(t(native_hint(l)))
                    .checked(true)
            } else {
                Row::new(
                    "permission-full",
                    t(Key::PermissionFull),
                    if allow {
                        Action::Open(Page::Full)
                    } else {
                        Action::Disabled
                    },
                )
                .hint(t(if allow || full {
                    Key::PermissionFullHint
                } else {
                    Key::PermissionFullOff
                }))
                .checked(full)
            },
        ]
    }

    fn detail_rows(&self, c: &Session, lang: Locale) -> Vec<Row> {
        let levels = &c.frame.levels;
        let p = &levels.permissions;
        let t = |key| lang.get(key);
        let profile = p.settings.profile;
        let access = match profile {
            Profile::ReadOnly => Key::PermissionReadHint,
            Profile::Limited | Profile::FilesOnly => workspace_hint(levels),
            Profile::Native => native_hint(levels),
            Profile::FullAccess | Profile::Legacy => Key::PermissionFullHint,
            Profile::Workspace if levels.ask_restricted => Key::AskHelp,
            Profile::Workspace if p.sandbox_unsupported => Key::PermissionUnsupported,
            Profile::Workspace if !p.sandbox_probed => Key::PermissionProbePending,
            Profile::Workspace if !p.sandbox_available => {
                sandbox_hint(p.sandbox_issue).unwrap_or(Key::PermissionRepair)
            }
            Profile::Workspace => Key::PermissionProbeReady,
        };
        let approval = if p.settings.approval == ApprovalMode::Never {
            Key::PermissionNeverHint
        } else if profile == Profile::Workspace {
            Key::PermissionWeb
        } else {
            Key::PermissionPrivacy
        };
        let mut rows = vec![Row::new(
            "permission-back",
            t(Key::PermissionMenu),
            Action::Open(Page::Main),
        )];
        if c.sandbox_unavailable() {
            if let Some(row) = host_row(c, lang) {
                rows.push(row);
            } else {
                rows.push(Row::new(
                    "permission-host-off",
                    t(Key::PermissionHostOff),
                    Action::Disabled,
                ));
            }
        }
        rows.extend([
            Row::new("permission-current", t(effective_key(p)), Action::Disabled).hint(&format!(
                "{}\n{}",
                c.root.display(),
                t(access)
            )),
            Row::new(
                "permission-policy",
                t(approval_key(p)),
                Action::Open(Page::Approval),
            )
            .hint(t(approval)),
            Row::new(
                "permission-current-grants",
                &format!("{} · {}", t(Key::PermissionGrants), grant_count(p)),
                Action::Open(Page::Grants),
            ),
        ]);
        rows
    }

    fn grant_rows(&self, c: &Session, lang: Locale) -> Vec<Row> {
        let p = &c.frame.levels.permissions;
        let t = |key| lang.get(key);
        let mut rows = vec![Row::new(
            "permission-back",
            t(Key::PermissionMenu),
            Action::Open(Page::Main),
        )];
        if grant_count(p) > 0 {
            rows.push(
                Row::new(
                    "permission-revoke-all",
                    t(Key::PermissionRevokeAll),
                    submit("revoke"),
                )
                .danger(),
            );
        } else {
            rows.push(Row::new(
                "permission-empty",
                t(Key::PermissionEmpty),
                Action::Disabled,
            ));
        }
        if p.settings.profile == Profile::FullAccess {
            rows.push(Row::new(
                "permission-revoke-full",
                &format!("{} · {}", t(Key::PermissionRevoke), t(Key::PermissionFull)),
                submit("workspace"),
            ));
        }
        rows.extend(host_row(c, lang));
        for origin in &p.web_origins {
            rows.push(
                Row::new(
                    "permission-revoke-origin",
                    origin,
                    submit(&format!("revoke {origin}")),
                )
                .hint(t(Key::PermissionRevoke)),
            );
        }
        rows
    }

    pub fn rows(&self, c: &Session, lang: Locale) -> Vec<Row> {
        let p = &c.frame.levels.permissions;
        let t = |key| lang.get(key);
        let cancel = Row::new("permission-cancel", t(Key::PermissionCancel), Action::Close);
        match self.page {
            Page::Main => self.main_rows(c, lang),
            Page::Access => self.access_rows(&c.frame, lang),
            Page::Info => self.detail_rows(c, lang),
            Page::Grants => self.grant_rows(c, lang),
            Page::Approval => vec![
                Row::new(
                    "permission-back",
                    t(Key::PermissionMenu),
                    Action::Open(Page::Main),
                ),
                Row::new(
                    "permission-on-request",
                    t(Key::PermissionAsk),
                    if p.approval_locked {
                        Action::Disabled
                    } else {
                        submit("on-request")
                    },
                )
                .checked(p.settings.approval == ApprovalMode::OnRequest),
                Row::new("permission-never", t(Key::PermissionNever), submit("never"))
                    .hint(t(if p.approval_locked {
                        Key::PermissionLocked
                    } else {
                        Key::PermissionNeverHint
                    }))
                    .checked(p.settings.approval == ApprovalMode::Never),
            ],
            Page::Read => vec![
                cancel,
                Row::new(
                    "permission-confirm-read",
                    t(Key::PermissionRead),
                    submit("read-only"),
                )
                .hint(t(Key::PermissionReadHint)),
            ],
            Page::Full => {
                let token = p
                    .full_access_challenge
                    .as_ref()
                    .filter(|v| Some(*v) != self.previous.as_ref());
                let confirm = match token {
                    Some(token) => Row::new(
                        "permission-confirm-full",
                        t(Key::PermissionConfirm),
                        submit(&format!("confirm-full {token}")),
                    )
                    .danger(),
                    None => Row::new("permission-wait", t(Key::PermissionWait), Action::Disabled),
                };
                vec![
                    Row::new(
                        "permission-warning",
                        t(Key::PermissionFull),
                        Action::Disabled,
                    )
                    .hint(&format!(
                        "{}\n{}\n{}",
                        c.root.display(),
                        t(Key::PermissionFullHint),
                        t(Key::PermissionRisk)
                    )),
                    cancel,
                    confirm,
                ]
            }
        }
    }
}

fn host_row(c: &Session, lang: Locale) -> Option<Row> {
    let levels = &c.frame.levels;
    let p = &levels.permissions;
    if !p.host_exception_allowed
        || p.settings.profile != Profile::Workspace
        || p.settings.approval != ApprovalMode::OnRequest
    {
        return None;
    }
    let label = lang.get(Key::PermissionHost);
    let (title, action, hint) = if p.settings.allow_host_exception {
        (
            format!("{} · {label}", lang.get(Key::PermissionRevoke)),
            submit("workspace"),
            Key::PermissionHostArmed,
        )
    } else if !c.idle()
        || levels.ask_restricted
        || levels.planning
        || c.frame.has_active_subagents()
    {
        (label.to_owned(), Action::Disabled, Key::PermissionHostBusy)
    } else {
        (
            label.to_owned(),
            submit("host-once"),
            Key::PermissionHostHint,
        )
    };
    Some(Row::new("permission-host", &title, action).hint(lang.get(hint)))
}

impl Session {
    pub(super) fn open_modes(&mut self) {
        self.close_pickers();
        self.mode_scroll = ScrollHandle::new();
        self.mode_cursor = self
            .frame
            .modes
            .iter()
            .position(|m| m == &self.frame.levels.mode)
            .or_else(|| (!self.frame.modes.is_empty()).then_some(0));
        if let Some(index) = self.mode_cursor {
            self.mode_scroll.scroll_to_item(index);
        }
    }

    pub(super) fn sandbox_unavailable(&self) -> bool {
        let p = &self.frame.levels.permissions;
        p.settings.profile == Profile::Workspace && p.sandbox_status().unavailable()
    }

    pub(super) fn open_permissions(&mut self) {
        self.open_permission_page(Page::Main);
    }

    pub(super) fn open_permission_details(&mut self) {
        self.open_permission_page(Page::Info);
    }

    fn open_permission_page(&mut self, page: Page) {
        if self.read_only() || self.detached() || self.pending().is_some() {
            return;
        }
        self.switch_panel(Panel::Session);
        self.dismiss_notice();
        self.dismiss_sandbox_help();
        self.change_permission_page(page);
    }

    fn change_permission_page(&mut self, page: Page) {
        if page == Page::Full && !self.slash("permissions", "full-access-ui".into()) {
            return;
        }
        self.permission_menu = Some(Menu {
            page,
            cursor: usize::from(page == Page::Full),
            scroll: ScrollHandle::new(),
            previous: self.frame.levels.permissions.full_access_challenge.clone(),
        });
    }

    pub(super) fn close_permissions(&mut self) {
        if self
            .permission_menu
            .take()
            .is_some_and(|menu| menu.page == Page::Full)
            && !self.read_only()
            && !self.detached()
        {
            self.slash("permissions", "cancel-full".into());
        }
    }

    pub(super) fn refresh_permission_menu(&mut self, frame: &Frame) {
        let next = &frame.levels.permissions;
        let controller_changed =
            next.controller_epoch != self.frame.levels.permissions.controller_epoch;
        if (controller_changed
            || frame.levels.session.id != self.frame.levels.session.id
            || frame.levels.session.read_only != self.frame.levels.session.read_only)
            && self
                .frame
                .notice
                .as_ref()
                .is_some_and(|(text, _)| PermissionReceipt::from_notice(text).is_some())
        {
            self.dismiss_notice();
        }
        let Some(menu) = &self.permission_menu else {
            return;
        };
        let prev = &self.frame.levels.permissions;
        if frame.levels.session.read_only
            || controller_changed
            || frame.error.is_some() && frame.error != self.frame.error
            || (menu.page == Page::Full
                && (next.settings != prev.settings
                    || !frame.levels.phase.is_idle()
                    || prev.full_access_challenge.is_some()
                        && prev.full_access_challenge != menu.previous
                        && next.full_access_challenge.is_none()))
        {
            self.permission_menu = None;
        }
    }
}

impl Desktop {
    pub(super) fn permission_action(
        &mut self,
        index: usize,
        action: &Action,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.active else { return };
        let c = self.sessions.get_mut(&id).unwrap();
        let Some(menu) = &c.permission_menu else {
            return;
        };
        // A delayed click must never confirm a replacement token or revoke a different origin.
        if c.read_only()
            || c.detached()
            || c.pending().is_some()
            || !menu
                .rows(c, Locale::En)
                .get(index)
                .is_some_and(|row| row.action == *action)
        {
            return;
        }
        match action {
            Action::Disabled => {}
            Action::Project => {
                c.close_permissions();
                self.show_settings(cx);
                self.show_section(Section::Config, cx);
                self.edit_project(id, cx);
            }
            Action::Modes => c.open_modes(),
            Action::Close => c.close_permissions(),
            Action::Open(page) => c.change_permission_page(*page),
            Action::Submit(args) => {
                c.permission_menu = None;
                c.slash("permissions", args.clone());
            }
        }
    }

    pub(super) fn permission_key(&mut self, k: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(c) = self.active_session_mut() else {
            return false;
        };
        let Some(menu) = &c.permission_menu else {
            return false;
        };
        match k.key.as_str() {
            "escape" => c.close_permissions(),
            "enter" => {
                let index = menu.cursor;
                if let Some(row) = menu.rows(c, Locale::En).get(index) {
                    self.permission_action(index, &row.action, cx);
                }
            }
            "down" | "up" | "tab" => {
                let rows = menu.rows(c, Locale::En);
                let mut cursor = menu.cursor;
                for _ in 0..rows.len() {
                    cursor =
                        next_index(rows.len(), Some(cursor), k.key == "up" || k.modifiers.shift)
                            .unwrap();
                    if rows[cursor].action != Action::Disabled {
                        break;
                    }
                }
                let menu = c.permission_menu.as_mut().unwrap();
                menu.cursor = cursor;
                menu.scroll.scroll_to_item(cursor);
            }
            _ => return false,
        }
        true
    }
}
