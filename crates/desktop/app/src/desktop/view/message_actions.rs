use super::*;

impl Desktop {
    pub(super) fn rename_editor(&self, w: &Window, cx: &Context<Self>) -> Option<Div> {
        let editor = self.editor.as_ref()?;
        let t = self.theme;
        let field = editor.field.clone();
        Some(
            ui::overlay().child(ui::modal_backdrop()).child(
                t.modal_surface()
                    .max_w(px(620.))
                    .p_4()
                    .gap_3()
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(px(16.))
                            .child(self.t(Key::RenameSession)),
                    )
                    .child(t.muted(self.t(Key::RenameHint)))
                    .child(t.field(&field, w, cx))
                    .child(
                        bar()
                            .justify_end()
                            .child(
                                t.button("cancel-edit", self.t(Key::CancelDelete), false)
                                    .on_click(cx.listener(|s, _, _, cx| s.close_editor(cx))),
                            )
                            .child(
                                t.button("save-edit", self.t(Key::NoteSave), true)
                                    .on_click(cx.listener(|s, _, _, cx| s.save_editor(cx))),
                            ),
                    ),
            ),
        )
    }
}
