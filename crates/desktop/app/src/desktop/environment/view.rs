use super::{Choice, Desktop, Environment, Key, Review, SandboxStatus, Source, Target};
use crate::ui::{self, bar, column};
use gpui::{Context, Div, FontWeight, Role, Window, div, prelude::*, px, rgb};
use std::rc::Rc;

impl Choice {
    fn control(self) -> (&'static str, Key) {
        match self {
            Self::Cancel => ("project-cancel", Key::PermissionCancel),
            Self::ReadOnly => ("project-read-only", Key::PermissionRead),
            Self::Sandbox => ("project-sandbox", Key::ProjectSandbox),
            Self::Limited => ("project-limited", Key::ProjectLimited),
            Self::Native => ("project-native", Key::ProjectNative),
            Self::ConfirmNative => ("project-confirm-native", Key::TrustDirectory),
            Self::Forget => ("project-forget", Key::ForgetEnvironment),
        }
    }
}

impl Desktop {
    pub(in crate::desktop) fn project_dialog(
        &self,
        review: &Review,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        let lang = self.lang;
        let (path, title, explanation) = match &review.source {
            Source::Temporary(guard, reason) => (
                oven_app::trust::display_root(guard),
                Key::ProjectTemporary,
                *reason,
            ),
            Source::Verified(project) if review.confirming => {
                (project.display_path(), Key::ProjectTrust, Key::ProjectRisk)
            }
            Source::Verified(project) => (
                project.display_path(),
                Key::ProjectEnvironment,
                match review.sandbox {
                    SandboxStatus::Unsupported => Key::ProjectUnsupported,
                    SandboxStatus::Failed => Key::ProjectProbeFailed,
                    SandboxStatus::Unchecked => Key::PermissionProbePending,
                    SandboxStatus::Ready => Key::ProjectHint,
                },
            ),
        };
        let text = |key| {
            div()
                .text_size(px(ui::LABEL))
                .line_height(px(18.))
                .text_color(rgb(t.muted))
                .child(lang.get(key))
        };
        let mut body = column()
            .id("project-options")
            .min_h_0()
            .overflow_y_scroll()
            .gap_2()
            .child(text(explanation))
            .when(matches!(review.source, Source::Temporary(..)), |body| {
                body.child(text(Key::ProjectOnce))
            });
        let mut actions = bar().flex_shrink_0().justify_end();
        for &choice in review.choices() {
            let (id, label) = choice.control();
            let label = lang.get(label);
            let active = review.focus == choice;
            let token = review.token.clone();
            let clicked = cx.listener(move |s, _, _, cx| {
                if s.project_review
                    .as_ref()
                    .is_some_and(|r| Rc::ptr_eq(&r.token, &token))
                {
                    s.choose_project(choice, cx);
                }
            });
            let (value, hint) = match choice {
                Choice::ReadOnly => (Environment::ReadOnly, Key::ProjectReadHint),
                Choice::Native => (Environment::Native, Key::ProjectNativeHint),
                Choice::Sandbox => (Environment::Sandbox, Key::ProjectSandboxHint),
                Choice::Limited => (Environment::Limited, Key::ProjectLimitedHint),
                _ => {
                    actions = actions.child(
                        t.button(id, label, false)
                            .debug_selector(move || id.into())
                            .when(active, |b| b.bg(rgb(t.selected)))
                            .when(choice == Choice::Forget, |b| b.text_color(rgb(t.bad)))
                            .on_click(clicked),
                    );
                    continue;
                }
            };
            let saved = review.saved == Some(value);
            body = body.child(
                bar()
                    .id(id)
                    .debug_selector(move || id.into())
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .gap_3()
                    .rounded(px(ui::RADIUS))
                    .border_1()
                    .border_color(rgb(if active { t.focus } else { t.line }))
                    .when(active, |row| row.bg(rgb(t.selected)))
                    .hover(move |row| row.bg(rgb(t.hover)))
                    .role(Role::Button)
                    .aria_label(label)
                    .aria_description(lang.get(hint))
                    .aria_selected(saved)
                    .cursor_pointer()
                    .child(
                        div()
                            .w(px(104.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(label),
                    )
                    .child(div().flex_1().min_w_0().child(text(hint)))
                    .when(saved, |row| row.child(text(Key::ProjectSaved)))
                    .on_click(clicked),
            );
        }
        ui::overlay().child(
            t.modal_surface()
                .debug_selector(|| "project-environment".into())
                .p_5()
                .gap_3()
                .max_w(px(570.))
                .max_h(w.viewport_size().height - px(104.))
                .child(
                    div()
                        .text_size(px(18.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(lang.get(title)),
                )
                .child(
                    div()
                        .id("project-path")
                        .debug_selector(|| "project-path".into())
                        .bg(rgb(t.faint))
                        .rounded(px(ui::RADIUS))
                        .px_3()
                        .py_2()
                        .flex_shrink_0()
                        .max_h(px(78.))
                        .overflow_y_scroll()
                        .whitespace_normal()
                        .child(path),
                )
                .child(body)
                .when(matches!(review.target, Target::Settings(..)), |panel| {
                    panel.child(text(Key::ProjectApply))
                })
                .child(actions),
        )
    }
}
