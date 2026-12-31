use super::*;
use crate::desktop::preferences::shortcuts::{Change, Editor, group, label};
use crate::i18n::error::diagnostic;
use oven_app::keybindings::{Client, Keymap as UserMap, KeymapError, Shortcut as S};

fn summary(map: &UserMap, id: S, lang: Locale) -> String {
    if map.keys(id).is_empty() {
        return lang.get(Key::ShortcutNone).into();
    }
    map.keys(id)
        .iter()
        .map(|k| k.label())
        .collect::<Vec<_>>()
        .join(" / ")
}

impl Desktop {
    pub(super) fn shortcut_settings(&self, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let Some(e) = &self.preferences.shortcuts else {
            return div();
        };
        let client = e.map.client;
        let mut header = t.segmented();
        for (target, text) in [
            (Client::Desktop, self.t(Key::ShortcutDesktop)),
            (Client::Tui, "TUI"),
        ] {
            header = header.child(
                t.segment(target.table(), text, client == target)
                    .debug_selector(move || format!("shortcuts-{}", target.table()))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if client != target {
                            s.open_shortcuts(target, cx)
                        }
                    })),
            );
        }
        let mut panel = column().flex_1().py_4().gap_3().child(bar().child(header));
        if let Some(error) = &e.error {
            return panel.child(self.shortcut_error(e, error, cx));
        }
        if client == Client::Tui {
            panel = panel.child(t.muted(self.t(Key::ShortcutTui)));
        }
        panel = panel.child(
            bar()
                .gap_1()
                .child(div().flex_1().min_w_0().child(t.field(&e.search, w, cx)))
                .child(
                    self.button("find-key", Key::ShortcutFind, false)
                        .on_click(cx.listener(|s, _, w, cx| s.record_shortcut(None, w, cx))),
                )
                .child(
                    self.button("modified-keys", Key::ShortcutModified, false)
                        .aria_selected(e.modified)
                        .when(e.modified, |b| b.bg(rgb(t.selected)))
                        .on_click(cx.listener(|s, _, _, cx| {
                            if let Some(e) = &mut s.preferences.shortcuts {
                                e.modified = !e.modified;
                                e.selected = None;
                                e.scroll.scroll_to_item(0);
                                cx.notify();
                            }
                        })),
                ),
        );
        let rows = e.rows(self.lang, cx);
        let list = column()
            .id("shortcut-list")
            .flex_1()
            .scrollable_with(&e.scroll)
            .children(
                rows.is_empty()
                    .then(|| t.muted(self.t(Key::NoMatch)).py_3()),
            )
            .children(rows.iter().enumerate().map(|(i, &id)| {
                let row = self.shortcut_row(e, id, cx);
                if i == 0 || group(rows[i - 1]) != group(id) {
                    column()
                        .flex_shrink_0()
                        .child(self.group_title(group(id)).mt_3().mb_1())
                        .child(row)
                } else {
                    row
                }
            }))
            .child(t.muted(self.t(Key::ShortcutReserved)).py_3());
        panel.child(list).child(
            bar()
                .gap_1()
                .flex_wrap()
                .child(
                    t.muted(format!(
                        "{} / {}",
                        rows.len(),
                        S::for_client(client).count()
                    ))
                    .flex_1(),
                )
                .children(
                    (!e.dialog_open() && e.status == Some(Key::ShortcutSaved))
                        .then(|| t.muted(self.t(Key::ShortcutSaved))),
                )
                .children(e.undo.is_some().then(|| {
                    self.button("undo-keys", Key::MenuUndo, false)
                        .on_click(cx.listener(|s, _, _, cx| s.undo_shortcuts(cx)))
                }))
                .child(
                    self.button("reload-keys", Key::Reload, false)
                        .on_click(cx.listener(move |s, _, _, cx| s.open_shortcuts(client, cx))),
                )
                .children((e.map != e.defaults).then(|| {
                    self.button("reset-keys", Key::ShortcutAll, false).on_click(
                        cx.listener(|s, _, _, cx| s.edit_shortcuts(cx, |e| e.reset(None))),
                    )
                })),
        )
    }

    fn shortcut_error(&self, e: &Editor, error: &KeymapError, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let client = e.map.client;
        let mut panel = column().gap_2();

        panel =
            panel.child(self.inline_error(&diagnostic(Key::ShortcutLoad, error.to_string()), cx));
        if let Some(status) = e.status {
            panel = panel.child(t.muted(self.t(status)));
        }
        if e.busy {
            return panel.child(t.muted(self.t(Key::SavingFile)));
        }
        if e.recovery {
            return panel.child(self.t(Key::ShortcutRecover)).child(
                bar()
                    .child(
                        self.button("cancel-recovery", Key::CancelDelete, false)
                            .on_click(
                                cx.listener(|s, _, _, cx| s.edit_shortcuts(cx, Editor::cancel)),
                            ),
                    )
                    .child(
                        self.button("confirm-recovery", Key::ShortcutBackup, true)
                            .on_click(cx.listener(|s, _, _, cx| s.recover_shortcuts(cx))),
                    ),
            );
        }
        panel.child(
            bar()
                .child(
                    self.button("reload-keys", Key::Reload, false)
                        .on_click(cx.listener(move |s, _, _, cx| s.open_shortcuts(client, cx))),
                )
                .children(error.can_recover().then(|| {
                    self.button("recover-keys", Key::ShortcutBackup, false)
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.edit_shortcuts(cx, |editor| editor.recovery = true)
                        }))
                })),
        )
    }

    fn shortcut_row(&self, e: &Editor, id: S, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let name = label(id, self.lang);
        let changed = e.map.keys(id) != e.defaults.keys(id);
        let active = e.target.is_some_and(|(target, _)| target == id)
            || e.selected == Some(id)
            || e.change.as_ref().is_some_and(|c| c.action == Some(id));
        let mut row = bar()
            .gap_1()
            .flex_wrap()
            .py_2()
            .px_1()
            .border_b_1()
            .border_color(rgb(t.line).opacity(0.6))
            .when(active, |row| row.bg(rgb(t.selected)))
            .child(
                column()
                    .min_w(px(130.))
                    .flex_1()
                    .child(div().text_size(px(14.)).child(name))
                    .children(changed.then(|| {
                        t.muted(format!(
                            "{} · {}",
                            self.t(Key::ShortcutDefault),
                            summary(&e.defaults, id, self.lang)
                        ))
                    })),
            );
        for (slot, key) in e.map.keys(id).iter().enumerate() {
            let index = (slot * S::ALL.len()) + id as usize;
            row = row.child(
                bar()
                    .gap_1()
                    .child(
                        t.button(("bind", index), key.label(), false)
                            .debug_selector(move || format!("bind-{}-{slot}", id.id()))
                            .border_1()
                            .border_color(rgb(t.line))
                            .bg(rgb(t.faint))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.record_shortcut(Some((id, slot)), w, cx)
                            })),
                    )
                    .child(
                        self.icon_button(
                            ("unbind", index),
                            Key::ShortcutRemove,
                            Icon::Close.draw(13.),
                        )
                        .w(px(22.))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.edit_shortcuts(cx, |e| e.remove(id, slot))
                        })),
                    ),
            );
        }
        let count = e.map.keys(id).len();
        row.when(count == 0, |r| r.child(t.muted(self.t(Key::ShortcutNone))))
            .child(
                self.icon_button(
                    ("add-binding", id as usize),
                    Key::ShortcutAdd,
                    Icon::Plus.draw(16.),
                )
                .debug_selector(move || format!("add-{}", id.id()))
                .w(px(26.))
                .on_click(
                    cx.listener(move |s, _, w, cx| s.record_shortcut(Some((id, count)), w, cx)),
                ),
            )
            .children(changed.then(|| {
                self.icon_button(
                    ("reset-binding", id as usize),
                    Key::ShortcutReset,
                    Icon::Refresh.draw(14.),
                )
                .w(px(26.))
                .on_click(
                    cx.listener(move |s, _, _, cx| s.edit_shortcuts(cx, |e| e.reset(Some(id)))),
                )
            }))
    }

    fn shortcut_preview(&self, e: &Editor, change: &Change) -> Div {
        let t = self.theme;
        let modified =
            S::for_client(e.map.client).filter(|&id| e.map.keys(id) != change.next.keys(id));
        let Some(action) = change.action else {
            return div().child(format!(
                "{} ({})",
                self.t(Key::ShortcutResetConfirm),
                modified.count()
            ));
        };
        let mut preview = column()
            .gap_2()
            .p_3()
            .rounded(px(ui::RADIUS))
            .bg(rgb(t.faint));
        for id in std::iter::once(action).chain(modified.filter(|&id| id != action)) {
            if id != action {
                preview = preview.child(t.muted(label(id, self.lang)));
            }
            preview = preview.child(div().child(format!(
                "{}  →  {}",
                summary(&e.map, id, self.lang),
                summary(&change.next, id, self.lang)
            )));
        }
        preview
    }

    pub(super) fn shortcut_change(&self, e: &Editor, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let mut body = column().gap_3().p_4();
        let mut buttons = bar().flex_wrap().justify_end();
        if let Some(id) = e
            .target
            .map(|(id, _)| id)
            .or_else(|| e.change.as_ref()?.action)
        {
            body = body.child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child(label(id, self.lang)),
            );
        }
        if let Some(change) = &e.change {
            body = body.child(self.shortcut_preview(e, change));
            if let Some(other) = change.conflict {
                body = body.child(
                    t.muted(format!(
                        "{} · {}",
                        self.t(Key::ShortcutTaken),
                        label(other, self.lang)
                    ))
                    .text_color(rgb(t.bad)),
                );
            }
            if let Some(target) = e.target {
                buttons = buttons.child(
                    self.button("record-again", Key::ShortcutAgain, false)
                        .on_click(
                            cx.listener(move |s, _, w, cx| s.record_shortcut(Some(target), w, cx)),
                        ),
                );
            }
            if change.link {
                body = body.child(
                    bar().child(
                        self.button("link-enter", Key::ShortcutAlso, false)
                            .on_click(
                                cx.listener(|s, _, _, cx| s.edit_shortcuts(cx, Editor::link_enter)),
                            ),
                    ),
                );
            }
        } else {
            body = body.child(
                bar()
                    .justify_center()
                    .py_4()
                    .px_3()
                    .rounded(px(ui::RADIUS))
                    .bg(rgb(t.faint))
                    .border_1()
                    .border_color(rgb(t.focus))
                    .child(self.t(Key::ShortcutRecord)),
            );
        }
        if let Some(status) = e.status {
            let status = if status == Key::ConfigChanged {
                Key::ShortcutReloadWarning
            } else {
                status
            };
            body = body.child(t.muted(self.t(status)).text_color(rgb(t.bad)));
        }
        buttons = buttons.child(
            self.button("cancel-key", Key::CancelDelete, false)
                .on_click(cx.listener(|s, _, _, cx| s.dismiss_settings_dialog(cx))),
        );
        if e.busy {
            buttons = bar().justify_end().child(t.muted(self.t(Key::SavingFile)));
        } else if e.status == Some(Key::ConfigChanged) {
            let client = e.map.client;
            buttons = buttons.child(
                self.button("reload-keys-dialog", Key::Reload, true)
                    .on_click(cx.listener(move |s, _, _, cx| s.open_shortcuts(client, cx))),
            );
        } else if let Some(change) = &e.change {
            if change.swap.is_some() {
                buttons = buttons.child(
                    self.button("swap-key", Key::ShortcutSwap, false)
                        .on_click(cx.listener(|s, _, _, cx| s.save_shortcuts(true, cx))),
                );
            }
            buttons = buttons.child(
                t.button(
                    "save-key",
                    self.lang.choose(
                        change.conflict.is_some(),
                        Key::ShortcutReplace,
                        Key::NoteSave,
                    ),
                    true,
                )
                .on_click(cx.listener(|s, _, _, cx| s.save_shortcuts(false, cx))),
            );
        }
        column()
            .child(
                ui::named(div(), "shortcut-dialog-body")
                    .min_h_0()
                    .scrollable()
                    .child(body),
            )
            .child(buttons.px_4().pb_4())
    }
}
