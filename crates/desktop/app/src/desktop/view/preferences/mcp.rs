use super::*;
use crate::desktop::preferences::{extensions::Extensions, mcp::Form};

impl Desktop {
    pub(super) fn mcp_editor(&self, ext: &Extensions, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        if ext.busy {
            return column().p_4().child(t.muted(self.t(Key::Running)));
        }
        let body = if let Some(form) = &ext.server {
            self.server_form(ext, form, w, cx)
        } else {
            column()
                .gap_3()
                .child(t.muted(self.t(Key::McpHint)))
                .child(t.field(&ext.fields[0], w, cx).min_h(px(128.)))
        };
        column()
            .child(
                div()
                    .id("mcp-scroll")
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body.p_6()),
            )
            .when_some(ext.status, |d, key| {
                let key = if key == Key::ConfigChanged {
                    Key::McpReloadWarning
                } else {
                    key
                };
                d.child(t.muted(self.t(key)).px_6().text_color(rgb(t.bad)))
            })
            .child(
                self.extension_actions(cx)
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(rgb(t.line))
                    .px_6()
                    .py_3(),
            )
    }

    fn server_form(&self, ext: &Extensions, form: &Form, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let field = |key, index: usize| {
            ui::labeled_field(t.muted(self.t(key)), t.field(&ext.fields[index], w, cx))
        };
        let mut transport = bar().gap_1().p_1().rounded(px(ui::RADIUS)).bg(rgb(t.faint));
        for (remote, label, icon) in [
            (false, Key::McpLocal, Icon::Monitor),
            (true, Key::McpRemote, Icon::Language),
        ] {
            let selected = remote == form.remote;
            transport = transport.child(
                t.control(("mcp-type", remote as usize))
                    .debug_selector(move || if remote { "mcp-remote" } else { "mcp-local" }.into())
                    .flex_1()
                    .aria_label(self.t(label))
                    .aria_selected(selected)
                    .when(selected, |b| b.bg(rgb(t.page)).shadow_sm())
                    .child(icon.draw(16.))
                    .child(self.t(label))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(ext) = s.preferences.extension.as_mut()
                            && let Some(form) = &mut ext.server
                        {
                            form.remote = remote;
                            ext.status = None;
                            s.refocus = true;
                            cx.notify();
                        }
                    })),
            );
        }
        let mut body = column().gap_3().child(transport);
        for &(index, key) in form.fields() {
            body = body.child(field(key, index));
        }
        body.child(t.muted(self.t(Key::McpAdvancedHint)))
    }

    fn cancel_server_removal(&mut self, cx: &mut Context<Self>) {
        if let Some(ext) = &mut self.preferences.extension {
            ext.removing = None;
            cx.notify();
        }
    }

    pub(super) fn server_list(&self, ext: &Extensions, buttons: Div, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let mut list = column().gap_3().child(
            buttons.child(div().flex_1()).child(
                t.button("add-server", self.t(Key::McpAdd), true)
                    .child(Icon::Plus.draw(15.).text_color(rgb(t.page)))
                    .on_click(cx.listener(|s, _, _, cx| s.edit_server(None, cx))),
            ),
        );
        if ext.catalog.servers.is_empty() {
            return list.child(
                column()
                    .items_center()
                    .py_6()
                    .gap_2()
                    .rounded(px(ui::RADIUS))
                    .border_1()
                    .border_color(rgb(t.line))
                    .child(Icon::Server.draw(24.))
                    .child(t.muted(self.t(Key::McpEmpty))),
            );
        }
        for (i, server) in ext.catalog.servers.iter().enumerate() {
            let remote = server.remote();
            let source = if server.workspace.is_some() {
                Key::McpWorkspace
            } else {
                Key::UserConfig
            };
            let kind = if remote {
                Key::McpRemote
            } else {
                Key::McpLocal
            };
            let mut row = bar()
                .id(("mcp-row", i))
                .gap_3()
                .pb_3()
                .border_b_1()
                .border_color(rgb(t.line))
                .child(
                    if remote {
                        Icon::Language
                    } else {
                        Icon::Monitor
                    }
                    .draw(18.),
                )
                .child(
                    column()
                        .flex_1()
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .truncate()
                                .child(t.marquee(server.name.clone())),
                        )
                        .child(
                            t.muted_marquee(format!("{} · {}", self.t(kind), self.t(source)))
                                .text_size(px(ui::LABEL))
                                .truncate(),
                        ),
                );
            if let Some(file) = server.workspace.clone() {
                row = row.child(
                    t.button(("workspace-mcp", i), self.t(Key::Edit), false)
                        .tooltip(ui::hint(t, oven_host::display_path(&file)))
                        .on_click(move |_, _, cx| cx.open_with_system(&file)),
                );
            } else if ext.removing == Some(i) {
                row = row
                    .child(
                        t.button(("cancel-remove", i), self.t(Key::CancelDelete), false)
                            .on_click(cx.listener(|s, _, _, cx| s.cancel_server_removal(cx))),
                    )
                    .child(
                        t.button(("confirm-remove", i), self.t(Key::McpConfirm), false)
                            .text_color(rgb(t.bad))
                            .on_click(cx.listener(move |s, _, _, cx| s.remove_server(i, cx))),
                    );
            } else {
                row = row
                    .child(
                        t.button(("edit-server", i), self.t(Key::Edit), false)
                            .on_click(cx.listener(move |s, _, _, cx| s.edit_server(Some(i), cx))),
                    )
                    .child(
                        t.icon_button(
                            ("remove-server", i),
                            self.t(Key::McpRemove),
                            Icon::Trash.draw(16.),
                        )
                        .w(px(34.))
                        .on_click(cx.listener(move |s, _, _, cx| s.remove_server(i, cx))),
                    );
            }
            list = list.child(row);
        }
        list
    }
}
