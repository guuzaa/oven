use super::*;
use oven_app::{
    ApprovalMode,
    config::{PermissionConfig, SandboxPolicy, StartupProfile},
};

#[derive(Clone, Copy)]
enum OptionChange {
    Profile(StartupProfile),
    Approval(ApprovalMode),
    Sandbox(bool),
    Full(bool),
    Host(Option<bool>),
}

impl Desktop {
    fn edit_permission_defaults(&mut self, change: OptionChange, cx: &mut Context<Self>) {
        let prefs = &mut self.preferences;
        if prefs.busy {
            return;
        }
        let Some(form) = &mut prefs.config else {
            return;
        };
        match change {
            OptionChange::Profile(profile) => form.permissions.profile = Some(profile),
            OptionChange::Approval(mode) => form.permissions.approval = Some(mode),
            OptionChange::Sandbox(value) => {
                form.permissions.sandbox = Some(if value {
                    SandboxPolicy::On
                } else {
                    SandboxPolicy::Off
                });
            }
            OptionChange::Full(value) => form.permissions.allow_full_access = Some(value),
            OptionChange::Host(value) => form.permissions.allow_host_exception = value,
        }
        if prefs.status == Some(Key::ConfigSaved) {
            prefs.status = None;
        }
        cx.notify();
    }

    pub(super) fn project_environment_settings(&self, cx: &Context<Self>) -> Option<Div> {
        let id = self.active?;
        let session = self.active_session()?;
        let current = crate::desktop::permissions::effective_key(&session.frame.levels.permissions);
        let mut row = bar().px(px(ROW_INSET)).py_3().gap_2().child(
            column()
                .flex_1()
                .min_w_0()
                .child(self.t(Key::ProjectEnvironment))
                .child(self.theme.muted(format!(
                    "{} · {}",
                    self.t(Key::ProjectCurrent),
                    self.t(current)
                ))),
        );
        if !session.read_only() {
            row = row.child(
                self.config_button(
                    "edit-project-environment",
                    self.theme.button(
                        "edit-project-environment",
                        self.t(Key::ProjectReview),
                        false,
                    ),
                    cx,
                )
                .on_click(cx.listener(move |s, _, _, cx| s.edit_project(id, cx))),
            );
        }
        let mut group = column().gap_2().child(self.settings_card([row]));
        if let Some((target, status)) = self.preferences.project_status
            && id == target
        {
            let color = if status == Key::ProjectReopen {
                self.theme.good
            } else {
                self.theme.bad
            };
            group = group.child(self.settings_hint(status).text_color(rgb(color)));
        }
        Some(group)
    }

    pub(super) fn permission_defaults(&self, policy: PermissionConfig, cx: &Context<Self>) -> Div {
        use OptionChange::*;
        let t = self.theme;
        let read_only = policy.profile == Some(StartupProfile::ReadOnly);
        let never = policy.approval == Some(ApprovalMode::Never);
        let option = |id: &'static str, label, selected, change| {
            self.config_button(id, t.segment(id, self.t(label), selected), cx)
                .on_click(cx.listener(move |s, _, _, cx| {
                    if !selected {
                        s.edit_permission_defaults(change, cx);
                    }
                }))
        };
        let row = |label, buttons: Div| {
            bar()
                .px(px(ROW_INSET))
                .py_3()
                .gap_2()
                .child(div().flex_1().child(self.t(label)))
                .child(buttons)
        };
        let toggle = |id: &'static str, title, hint, checked: bool, change| {
            self.config_button(
                id,
                bar()
                    .id(id)
                    .px(px(ROW_INSET))
                    .py_3()
                    .gap_3()
                    .cursor_pointer()
                    .role(Role::Switch)
                    .aria_label(self.t(title))
                    .aria_toggled(checked.into())
                    .aria_description(self.t(hint))
                    .child(
                        column()
                            .min_w_0()
                            .flex_1()
                            .child(self.t(title))
                            .child(self.settings_hint(hint)),
                    )
                    .child(self.preference_switch(checked)),
                cx,
            )
            .on_click(cx.listener(move |s, _, _, cx| s.edit_permission_defaults(change, cx)))
        };
        let full = policy.allow_full_access == Some(true);
        let host =
            |id, label, value| option(id, label, policy.allow_host_exception == value, Host(value));
        let sandbox = policy.sandbox == Some(SandboxPolicy::On);
        column()
            .mt_4()
            .gap_2()
            .flex_shrink_0()
            .child(self.group_title(Key::PermissionDefaults))
            .child(self.settings_hint(Key::PermissionDefaultHint))
            .child(
                self.settings_card([
                    row(
                        Key::PermissionProfile,
                        t.segmented()
                            .child(option(
                                "default-read-only",
                                Key::PermissionRead,
                                read_only,
                                Profile(StartupProfile::ReadOnly),
                            ))
                            .child(option(
                                "default-workspace",
                                Key::PermissionFollow,
                                !read_only,
                                Profile(StartupProfile::Workspace),
                            )),
                    ),
                    row(
                        Key::PermissionApproval,
                        t.segmented()
                            .child(option(
                                "default-on-request",
                                Key::PermissionAsk,
                                !never,
                                Approval(ApprovalMode::OnRequest),
                            ))
                            .child(option(
                                "default-never",
                                Key::PermissionNever,
                                never,
                                Approval(ApprovalMode::Never),
                            )),
                    ),
                ]),
            )
            .child(self.settings_hint(if read_only {
                Key::PermissionReadHint
            } else if never {
                Key::PermissionNeverHint
            } else {
                Key::PermissionFollowHint
            }))
            .child(
                self.settings_card([
                    toggle(
                        "default-sandbox",
                        Key::PermissionSandbox,
                        Key::PermissionSandboxHint,
                        sandbox,
                        Sandbox(!sandbox),
                    ),
                    column()
                        .id("default-host-requests")
                        .px(px(ROW_INSET))
                        .py_3()
                        .gap_2()
                        .child(self.t(Key::PermissionHost))
                        .child(
                            bar().child(
                                t.segmented()
                                    .child(host(
                                        "default-host-off",
                                        Key::PermissionHostDeny,
                                        Some(false),
                                    ))
                                    .child(host(
                                        "default-host-limited",
                                        Key::PermissionHostLimited,
                                        None,
                                    ))
                                    .child(host(
                                        "default-host-once",
                                        Key::PermissionHostBoth,
                                        Some(true),
                                    )),
                            ),
                        )
                        .child(self.settings_hint(Key::PermissionHostDefaults)),
                    toggle(
                        "default-full-access",
                        Key::PermissionFullOpt,
                        Key::PermissionFullOptHint,
                        full,
                        Full(!full),
                    ),
                ]),
            )
    }
}
