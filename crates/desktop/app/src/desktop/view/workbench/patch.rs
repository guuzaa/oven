use super::*;
impl Desktop {
    pub(in crate::desktop::view) fn patch_button(
        &self,
        label: &'static str,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let id = self.active.unwrap();
        self.theme
            .button("git-diff", label, false)
            .on_click(cx.listener(move |s, _, w, cx| {
                if s.active != Some(id) {
                    return;
                }
                if s.sessions[&id].panel() == Panel::Session
                    && s.sessions[&id].dock.active != Some(Tool::Patch)
                {
                    s.select_tool(Some(Tool::Patch), w, cx);
                } else {
                    s.load_patch(id, cx);
                }
            }))
    }

    pub(in crate::desktop::view) fn patch_panel(&self, c: &Session, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let style = TranscriptContext {
            session: self.active.unwrap(),
            panel: Panel::Patch,
            lang: self.lang,
            theme: t,
        };
        let mut head = bar()
            .child(
                self.theme
                    .button("session-diff", self.t(Key::Changes), false)
                    .on_click(cx.listener(|s, _, w, cx| {
                        if s.sessions[&s.active.unwrap()].panel() == Panel::Session {
                            s.select_tool(Some(Tool::Changes), w, cx)
                        } else {
                            s.open_panel(Panel::Files, cx)
                        }
                    })),
            )
            .child(div().flex_1());
        if c.patch.result.is_some() {
            head = head.child(self.patch_button(self.t(Key::Reload), cx));
        }
        if let Some(Ok(chunks)) = &c.patch.result
            && !chunks.is_empty()
        {
            head = head.child(t.button("copy-patch", self.t(Key::Copy), false).on_click(
                cx.listener(move |s, _, _, cx| {
                    if let Some(Ok(chunks)) = style.current(s).and_then(|c| c.patch.result.as_ref())
                    {
                        let text = chunks.concat();
                        s.copy_text(text, cx);
                    }
                }),
            ));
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
            Some(Err(error)) => {
                panel.child(ui::panel_error("patch-error", self.inline_error(error, cx)))
            }
            Some(Ok(chunks)) if chunks.is_empty() => panel.child(t.muted(self.t(Key::NoChanges))),
            Some(Ok(_)) => {
                let view = cx.weak_entity();
                panel.child(
                    list(c.patch.list.clone(), move |i, _, cx| {
                        if let Some(entity) = view.upgrade()
                            && let Some(session) = entity.read(cx).sessions.get(&style.session)
                            && let Some(Ok(chunks)) = &session.patch.result
                            && let Some(chunk) = chunks.get(i)
                        {
                            let text = chunk.strip_suffix('\n').unwrap_or(chunk);
                            return session.patch.reading.text(
                                (i, 0, 0),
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
