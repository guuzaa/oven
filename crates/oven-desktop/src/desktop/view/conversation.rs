use super::*;
impl Desktop {
    pub(super) fn messages(&self, c: &Chat, cx: &Context<Self>) -> AnyElement {
        let t = self.theme;
        let files = c.background_panel() == Panel::Files;
        let state = if files {
            c.files.state.clone()
        } else {
            c.list.clone()
        };
        if state.item_count() == 0 {
            let viewport = div()
                .id("empty-panel")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll();
            let mut empty = column()
                .min_h_full()
                .py_3()
                .items_center()
                .justify_center()
                .gap_3()
                .px_5();
            if files {
                empty = empty
                    .child(Icon::Files.draw(28.))
                    .child(heading(self.t(Key::NoChanges)))
                    .child(t.muted(self.t(Key::ChangesHint)));
            } else if c.mode_cursor.is_none() {
                empty = empty.child(
                    column()
                        .w_full()
                        .max_w(px(536.))
                        .gap_4()
                        .child(
                            column()
                                .gap_1()
                                .child(heading(self.t(Key::Start)))
                                .child(t.muted(self.t(Key::StartHint)).text_size(px(14.))),
                        )
                        .child(self.modes(c, cx)),
                );
            }
            return viewport.child(empty).into_any_element();
        }
        let view = cx.weak_entity();
        let i = self.active.unwrap();
        let style = TranscriptContext {
            chat: i,
            panel: c.panel(),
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
            match c.activity.item(&c.frame, index) {
                Item::Row(raw) => {
                    let Some(row) = Activity::row(&c.frame, raw) else {
                        return div().into_any_element();
                    };
                    if row.running && matches!(row.kind, RowKind::Thinking(_)) {
                        return transcript::thinking_preview(&row.body, style);
                    }
                    let target = view.clone();
                    div()
                        .w_full()
                        .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                            let _ = target.update(cx, |s, cx| {
                                if let Some(chat) = style.current(s) {
                                    chat.reading.clear_selection();
                                    s.show_menu(ev.position, menu::Subject::Message(raw));
                                    cx.notify();
                                }
                            });
                        })
                        .child(c.reading.row(
                            raw,
                            row,
                            index,
                            view.clone(),
                            style,
                            c.idle() && !entity.read(cx).branching,
                        ))
                        .into_any_element()
                }
                Item::Summary {
                    first,
                    duration_ms,
                    thoughts,
                    messages,
                    tools,
                    failed,
                    open,
                } => {
                    let label =
                        Caption::Process(thoughts, tools, messages, failed).render(style.lang);
                    let toggle = view.clone();
                    div()
                        .px_6()
                        .py_1()
                        .child(
                            t.control(("process", first))
                                .justify_start()
                                .w_full()
                                .gap_1()
                                .text_size(px(14.))
                                .text_color(rgb(t.muted))
                                .aria_label(label)
                                .aria_expanded(open)
                                .child(Activity::title(duration_ms, style.lang))
                                .child(if open { Icon::Down } else { Icon::Forward }.draw(16.))
                                .on_click(move |_, _, cx| {
                                    let _ = toggle.update(cx, |app, cx| {
                                        if let Some(chat) = style.current(app) {
                                            chat.activity.toggle(
                                                first,
                                                &chat.frame.history.rows,
                                                &chat.list,
                                            );
                                            cx.notify();
                                        }
                                    });
                                }),
                        )
                        .child(div().w_full().h(px(1.)).bg(rgb(t.line)))
                        .into_any_element()
                }
            }
        })
        .flex_1()
        .w_full()
        .into_any_element()
    }
}
