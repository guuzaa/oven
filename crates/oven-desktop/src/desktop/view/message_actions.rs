use super::*;

impl Desktop {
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
                        .child(t.muted(self.t(Key::BranchHint)))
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
                                .child(
                                    t.button("save-edit", self.t(Key::CreateBranch), true)
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            let text = field.read(cx).text.clone();
                                            if !text.trim().is_empty() {
                                                s.branch(index, Some(text), cx);
                                            }
                                        })),
                                ),
                        ),
                ),
        )
    }
}
