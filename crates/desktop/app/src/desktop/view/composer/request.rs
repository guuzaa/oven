use super::{
    Desktop, Icon, Key, Session, Shortcut, TranscriptContext, bar, bindings, column,
    panel_body_height, ui,
};
use crate::{
    desktop::{LocalSessionId, Panel},
    model::Prompt,
    ui::Scrollable,
};
use gpui::{
    App, Context, Div, FontWeight, InteractiveElement, ParentElement, Role, ScrollHandle,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px, rgb,
};
use oven_app::{AnswerTool, UserRequestId};

const MIN_BODY: f32 = 144.;
const MAX_BODY: f32 = 264.;
// Leave room for the transcript, multiline answer, diagnostics and controls.
const RESERVE: f32 = 436.;
const HEADER_ACTION: f32 = 24.;
const SHOW_COUNT_AT: usize = AnswerTool::MAX_ANSWER_CHARS * 9 / 10;

// Use the actual row bounds since descriptions can wrap. A sliver of the
// next row should not make the header say that option is already visible.
fn visible_options(scroll: &ScrollHandle, total: usize) -> Option<(usize, usize)> {
    if scroll.max_offset().y <= px(0.) {
        return None;
    }
    let viewport = scroll.bounds();
    let offset = scroll.offset().y;
    let mut visible = (0..total).filter(|&i| {
        scroll.bounds_for_item(i).is_some_and(|row| {
            let top = row.top() + offset;
            let bottom = row.bottom() + offset;
            let shown = bottom.min(viewport.bottom()) - top.max(viewport.top());
            shown >= row.size.height.min(viewport.size.height) * 0.5
        })
    });
    let first = visible.next()?;
    Some((first + 1, visible.next_back().unwrap_or(first) + 1))
}

impl Desktop {
    fn current_request(&self, session: LocalSessionId, id: UserRequestId) -> Option<&Prompt> {
        self.sessions
            .get(&session)?
            .pending()
            .filter(|p| p.id == id && self.reading_id() == Some(session))
    }

    fn answer_counter(&self, len: usize) -> Stateful<Div> {
        let t = self.theme;
        let limit = AnswerTool::MAX_ANSWER_CHARS;
        let count = format!("{len} / {limit}");
        let warning = self.t(Key::AnswerTooLong);
        let over = len > limit;
        div()
            .id("answer-count")
            .debug_selector(|| "answer-count".into())
            .role(Role::Status)
            .aria_label(if over {
                format!("{warning} · {count}")
            } else {
                count.clone()
            })
            .flex()
            .min_w_0()
            .items_center()
            .gap_1()
            .when(over, |b| {
                b.child(
                    t.muted_marquee(warning)
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(t.bad)),
                )
            })
            .child(
                t.muted(count)
                    .flex_shrink_0()
                    .when(over, |b| b.text_color(rgb(t.bad))),
            )
    }

    fn request_keys(&self, side: bool, typing: bool, cx: &App) -> String {
        // Side chats use the compact composer bindings. The main prompt handles Enter directly.
        let mut hint = if typing {
            String::new()
        } else {
            self.t(Key::Options).to_owned()
        };
        let mut add = |id, fallback: &str, action| {
            let key = if side {
                bindings::current(cx).primary(id)
            } else {
                fallback.to_owned()
            };
            if key.is_empty() {
                return;
            }
            if !hint.is_empty() {
                hint.push_str(" · ");
            }
            hint.push_str(&key);
            hint.push(' ');
            hint.push_str(self.t(action));
        };
        let action = if typing {
            Key::Answer
        } else {
            Key::ConfirmChoice
        };
        add(Shortcut::CompactSend, "Enter", action);
        if typing {
            add(Shortcut::CompactBreak, "Shift+Enter", Key::ShortcutNewline);
        }
        hint
    }

    fn request_header(
        &self,
        c: &Session,
        p: &Prompt,
        range: Option<(usize, usize)>,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        let session = c.transcript.read(cx).session;
        let side = self.side_id() == Some(session);
        let id = p.id;
        let counting = p
            .free
            .then(|| c.answer_len(cx))
            .filter(|&n| n >= SHOW_COUNT_AT);
        let typing = p.free && (p.options.is_empty() || !c.prompt.answer.read(cx).text.is_empty());
        let title = if p.free {
            Key::AskQuestion
        } else {
            Key::Review
        };
        let total = p.options.len();
        bar()
            .pl_2()
            .gap_1()
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(rgb(t.accent))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.t(title)),
            )
            .when(p.free && !typing && counting.is_none(), |b| {
                let count = self.lang.option_count(total, range);
                b.child(
                    t.muted(count)
                        .flex_shrink_0()
                        .debug_selector(move || match range {
                            Some((first, last)) => format!("options-{first}-{last}"),
                            None => "all-options".into(),
                        }),
                )
            })
            .child(div().flex_1())
            .map(|b| match counting {
                Some(len) => b.child(self.answer_counter(len)),
                None => b.child(
                    t.muted_marquee(self.request_keys(side, typing, cx))
                        .min_w_0()
                        .truncate(),
                ),
            })
            .when(p.free, |b| {
                b.child(
                    t.icon_button("copy-question", self.t(Key::Copy), Icon::Copy.draw(14.))
                        .debug_selector(|| "copy-question".into())
                        .size(px(HEADER_ACTION))
                        .text_color(rgb(t.muted))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(p) = s.current_request(session, id) {
                                s.copy_text(p.text.render(s.lang), cx);
                            }
                        })),
                )
            })
            .when(p.free && !side, |b| {
                b.child(self.expand_button(c, cx).size(px(HEADER_ACTION)))
            })
    }

    pub(in crate::desktop::view) fn request(
        &self,
        c: &Session,
        p: &Prompt,
        w: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let session = c.transcript.read(cx).session;
        let side = self.side_id() == Some(session);
        let id = p.id;
        let t = self.theme;
        let text = p.text.render(self.lang);
        let height = w.viewport_size().height;
        let compact = if side {
            px(MIN_BODY)
        } else {
            (height - px(RESERVE)).clamp(px(MIN_BODY), px(MAX_BODY))
        };
        let progress = if side {
            0.
        } else {
            self.session_layout.editor.fraction()
        };
        let expanded = panel_body_height(w);
        let body = compact + (expanded * 0.55 - compact) * progress;
        let question = if p.options.is_empty() {
            body
        } else {
            compact * 0.4 * (1. - progress) + expanded * 0.35 * progress
        };
        let line = px(t.session_size + 10.);
        let cap = line * (question / line).floor().max(1.);
        let review = (compact - px(40.)) * 0.5;
        let total = p.options.len();
        let range = visible_options(&c.prompt.options, total);
        let card = column()
            .id("request-card")
            .debug_selector(|| "request-card".into())
            .role(Role::Group)
            .when(w.is_a11y_active(), |b| b.aria_label(text.clone()))
            .when(!p.free, |b| b.track_focus(&c.prompt.answer.read(cx).focus))
            .rounded(px(ui::PANEL_RADIUS))
            .border_1()
            .border_color(rgb(t.line))
            .p_2()
            .gap_1()
            .child(self.request_header(c, p, range, cx));
        let question = div()
            .id("question")
            .scrollable_with(&c.prompt.question)
            .flex_shrink_0()
            .px_2();
        let mut content =
            column()
                .gap_1()
                .when(p.free, |b| b.max_h(body))
                .when(p.free && total > 0, |b| {
                    let scroll = c.prompt.options.clone();
                    b.on_children_prepainted(move |_, w, _| {
                        if range != visible_options(&scroll, total) {
                            w.request_animation_frame();
                        }
                    })
                });
        if p.free {
            let index =
                c.frame.history.blocks.len() + c.frame.live.len() + c.frame.outbox.waiting.len();
            let style = TranscriptContext {
                session,
                panel: Panel::Session,
                lang: self.lang,
                theme: t,
            };
            content = content.child(question.max_h(cap).child(c.reading.question_body(
                index,
                text,
                style,
                cx.weak_entity(),
            )));
        } else {
            content = content.child(question.max_h(review.min(px(86.))).child(text));
        }
        if p.options.is_empty() {
            return card.child(content);
        }
        let mut choices = column()
            .id("options")
            .scrollable_with(&c.prompt.options)
            .when(!p.free, |b| b.flex_shrink_0().max_h(review))
            .gap_1();
        for (j, (label, _)) in p.options.iter().enumerate() {
            let selected = c.prompt.selected == Some(j);
            let label: SharedString = label.render(self.lang).into();
            choices = choices.child(
                t.menu_item(("option", j), selected, false)
                    .debug_selector(move || format!("option-{j}"))
                    .aria_label(label.clone())
                    .aria_position_in_set(j + 1)
                    .aria_size_of_set(p.options.len())
                    .when(selected, |b| b.aria_active_descendant())
                    .w_full()
                    .h_auto()
                    .py_1()
                    .child(div().flex_1().min_w_0().child(label))
                    .child(t.menu_check(selected))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.current_request(session, id).is_some() {
                            s.session_action(session, cx, |c, cx| c.pick_option(j, w, cx));
                            cx.notify()
                        }
                    })),
            );
        }
        card.child(
            content
                .child(
                    div()
                        .h(px(1.))
                        .flex_shrink_0()
                        .mx_2()
                        .my_1()
                        .bg(rgb(t.line)),
                )
                .child(choices),
        )
    }

    pub(in crate::desktop::view) fn answer_controls(
        &self,
        c: &Session,
        request: UserRequestId,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        let session = c.transcript.read(cx).session;
        let side = self.side_id() == Some(session);
        let skip = t
            .button("skip-question", self.t(Key::Skip), false)
            .debug_selector(|| "skip-question".into())
            .text_color(rgb(t.muted))
            .track_focus(&c.prompt.skip)
            .focus(move |b| {
                b.bg(rgb(t.selected))
                    .text_color(rgb(t.ink))
                    .border_1()
                    .border_color(rgb(t.focus))
            })
            .when(c.can_respond(cx), |b| {
                b.on_click(cx.listener(move |s, _, _, cx| {
                    if s.current_request(session, request).is_some() {
                        s.session_action(session, cx, Session::skip_question);
                        cx.notify();
                    }
                }))
            });
        let enabled = c.can_submit_answer(cx);
        let answer = if side {
            self.send_button("side-send", Key::Answer, enabled)
                .tooltip(ui::hint(t, self.t(Key::Answer)))
        } else {
            t.button("answer", self.t(Key::Answer), enabled)
                .debug_selector(|| "answer".into())
                .when(!enabled, |b| b.bg(rgb(t.selected)).text_color(rgb(t.muted)))
                .child(Icon::Send.draw(16.))
        };
        let answer = answer.when_else(
            enabled,
            |b| {
                b.on_click(cx.listener(move |s, _, _, cx| {
                    if s.current_request(session, request).is_some() {
                        s.session_action(session, cx, Session::send);
                        cx.notify();
                    }
                }))
            },
            |b| b.cursor_default(),
        );
        bar()
            .gap_1()
            .child(skip)
            .when(!side, |b| b.flex_1().child(div().flex_1()))
            .child(answer)
    }
}
