use super::{Desktop, Field, Icon, Key, LocalSessionId, Session, bar, column, ui};
use crate::ui::Scrollable;
use gpui::{AnyElement, Context, Div, Pixels, Window, div, prelude::*, px, rgb};

const MARGIN: f32 = 12.;

pub(super) fn width(w: &Window) -> Pixels {
    px(420.).min(w.viewport_size().width - px(2. * MARGIN))
}

pub(super) fn left(w: &Window, x: Pixels) -> Pixels {
    let gap = px(MARGIN);
    (x - px(32.)).clamp(gap, w.viewport_size().width - width(w) - gap)
}

impl Desktop {
    pub(super) fn side_source(
        &self,
        c: &Session,
        id: LocalSessionId,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let anchor = c.chat.origin.as_ref()?;
        let t = self.theme;
        let text = anchor.text.clone();
        let snippet = text
            .trim_start()
            .chars()
            .take(160)
            .collect::<String>()
            .replace(['\n', '\r'], " ");
        let excerpt = t
            .control("side-excerpt")
            .aria_label(self.t(Key::Quote))
            .flex_1()
            .min_w_0()
            .justify_start()
            .px_2()
            .bg(rgb(t.faint))
            .child(Icon::Quote.draw(14.))
            .child(div().min_w_0().truncate().child(snippet))
            .on_click(
                cx.listener(move |s, _, _, cx| s.show_text_preview(id, text.clone(), None, cx)),
            );
        Some(
            bar()
                .debug_selector(|| "side-chat-source".into())
                .min_w_0()
                .gap_1()
                .text_size(px(ui::LABEL))
                .text_color(rgb(t.muted))
                .when(self.active == Some(id), |row| {
                    let root = c.root.clone();
                    let anchor = anchor.clone();
                    row.child(
                        t.control("parent-chat")
                            .aria_label(self.t(Key::ParentChat))
                            .gap_1()
                            .px_1()
                            .child(Icon::Back.draw(15.))
                            .child(self.t(Key::ParentChat))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.open_parent(root.clone(), anchor.clone(), cx);
                            })),
                    )
                })
                .child(excerpt),
        )
    }

    pub(super) fn side_popup(&self, w: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let popup = self.navigation.popup.as_ref()?;
        let id = popup.child;
        let t = self.theme;
        let session = self.sessions.get(&id);
        let size = w.viewport_size();
        let gap = px(MARGIN);
        let left = left(w, popup.at.x);
        let y = popup.at.y.clamp(gap, size.height - gap);
        let above = y > size.height * 0.5;
        // A request must leave room for both scrolling lists and a multiline answer.
        // Shift past the anchor when neither side has enough space.
        let pending = session.is_some_and(|c| c.pending().is_some());
        let height = if pending {
            (size.height - gap * 2.).min(px(480.))
        } else {
            (if above { y } else { size.height - y } - gap * 2.).min(px(440.))
        };
        let title = bar()
            .px_3()
            .py_1()
            .gap_1()
            .child(Icon::Chat.tinted(16., t.muted))
            .child(self.t(Key::SideChat))
            .child(div().flex_1())
            .children(self.escape_stops_draft(id, cx).then(|| {
                t.muted(self.t(Key::EscapeStop))
                    .debug_selector(|| "side-queue-stop-hint".into())
            }))
            .children(session.is_some().then(|| {
                self.icon_button("side-expand", Key::OpenSidePage, Icon::External.draw(16.))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if s.side_id() == Some(id) {
                            s.activate(id, cx);
                        }
                    }))
            }))
            .child(
                self.icon_button("side-close", Key::Dismiss, Icon::Close.draw(16.))
                    .on_click(cx.listener(|s, _, _, cx| s.close_side(cx))),
            );
        let card = ui::named(t.modal_surface(), "side-popup")
            .absolute()
            .left(left)
            .w(width(w))
            .max_h(height)
            .when(above, |b| {
                b.bottom((size.height - y + gap).min(size.height - height - gap))
            })
            .when(!above, |b| b.top((y + gap).min(size.height - height - gap)))
            .overflow_hidden()
            .capture_any_mouse_up(cx.listener(Self::end_selection))
            .on_mouse_down_out(cx.listener(|s, _, _, cx| {
                if s.menu.is_none() && s.preview.is_none() && s.text_preview.is_none() {
                    s.dismiss_side(None);
                    s.trim_sessions(cx);
                    cx.notify();
                }
            }))
            .child(title);
        let Some(c) = session else {
            return Some(
                card.child(div().p_3().child(self.t(Key::LoadingSession)))
                    .into_any_element(),
            );
        };
        let mut suggestions = self
            .suggestion_menu(c, cx)
            .map(|menu| menu.min_h_0().mx_2().max_h(height * 0.5));
        let composer = self.side_composer(id, c, w, cx);
        let card = card
            .when(!c.show_empty_session(), |b| {
                b.h(height).child(
                    column()
                        .flex_1()
                        .overflow_hidden()
                        .child(self.messages(c, cx)),
                )
            })
            .when(above || !c.show_empty_session(), |b| {
                b.children(suggestions.take())
            })
            .child(composer)
            .children(suggestions);
        Some(card.into_any_element())
    }

    fn side_composer(
        &self,
        id: LocalSessionId,
        c: &Session,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        c.reading.glass.latest.set(None);
        let input = c.composer_field();
        let pending = c.pending();
        let card = t
            .composer_card(input.read(cx).focus.is_focused(w))
            .relative()
            .occlude()
            .debug_selector(|| "side-composer".into())
            .id("side-attachment-drop")
            .when(c.showing_draft(), |card| {
                card.on_drop(
                    cx.listener(move |s, paths, w, cx| s.drop_attachments(id, paths, w, cx)),
                )
            })
            .children(self.side_source(c, id, cx))
            .children(self.command_hint(c, cx))
            .when_some(pending, |b, p| b.child(self.request(c, p, w, cx)))
            .children(pending.is_none_or(|p| p.free).then(|| {
                bar()
                    .items_end()
                    .gap_1()
                    .child(div().flex_1().min_w_0().child(Field::composer_input(
                        input,
                        c.draft_placeholder(),
                        None,
                        false,
                        0.,
                        w,
                        cx,
                    )))
                    .when_some(pending, |b, p| b.child(self.answer_controls(c, p.id, cx)))
                    .child(self.message_controls(c, cx))
            }));
        column()
            .flex_shrink_0()
            .p_2()
            .gap_1()
            .when(
                pending.is_none()
                    && !c.composer.mentions.open()
                    && c.reading.glass.hidden_waiting.get() > 0,
                |b| b.relative().child(self.latest_button(c, cx)),
            )
            .when(c.access_changed, |b| b.child(self.changed_project()))
            .children(self.composer_activity(c, cx))
            .children(c.read_only().then(|| t.muted(self.t(Key::ReadOnlySession))))
            .children(c.error().map(|error| {
                div().id("side-error").max_h(px(40.)).scrollable().child(
                    self.inline_error(error, cx)
                        .children(self.draft_retry(id, c, cx)),
                )
            }))
            .child(card)
    }
}
