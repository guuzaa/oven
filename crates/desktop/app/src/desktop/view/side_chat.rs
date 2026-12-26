use super::{Desktop, Field, Icon, Key, LocalSessionId, Session, bar, column, ui};
use gpui::{Context, Div, HighlightStyle, StyledText, Window, div, prelude::*, px, rgb};

impl Desktop {
    pub(super) fn side_chat(&self, id: LocalSessionId, w: &Window, cx: &Context<Self>) -> Div {
        let Some(c) = self.sessions.get(&id) else {
            return column();
        };
        let t = self.theme;
        let mut body = column()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .debug_selector(|| "side-chat-panel".into());
        if let Some(anchor) = &c.chat.origin {
            let excerpt = StyledText::new(anchor.text.to_string()).with_highlights([(
                0..anchor.text.len(),
                HighlightStyle {
                    background_color: Some(rgb(t.selection_marker()).into()),
                    ..Default::default()
                },
            )]);
            body = body.child(
                bar()
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .gap_1()
                    .border_b_1()
                    .border_color(rgb(t.line))
                    .debug_selector(|| "side-chat-source".into())
                    .child(
                        t.control("parent-chat")
                            .debug_selector(|| "parent-chat".into())
                            .aria_label(self.t(Key::ParentChat))
                            .tooltip(ui::hint(t, self.t(Key::ParentChat)))
                            .size(px(30.))
                            .flex_shrink_0()
                            .text_color(rgb(t.muted))
                            .child(Icon::Back.draw(15.))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if s.side_id() != Some(id) {
                                    return;
                                }
                                s.reveal_side(id);
                                if s.dock_overlay(w) {
                                    s.toggle_dock(w, cx);
                                }
                                s.refocus = true;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("side-excerpt")
                            .min_w_0()
                            .flex_1()
                            .max_h(px(54.))
                            .overflow_y_scroll()
                            .text_size(px(t.session_size))
                            .line_height(px(t.session_size + 8.))
                            .child(excerpt),
                    ),
            );
        }
        body.child(
            column()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(self.messages(c, cx)),
        )
        .child(self.side_composer(id, c, w, cx))
    }

    fn side_composer(
        &self,
        id: LocalSessionId,
        c: &Session,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        let input = c.composer_field();
        let pending = c.pending();
        let stop =
            c.frame.levels.phase.is_active() && pending.is_none() && !c.can_submit_message(cx);
        let setup = pending.is_none() && c.draft_needs_setup(cx);
        let enabled =
            !c.read_only() && (stop || c.can_submit_message(cx) || pending.is_some_and(|p| p.free));
        let (icon, label) = if stop {
            (Icon::Stop, Key::Stop)
        } else if setup {
            (Icon::Settings, Key::Providers)
        } else {
            (Icon::Send, Key::Send)
        };
        let send = t
            .base_control("side-send", t.send_hover)
            .debug_selector(|| "side-send".into())
            .rounded_full()
            .size(px(32.))
            .flex_shrink_0()
            .aria_label(self.t(label))
            .tooltip(ui::hint(t, self.t(label)))
            .bg(rgb(if !enabled {
                t.selected
            } else if stop {
                t.primary
            } else {
                t.send
            }))
            .child(
                icon.draw(18.)
                    .text_color(rgb(if enabled { t.page } else { t.muted })),
            )
            .when(enabled, |b| {
                b.on_click(cx.listener(move |s, _, w, cx| {
                    s.submit_side(id, stop, w, cx);
                }))
            });
        let card = t
            .composer_card(input.read(cx).focus.is_focused(w))
            .relative()
            .occlude()
            .debug_selector(|| "side-composer".into())
            .when_some(pending, |b, p| b.child(self.request(c, p, w, cx)))
            .when(pending.is_none_or(|p| p.free), |b| {
                b.child(
                    bar()
                        .items_end()
                        .gap_1()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Field::composer_input(input, None, false, 0., w, cx)),
                        )
                        .child(send),
                )
            });
        column()
            .flex_shrink_0()
            .p_2()
            .gap_1()
            .when(c.read_only(), |b| {
                b.child(t.muted(self.t(Key::ReadOnlySession)))
            })
            .when_some(c.error(), |b, error| b.child(self.inline_error(error, cx)))
            .child(card)
    }
}
