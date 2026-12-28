use super::*;
use oven_app::{
    ApprovalMode,
    config::{PermissionConfig, StartupProfile},
};

#[derive(Clone, Copy)]
enum OptionChange {
    Profile(StartupProfile),
    Approval(ApprovalMode),
    Full(bool),
    Host(bool),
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
            OptionChange::Full(value) => form.permissions.allow_full_access = Some(value),
            OptionChange::Host(value) => form.permissions.allow_host_exception = Some(value),
        }
        if prefs.status == Some(Key::ConfigSaved) {
            prefs.status = None;
        }
        cx.notify();
    }

    pub(super) fn permission_defaults(&self, policy: PermissionConfig, cx: &Context<Self>) -> Div {
        use OptionChange::*;
        let t = self.theme;
        let read_only = policy.profile == Some(StartupProfile::ReadOnly);
        let never = policy.approval == Some(ApprovalMode::Never);
        let option = |id: &'static str, label, selected, change| {
            t.segment(id, self.t(label), selected)
                .debug_selector(move || id.into())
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
            bar()
                .id(id)
                .debug_selector(move || id.into())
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
                .child(self.preference_switch(checked))
                .on_click(cx.listener(move |s, _, _, cx| s.edit_permission_defaults(change, cx)))
        };
        let full = policy.allow_full_access == Some(true);
        let host = policy.allow_host_exception == Some(true);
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
                                Key::PermissionWorkspace,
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
                Key::PermissionWorkspaceHint
            }))
            .child(self.settings_card([
                toggle(
                    "default-host-once",
                    Key::PermissionHost,
                    Key::PermissionHostHint,
                    host,
                    Host(!host),
                ),
                toggle(
                    "default-full-access",
                    Key::PermissionFullOpt,
                    Key::PermissionFullOptHint,
                    full,
                    Full(!full),
                ),
            ]))
    }
}
