use super::*;
impl Desktop {
    pub(in crate::desktop::view) fn request(
        &self,
        c: &Session,
        p: &crate::model::Prompt,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let session = c.transcript.read(cx).session;
        let t = self.theme;
        // Reserve room for multiline answers and diagnostics at minimum height.
        let height = w.viewport_size().height;
        let limit = (height * 0.5 - px(238.)).clamp(px(52.), px(112.));
        let (limit, progress) = if self.side_id() == Some(session) {
            (px(52.), 0.)
        } else {
            (limit, self.session_layout.editor.fraction())
        };
        let height = panel_body_height(w);
        let question_height = limit + (height * 0.35 - limit) * progress;
        let options_height = limit + (height * 0.2 - limit) * progress;
        let mut choices = column()
            .flex_shrink_0()
            .id("options")
            .track_scroll(&c.prompt.options)
            .max_h(options_height)
            .overflow_y_scroll()
            .gap_1();
        for (j, (label, response)) in p.options.iter().enumerate() {
            let answer = response.clone();
            let id = p.id;

            let selected = c.prompt.selected == Some(j);
            choices = choices.child(
                t.choice_row(
                    bar()
                        .id(("option", j))
                        .w_full()
                        .min_w_0()
                        .role(Role::Button)
                        .cursor_pointer()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .text_size(px(13.))
                        .hover(move |s| s.bg(rgb(t.hover))),
                    selected,
                )
                .child(div().w(px(16.)).flex_shrink_0().when(selected, |d| {
                    d.child(Icon::Check.draw(15.).text_color(rgb(t.ink)))
                }))
                .child(div().flex_1().min_w_0().child(label.render(self.lang)))
                .on_click(cx.listener(move |s, _, _, cx| {
                    if s.active != Some(session) && s.side_id() != Some(session) {
                        return;
                    }
                    let c = s.sessions.get_mut(&session).unwrap();
                    if c.pending().is_some_and(|p| p.id == id) {
                        s.session_action(session, cx, |c, _| c.respond(answer.clone()));
                        cx.notify()
                    }
                })),
            );
        }
        column()
            // A choice-only prompt owns the keyboard even without a text input.
            .when(!p.free, |card| {
                card.track_focus(&c.prompt.answer.read(cx).focus)
            })
            .rounded(px(13.))
            .border_1()
            .border_color(rgb(t.line))
            .p_2()
            .gap_1()
            .child(
                bar()
                    .px_2()
                    .when(p.free, |b| b.pr(px(32.)))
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
                let row = Block::new(BlockKind::Question(vec![]), p.text.render(self.lang));
                let style = TranscriptContext {
                    session,
                    panel: Panel::Session,
                    lang: self.lang,
                    theme: t,
                };
                card.child(
                    div()
                        .id("question")
                        .track_scroll(&c.prompt.question)
                        .max_h(question_height)
                        .overflow_y_scroll()
                        .child(c.transcript_row(
                            c.frame.history.blocks.len() + c.frame.live.len(),
                            &row,
                            (c.list.item_count(), activity::RenderSlice::whole(&row)),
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
