use super::*;

fn mode_info(mode: AgentMode) -> (&'static str, Icon, Key) {
    match mode {
        AgentMode::Agent => ("Agent", Icon::Agent, Key::AgentHelp),
        AgentMode::Plan => ("Plan", Icon::Plan, Key::PlanHelp),
        AgentMode::Ask => ("Ask", Icon::Ask, Key::AskHelp),
    }
}

impl Desktop {
    fn modes(&self, c: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let session = self.active;
        let mut rows = column()
            .gap_1()
            .p_2()
            .bg(rgb(t.page))
            .rounded(px(14.))
            .border_1()
            .border_color(rgb(t.line));
        for (i, mode) in MODES.into_iter().enumerate() {
            let (name, icon, help) = mode_info(mode);
            let current = c.frame.levels.mode == mode;
            let selected = c.mode_cursor == Some(i);
            rows = rows.child(
                bar()
                    .id(("mode", i))
                    .rounded(px(9.))
                    .px_3()
                    .py_2()
                    .gap_3()
                    .cursor_pointer()
                    .when(selected, |b| b.bg(rgb(t.faint)))
                    .hover(move |b| b.bg(rgb(t.hover)))
                    .child(div().text_color(rgb(t.accent)).child(icon.draw(19.)))
                    .child(
                        column()
                            .flex_1()
                            .child(div().font_weight(FontWeight::MEDIUM).child(name))
                            .child(t.muted(self.t(help)).line_height(px(17.))),
                    )
                    .when(current, |b| {
                        b.child(div().text_color(rgb(t.accent)).child(Icon::Check.draw(16.)))
                    })
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if s.active != session {
                            return;
                        }
                        let Some(i) = session else { return };
                        s.chats.get_mut(&i).unwrap().select_mode(mode);
                        s.refocus = true;
                        cx.notify();
                    })),
            );
        }
        rows
    }

    pub(super) fn messages(&self, c: &Chat, cx: &Context<Self>) -> AnyElement {
        let t = self.theme;
        let files = c.panel == Panel::Files;
        let state = if files {
            c.files.state.clone()
        } else {
            c.list.clone()
        };
        if state.item_count() == 0 {
            let mut empty = column()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_3()
                .px_5()
                .overflow_hidden();
            if files {
                return empty
                    .child(Icon::Files.draw(28.))
                    .child(heading(self.t(Key::NoChanges)))
                    .child(t.muted(self.t(Key::ChangesHint)))
                    .into_any_element();
            }
            if c.mode_cursor.is_none() {
                empty = empty
                    .child(heading(self.t(Key::Start)))
                    .child(t.muted(self.t(Key::StartHint)))
                    .child(div().w_full().max_w(px(460.)).child(self.modes(c, cx)));
            }
            return empty.into_any_element();
        }
        let view = cx.weak_entity();
        let i = self.active.unwrap();
        let style = TranscriptContext {
            chat: i,
            panel: c.panel,
            theme: t,
            lang: self.lang,
        };
        list(state.clone(), move |index, _, cx| {
            let Some(entity) = view.upgrade() else {
                return div().into_any_element();
            };
            let Some(c) = entity.read(cx).chats.get(&i) else {
                return div().into_any_element();
            };
            let history = &c.frame.history;
            if files {
                return c
                    .files
                    .render(index, &history.files, &c.changes, view.clone(), style);
            }
            if let Some(row) = history.rows.get(index) {
                return c
                    .reading
                    .row(index, row, state.clone(), view.clone(), style);
            }
            if c.frame.live.is_empty() {
                return div().h(px(1.)).into_any_element();
            }
            let live = Row::new(RowKind::Assistant, c.frame.live.as_str());
            c.reading
                .row(index, &live, state.clone(), view.clone(), style)
        })
        .flex_1()
        .w_full()
        .into_any_element()
    }

    fn request(&self, c: &Chat, p: &crate::model::Prompt, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let mut choices = column()
            .flex_shrink_0()
            .id("options")
            .track_scroll(&c.prompt.options)
            .max_h(px(112.))
            .overflow_y_scroll()
            .gap_1();
        for (j, (label, response)) in p.options.iter().enumerate() {
            let answer = response.clone();
            let id = p.id;
            let session = self.active;
            choices = choices.child(
                bar()
                    .id(("option", j))
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .text_size(px(13.))
                    .hover(move |s| s.bg(rgb(t.hover)))
                    .when(c.prompt.selected == Some(j), |b| {
                        b.bg(rgb(t.bubble)).text_color(rgb(t.accent))
                    })
                    .child(t.muted(format!("{}", j + 1)))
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
            .child(
                div()
                    .id("question")
                    .track_scroll(&c.prompt.question)
                    .max_h(px(86.))
                    .overflow_y_scroll()
                    .px_2()
                    .child(p.text.render(self.lang)),
            )
            .child(div().h(px(1.)).mx_2().my_1().bg(rgb(t.line)))
            .child(choices)
            .when(p.free, |b| b.child(t.muted(self.t(Key::FreeAnswer)).px_2()))
    }

    pub(super) fn composer(&self, c: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let session = self.active;
        let phase = &c.frame.levels.phase;
        let pending = c.pending();
        let mut footer = column().px_6().pb_3().pt_2().gap_2().flex_shrink_0();
        if !c.list.is_following_tail() && c.list.item_count() > 0 {
            footer = footer.child(
                bar().justify_center().child(
                    self.action("latest", self.t(Key::Latest), false, cx, |c, _| {
                        c.list.set_follow_mode(FollowMode::Tail)
                    })
                    .bg(rgb(t.faint))
                    .child(Icon::Down.draw(14.)),
                ),
            );
        }
        if phase.is_active() {
            footer = footer.child(
                bar()
                    .child(div().size(px(7.)).rounded_full().bg(rgb(t.accent)))
                    .child(
                        t.muted(c.frame.progress.render(self.lang))
                            .flex_1()
                            .truncate(),
                    )
                    .child(
                        self.action("cancel", self.t(Key::Stop), false, cx, |c, _| c.cancel())
                            .text_color(rgb(t.bad))
                            .flex_row_reverse()
                            .child(Icon::Stop.draw(15.)),
                    ),
            );
        }
        if let Some(p) = pending {
            footer = footer.child(self.request(c, p, cx));
            if !p.free {
                return footer;
            }
        }
        if c.mode_cursor.is_some() {
            footer = footer.child(self.modes(c, cx).shadow_sm());
        }
        let (mode, icon, _) = mode_info(c.frame.levels.mode);
        let mut controls = bar().gap_1();
        if phase.is_idle() {
            controls = controls
                .child(
                    t.control("mode")
                        .px_2()
                        .gap_1()
                        .bg(rgb(t.faint))
                        .child(icon.draw(16.))
                        .child(mode)
                        .child(
                            if c.mode_cursor.is_some() {
                                Icon::Up
                            } else {
                                Icon::Down
                            }
                            .draw(13.),
                        )
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if s.active != session {
                                return;
                            }
                            let Some(i) = session else { return };
                            let c = s.chats.get_mut(&i).unwrap();
                            c.mode_cursor = if c.mode_cursor.is_some() {
                                None
                            } else {
                                MODES.iter().position(|m| m == &c.frame.levels.mode)
                            };
                            s.refocus = true;
                            cx.notify()
                        })),
                )
                .child(
                    self.panel_button("model", c.frame.levels.model.clone(), Panel::Models, cx)
                        .max_w(px(200.))
                        .truncate()
                        .text_color(rgb(t.muted))
                        .child(Icon::Down.draw(13.)),
                );
        } else {
            controls = controls.child(t.muted(mode));
        }
        controls = controls.child(div().flex_1());
        if phase.is_idle() || pending.is_some() {
            controls = controls.child(
                self.action(
                    "send",
                    self.t(if pending.is_some() {
                        Key::Answer
                    } else {
                        Key::Send
                    }),
                    true,
                    cx,
                    Chat::send,
                )
                .child(Icon::Send.draw(16.)),
            );
        }
        footer
            .child(
                column()
                    .rounded(px(16.))
                    .bg(rgb(t.page))
                    .border_1()
                    .border_color(rgb(t.line))
                    .shadow_sm()
                    .p_3()
                    .gap_3()
                    .child(
                        div()
                            .px_1()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|s, _, _, cx| {
                                    if let Some(i) = s.active
                                        && s.chats.get_mut(&i).unwrap().mode_cursor.take().is_some()
                                    {
                                        cx.notify()
                                    }
                                }),
                            )
                            .child(if pending.is_some() {
                                c.prompt.answer.clone()
                            } else {
                                c.composer.draft.clone()
                            }),
                    )
                    .child(controls),
            )
            .when(phase.is_idle(), |b| {
                b.child(t.muted(self.t(Key::Keys)).text_center())
            })
    }
}
