use super::*;
impl Desktop {
    pub(super) fn request(
        &self,
        c: &Chat,
        p: &crate::model::Prompt,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        // Reserve room for multiline answers and diagnostics at minimum height.
        let limit = (w.viewport_size().height * 0.5 - px(238.)).clamp(px(52.), px(112.));
        let mut choices = column()
            .flex_shrink_0()
            .id("options")
            .track_scroll(&c.prompt.options)
            .max_h(limit)
            .overflow_y_scroll()
            .gap_1();
        for (j, (label, response)) in p.options.iter().enumerate() {
            let answer = response.clone();
            let id = p.id;
            let session = self.active;
            choices = choices.child(
                bar()
                    .id(("option", j))
                    .role(Role::Button)
                    .aria_selected(c.prompt.selected == Some(j))
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .text_size(px(13.))
                    .hover(move |s| s.bg(rgb(t.hover)))
                    .when(c.prompt.selected == Some(j), |b| {
                        b.bg(rgb(t.bubble)).text_color(rgb(t.accent))
                    })
                    .child(div().w(px(16.)).when(c.prompt.selected == Some(j), |d| {
                        d.child(Icon::Check.draw(15.).text_color(rgb(t.ink)))
                    }))
                    .child(div().flex_1().child(label.render(self.lang)))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if s.active != session {
                            return;
                        }
                        let c = s.chats.get_mut(&session.unwrap()).unwrap();
                        if c.pending().is_some_and(|p| p.id == id) {
                            c.respond(answer.clone());
                            s.refocus = true;
                            cx.notify()
                        }
                    })),
            );
        }
        column()
            .rounded(px(13.))
            .border_1()
            .border_color(rgb(t.line))
            .p_2()
            .gap_1()
            .child(
                bar()
                    .px_2()
                    .child(
                        div()
                            .text_color(rgb(t.accent))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.t(if p.free {
                                Key::AskQuestion
                            } else {
                                Key::Review
                            })),
                    )
                    .child(div().flex_1())
                    .child(t.muted(self.t(Key::Options))),
            )
            .when(p.free, |card| {
                // Keep the question visible even while reading earlier messages.
                let row = Row::new(RowKind::Question(vec![]), p.text.render(self.lang));
                let style = TranscriptContext {
                    chat: self.active.unwrap(),
                    panel: Panel::Chat,
                    lang: self.lang,
                    theme: t,
                };
                card.child(
                    div()
                        .id("question")
                        .track_scroll(&c.prompt.question)
                        .max_h(limit)
                        .overflow_y_scroll()
                        .child(c.reading.row(
                            c.frame.history.rows.len() + c.frame.live.len(),
                            &row,
                            c.list.item_count(),
                            cx.weak_entity(),
                            style,
                            false,
                        )),
                )
            })
            .when(!p.free, |card| {
                card.child(
                    div()
                        .id("question")
                        .track_scroll(&c.prompt.question)
                        .max_h(limit.min(px(86.)))
                        .overflow_y_scroll()
                        .px_2()
                        .child(p.text.render(self.lang)),
                )
            })
            .child(div().h(px(1.)).mx_2().my_1().bg(rgb(t.line)))
            .child(choices)
            .when(p.free, |b| b.child(t.muted(self.t(Key::FreeAnswer)).px_2()))
    }
}
