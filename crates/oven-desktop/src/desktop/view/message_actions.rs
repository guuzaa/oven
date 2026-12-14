use super::*;

pub(super) fn editable(row: &Row) -> bool {
    row.message_index.is_some()
        && matches!(
            row.kind,
            RowKind::User | RowKind::Assistant | RowKind::Question(_) | RowKind::Reply
        )
}

impl Desktop {
    pub(super) fn message_popup(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (position, index) = self.message_menu?;
        let c = self.chats.get(&self.active?)?;
        let row = Activity::row(&c.frame, index);
        if row.is_none() && c.pending().is_none() {
            return None;
        }
        let mut menu = column().on_mouse_down_out(cx.listener(|s, _, _, cx| {
            s.message_menu = None;
            cx.notify();
        }));
        for (id, icon, label, action) in [
            ("copy-message", Icon::Copy, Key::Copy, Key::Copy),
            ("edit-message", Icon::New, Key::EditBranch, Key::Edit),
            ("branch-message", Icon::Fork, Key::Fork, Key::Fork),
        ] {
            if action != Key::Copy && (!row.is_some_and(editable) || !c.idle() || self.branching) {
                continue;
            }
            menu =
                menu.child(self.theme.nav(id, icon, self.t(label)).on_click(
                    cx.listener(move |s, _, w, cx| s.message_action(index, action, w, cx)),
                ));
        }
        Some(crate::ui::popup(position, menu, self.theme))
    }

    pub(super) fn message_editor(&self, w: &Window, cx: &Context<Self>) -> Option<Div> {
        let editor = self.editor.as_ref()?;
        let t = self.theme;
        let index = editor.index;
        let field = editor.field.clone();
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x00000055))
                .occlude()
                .p_6()
                .child(
                    column()
                        .w_full()
                        .max_w(px(620.))
                        .rounded_xl()
                        .shadow_lg()
                        .p_4()
                        .gap_3()
                        .bg(rgb(t.page))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(self.t(Key::EditBranch)),
                        )
                        .child(t.field(&field, w, cx))
                        .child(
                            bar()
                                .justify_end()
                                .child(
                                    t.button("cancel-edit", self.t(Key::CancelDelete), false)
                                        .on_click(cx.listener(|s, _, _, cx| {
                                            s.editor = None;
                                            s.refocus = true;
                                            cx.notify();
                                        })),
                                )
                                .child(t.button("save-edit", self.t(Key::Fork), true).on_click(
                                    cx.listener(move |s, _, _, cx| {
                                        let text = field.read(cx).text.clone();
                                        if !text.trim().is_empty() {
                                            s.branch(index, Some(text), cx);
                                        }
                                    }),
                                )),
                        ),
                ),
        )
    }
}
