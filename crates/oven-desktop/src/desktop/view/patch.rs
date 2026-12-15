use super::*;
impl Desktop {
    pub(super) fn patch_button(&self, label: &'static str, cx: &Context<Self>) -> Stateful<Div> {
        let id = self.active.unwrap();
        self.theme
            .button("git-diff", label, false)
            .on_click(cx.listener(move |s, _, _, cx| {
                s.load_patch(id, cx);
            }))
    }

    pub(super) fn patch_panel(&self, c: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let style = TranscriptContext {
            chat: self.active.unwrap(),
            panel: Panel::Patch,
            lang: self.lang,
            theme: t,
        };
        let mut head = bar()
            .child(self.panel_button("session-diff", self.t(Key::Changes), Panel::Files, cx))
            .child(div().flex_1());
        if c.patch.result.is_some() {
            head = head.child(self.patch_button(self.t(Key::Reload), cx));
        }
        if let Some(Ok(chunks)) = &c.patch.result
            && !chunks.is_empty()
        {
            head = head.child(
                self.action("copy-patch", self.t(Key::Copy), false, cx, |c, cx| {
                    if let Some(Ok(chunks)) = &c.patch.result {
                        cx.write_to_clipboard(ClipboardItem::new_string(chunks.concat()));
                    }
                }),
            );
        }
        let panel = column()
            .flex_1()
            .px_5()
            .py_3()
            .gap_2()
            .child(head)
            .child(t.muted(self.t(Key::GitScope)));
        match &c.patch.result {
            None => panel.child(t.muted(self.t(Key::GitLoading))),
            Some(Err(error)) => panel.child(
                div()
                    .id("patch-error")
                    .overflow_y_scroll()
                    .text_color(rgb(t.bad))
                    .child(error.to_string()),
            ),
            Some(Ok(chunks)) if chunks.is_empty() => panel.child(t.muted(self.t(Key::NoChanges))),
            Some(Ok(_)) => {
                let view = cx.weak_entity();
                panel.child(
                    list(c.patch.list.clone(), move |i, _, cx| {
                        if let Some(entity) = view.upgrade()
                            && let Some(chat) = entity.read(cx).chats.get(&style.chat)
                            && let Some(Ok(chunks)) = &chat.patch.result
                            && let Some(chunk) = chunks.get(i)
                        {
                            let text = chunk.strip_suffix('\n').unwrap_or(chunk);
                            return chat.patch.reading.text(
                                (i, 0),
                                text.to_owned(),
                                transcript::diff(text, t),
                                (style, true),
                                div().w_full(),
                                view.clone(),
                            );
                        }
                        div().into_any_element()
                    })
                    .flex_1()
                    .w_full(),
                )
            }
        }
    }
}
