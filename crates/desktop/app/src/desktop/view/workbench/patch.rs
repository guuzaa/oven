use super::*;
impl Desktop {
    pub(in crate::desktop::view) fn diff_layout(&self, c: &Session, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let session = self.active.unwrap();
        bar()
            .gap_0()
            .p(px(2.))
            .rounded_md()
            .bg(rgb(t.faint))
            .children(
                [
                    ("diff-inline", Key::DiffInline, false),
                    ("diff-split", Key::DiffSplit, true),
                ]
                .into_iter()
                .map(|(id, key, split)| {
                    let active = c.files.split == split;
                    let color = rgb(if active { t.ink } else { t.muted });
                    let icon = div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(16.))
                        .h(px(13.))
                        .border_1()
                        .border_color(color)
                        .rounded(px(2.))
                        .child(div().bg(color).when_else(
                            split,
                            |d| d.w(px(1.)).h_full(),
                            |d| d.h(px(1.)).w_full(),
                        ));
                    t.icon_button(id, self.t(key), icon)
                        .debug_selector(move || id.into())
                        .aria_selected(active)
                        .w(px(30.))
                        .h(px(25.))
                        .rounded(px(4.))
                        .when(active, |b| b.bg(rgb(t.selected)))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if s.active != Some(session) {
                                return;
                            }
                            if let Some(c) = s.active_session_mut() {
                                c.set_diff_split(split);
                            }
                            cx.notify();
                        }))
                }),
            )
    }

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
            .px_2()
            .py_1()
            .gap_1()
            .child(
                self.theme
                    .button("session-diff", self.t(Key::Changes), false)
                    .px_2()
                    .min_w_0()
                    .on_click(cx.listener(|s, _, w, cx| {
                        if s.sessions[&s.active.unwrap()].panel() == Panel::Session {
                            s.select_tool(Some(Tool::Changes), w, cx)
                        } else {
                            s.open_panel(Panel::Files, cx)
                        }
                    })),
            )
            .child(div().flex_1())
            .child(self.diff_layout(c, cx));
        if c.patch.result.is_some() {
            head = head.child(
                t.icon_button("reload-patch", self.t(Key::Reload), Icon::Refresh.draw(15.))
                    .size(px(28.))
                    .on_click(cx.listener(move |s, _, _, cx| s.load_patch(style.session, cx))),
            );
        }
        if let Some(Ok(diff)) = &c.patch.result
            && !diff.raw.is_empty()
        {
            head = head.child(
                t.icon_button("copy-patch", self.t(Key::Copy), Icon::Copy.draw(15.))
                    .debug_selector(|| "copy-patch".into())
                    .size(px(28.))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(Ok(diff)) =
                            style.current(s).and_then(|c| c.patch.result.as_ref())
                        {
                            let text = diff.raw.clone();
                            s.copy_text(text, cx);
                        }
                    })),
            );
        }
        let panel = column().flex_1().child(head).child(
            t.muted(self.t(Key::GitScope))
                .px_3()
                .pb_2()
                .line_height(px(17.))
                .flex_shrink_0(),
        );
        match &c.patch.result {
            None => panel.child(t.muted(self.t(Key::GitLoading)).px_3()),
            Some(Err(error)) => {
                panel.child(ui::panel_error("patch-error", self.inline_error(error, cx)))
            }
            Some(Ok(diff)) if diff.raw.is_empty() => {
                panel.child(t.muted(self.t(Key::NoChanges)).px_3())
            }
            Some(Ok(_)) => {
                let view = cx.weak_entity();
                let rows = list(c.patch.list.clone(), move |i, _, cx| {
                    if let Some(entity) = view.upgrade()
                        && let Some(session) = entity.read(cx).sessions.get(&style.session)
                        && let Some(Ok(diff)) = &session.patch.result
                    {
                        return session
                            .patch
                            .reading
                            .comparison(i, (diff, i), session.files.split, style, view.clone())
                            .into_any_element();
                    }
                    div().into_any_element()
                })
                .flex_1()
                .w_full();
                panel.child(ui::list_with_scrollbar(
                    "patch-list",
                    rows,
                    c.patch.list.clone(),
                ))
            }
        }
    }
}
