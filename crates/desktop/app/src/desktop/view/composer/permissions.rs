use super::*;
use crate::desktop::permissions::{Action, Menu, Page, mode_label, profile_key};
use oven_app::{ApprovalMode, PermissionProfile};

impl Desktop {
    pub(super) fn mode_and_permissions(
        &self,
        c: &Session,
        compact: bool,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        let session = self.active;
        let open = c.permission_menu.is_some() || c.mode_cursor.is_some();
        let mode = mode_label(&c.frame.levels);
        let p = &c.frame.levels.permissions;
        let name = self.t(profile_key(p.settings.profile));
        let policy = self.t(if p.settings.approval == ApprovalMode::Never {
            Key::PermissionNever
        } else {
            Key::PermissionAsk
        });
        let mut hint = format!("{mode} · {name} · {policy}");
        if p.settings.allow_host_exception {
            hint.push_str(&format!(" · {}", self.t(Key::PermissionHost)));
        }
        if !p.web_origins.is_empty() {
            hint.push_str(&format!(" · HTTPS ×{}", p.web_origins.len()));
        }
        let elevated = matches!(
            p.settings.profile,
            PermissionProfile::FullAccess | PermissionProfile::Native
        ) || p.settings.allow_host_exception;
        let color = if elevated { t.bad } else { t.muted };
        let button = bar()
            .id("mode")
            .debug_selector(|| "mode".into())
            .aria_label(hint.clone())
            .aria_expanded(open)
            .when(!open, |b| b.tooltip(ui::hint(t, hint)))
            .h(px(ACTION_SIZE))
            .rounded_full()
            .text_size(px(ui::LABEL))
            .min_w(px(40.))
            .max_w(px(if compact { 136. } else { 222. }))
            .when_else(compact, |b| b.px_1(), |b| b.px_2())
            .gap_1()
            .text_color(rgb(color))
            .child(
                Icon::Shield
                    .draw(15.)
                    .flex_shrink_0()
                    .text_color(rgb(color)),
            )
            .when_else(
                compact && elevated,
                |b| b.child(name),
                |b| {
                    b.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(t.marquee(format!("{mode} · {name}"))),
                    )
                },
            )
            .when(!compact && !p.web_origins.is_empty(), |b| {
                b.child(format!("×{}", p.web_origins.len()))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, _, _, cx| {
                    if !open
                        && s.active == session
                        && let Some(c) = s.active_session_mut()
                    {
                        c.open_permissions();
                        s.refocus = true;
                        cx.notify();
                    }
                }),
            );
        self.picker_pill("mode").child(HoverMenu {
            button,
            open,
            theme: t,
            hover_group: Some("mode"),
        })
    }

    pub(super) fn permission_menu(
        &self,
        w: &Window,
        c: &Session,
        menu: &Menu,
        cx: &Context<Self>,
    ) -> ui::ScrollArea {
        let t = self.theme;
        let session = self.active;
        let mut rows = t.menu_surface(column());
        for (i, row) in menu.rows(c, self.lang).into_iter().enumerate() {
            let id = row.id;
            let enabled = row.action != Action::Disabled;
            let focused = menu.cursor == i && w.last_input_was_keyboard();
            let page = menu.page;
            let value = menu.value(&row, &c.frame, self.lang);
            let accessible = value
                .as_ref()
                .map_or_else(|| row.label.clone(), |v| format!("{} · {v}", row.label));
            let action = row.action;
            let nested = matches!(
                action,
                Action::Modes
                    | Action::Project
                    | Action::Open(Page::Access | Page::Approval | Page::Grants | Page::Info)
            );
            let mut label = column()
                .min_w_0()
                .flex_1()
                .child(div().min_w_0().child(row.label.clone()));
            if (page != Page::Access
                || id == "permission-workspace"
                    && c.frame.levels.permissions.settings.profile == PermissionProfile::Native)
                && let Some(ref hint) = row.description
            {
                label = label.child(t.muted(hint.clone()).line_height(px(17.)));
            }
            let item = t
                .menu_item(("permission-option", i), row.selected, focused)
                .debug_selector(move || {
                    if id == "permission-revoke-origin" {
                        format!("{id}-{i}")
                    } else {
                        id.into()
                    }
                })
                .aria_label(accessible)
                .when_some(row.description, |b, hint| {
                    b.aria_description(hint.clone())
                        .when(page == Page::Access, |b| b.tooltip(ui::hint(t, hint)))
                })
                .h_auto()
                .min_h(px(32.))
                .py_1()
                .gap_2()
                .when(row.danger, |b| b.text_color(rgb(t.bad)))
                .when(id == "permission-back", |b| b.child(Icon::Back.draw(14.)))
                .child(label)
                .when_some(value, |b, v| b.child(t.muted(v).max_w(px(172.)).truncate()))
                .child(if nested {
                    div().child(Icon::Forward.draw(14.))
                } else {
                    t.menu_check(row.selected)
                });
            let activate = cx.listener(move |s, _: &gpui::ClickEvent, _, cx| {
                if s.active == session
                    && let Some(c) = s.active_session()
                    && c.permission_menu.as_ref().is_some_and(|m| m.page == page)
                {
                    s.permission_action(i, &action, cx);
                    s.refocus = true;
                    cx.notify();
                }
            });
            let item = if enabled {
                item.on_click(activate)
            } else {
                item.cursor_default().when(
                    !row.selected && !matches!(id, "permission-warning" | "permission-current"),
                    |b| b.opacity(0.64),
                )
            };
            rows = rows.child(item);
        }
        if c.frame.levels.phase.is_active() {
            rows = rows.child(t.muted(self.t(Key::PermissionChanges)).px_2().py_1());
        }
        rows.id("permissions-list")
            .debug_selector(|| "permissions-menu".into())
            .w_full()
            .max_h(if menu.page == Page::Full {
                self.session_layout
                    .composer_bounds
                    .get()
                    .map_or(self.picker_height(w), |b| {
                        (b.top() - px(16.)).min(px(420.)).max(self.picker_height(w))
                    })
            } else {
                self.picker_height(w)
            })
            .scrollable_with(&menu.scroll)
    }
}
