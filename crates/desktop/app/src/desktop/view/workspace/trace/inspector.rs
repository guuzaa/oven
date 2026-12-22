use super::{
    Desktop, Icon, Key, Run, TraceLayout, TracePanel, bar, column, cost, duration, label, ui,
};
use crate::desktop::chat::trace::Detail;
use gpui::{prelude::*, *};

impl TraceLayout {
    fn inspector_height(self, height: Option<Pixels>) -> Pixels {
        let max = (self.height - px(308.)).max(px(110.));
        height.unwrap_or(self.height * 0.35).clamp(px(110.), max)
    }
}

impl Desktop {
    pub(super) fn trace_inspector(
        &self,
        state: &TracePanel,
        run: &Run,
        detail: &Detail,
        layout: TraceLayout,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        let height = layout.inspector_height(state.height);
        let handle = bar()
            .id("resize-trace")
            .debug_selector(|| "resize-trace".into())
            .w_full()
            .justify_center()
            .h(px(14.))
            .cursor(CursorStyle::ResizeUpDown)
            .aria_label(self.t(Key::TraceResize))
            .rounded_md()
            .hover(move |d| d.bg(rgb(t.hover)))
            .child(div().w(px(32.)).h(px(3.)).rounded_full().bg(rgb(t.line)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    if let Some(c) = s.active_chat_mut() {
                        c.trace.drag = Some((e.position.y, height));
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            );
        let data = detail.body.as_ref().and_then(Option::as_ref);
        let mut tabs = bar().gap_0().flex_wrap();
        for (i, key) in [
            Key::TraceOverview,
            Key::TraceInput,
            Key::TraceOutput,
            Key::TraceRaw,
        ]
        .into_iter()
        .enumerate()
        {
            if key == Key::TraceInput && data.is_none_or(|d| d.input.is_empty())
                || key == Key::TraceOutput && data.is_none_or(|d| d.output.is_empty())
            {
                continue;
            }
            tabs = tabs.child(
                self.action(("trace-section", i), self.t(key), false, cx, move |c, _| {
                    if let Some(d) = &mut c.trace.detail {
                        d.tab = key;
                    }
                })
                .debug_selector(move || format!("trace-section-{i}"))
                .px_1()
                .h(px(26.))
                .text_size(px(12.))
                .aria_selected(detail.tab == key)
                .when(detail.tab == key, |d| d.bg(rgb(t.selected))),
            );
        }
        let body = self.trace_text(state, run, detail);
        let copy = body.clone();
        tabs = tabs
            .child(div().flex_1())
            .child(
                t.icon_button("copy-event", self.t(Key::Copy), Icon::Copy.draw(14.))
                    .size(px(26.))
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.to_string()))
                    }),
            )
            .child(
                self.bind_action(
                    t.icon_button(
                        "close-event",
                        self.t(Key::TraceClose),
                        Icon::Close.draw(15.),
                    )
                    .debug_selector(|| "close-event".into())
                    .size(px(26.)),
                    cx,
                    |c, _| c.trace.detail = None,
                ),
            );
        column()
            .debug_selector(|| "trace-inspector".into())
            .h(height)
            .bg(rgb(t.surface))
            .rounded(px(ui::PANEL_RADIUS))
            .px_2()
            .pb_2()
            .gap_1()
            .child(handle)
            .child(tabs)
            .child(
                div()
                    .id((
                        "trace-detail",
                        detail.index * 4
                            + match detail.tab {
                                Key::TraceInput => 1,
                                Key::TraceOutput => 2,
                                Key::TraceRaw => 3,
                                _ => 0,
                            },
                    ))
                    .flex_1()
                    .min_h_0()
                    .px_1()
                    .overflow_y_scroll()
                    .text_size(px(ui::LABEL))
                    .when(detail.tab != Key::TraceOverview, |d| {
                        d.font_family(if cfg!(windows) { "Consolas" } else { "Menlo" })
                    })
                    .child(body),
            )
    }

    fn trace_text(&self, state: &TracePanel, run: &Run, detail: &Detail) -> SharedString {
        let span = &run.spans[detail.index];
        let data = detail.body.as_ref().and_then(Option::as_ref);
        let mut text = match data {
            None if detail.body.is_none() => self.t(Key::TraceLoading).to_owned(),
            None => self.t(Key::TraceMissing).to_owned(),
            Some(d) if detail.tab == Key::TraceInput => d.input.clone(),
            Some(d) if detail.tab == Key::TraceOutput => d.output.clone(),
            Some(d) if detail.tab == Key::TraceRaw => d.raw.clone(),
            Some(d) => {
                let mut lines = vec![];
                if !d.error.is_empty() {
                    lines.push(d.error.clone());
                }
                if !d.model.is_empty() {
                    lines.push(d.model.clone());
                }
                if let Some(u) = &d.usage {
                    lines.push(format!(
                        "{} {} · {} {} · {}",
                        self.t(Key::TraceInput),
                        u.input,
                        self.t(Key::TraceOutput),
                        u.output,
                        cost(u)
                    ));
                }
                if !d.input.is_empty() {
                    lines.push(d.input.lines().next().unwrap_or_default().to_owned());
                }
                lines.join("\n")
            }
        };
        if detail.tab == Key::TraceOverview {
            let ms = span.elapsed(state.extra_ms());
            text = format!(
                "{} · {} · +{} · {}\n{}",
                label(span, self.lang),
                self.t(span.status.unwrap_or(Key::TodoDone)),
                duration(span.start_ms),
                duration(ms),
                text
            );
        }
        SharedString::from(text)
    }

    pub(super) fn trace_drag(&self, layout: TraceLayout, cx: &Context<Self>) -> Div {
        let finish =
            |s: &mut Desktop, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Desktop>| {
                if let Some(c) = s.active_chat_mut() {
                    c.trace.drag = None;
                    cx.notify();
                }
            };
        div()
            .absolute()
            .inset_0()
            .occlude()
            .cursor(CursorStyle::ResizeUpDown)
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                if let Some(c) = s.active_chat_mut()
                    && let Some((start, height)) = c.trace.drag
                {
                    if e.dragging() {
                        c.trace.height =
                            Some(layout.inspector_height(Some(height + start - e.position.y)));
                    } else {
                        c.trace.drag = None;
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(finish))
            .on_mouse_up_out(MouseButton::Left, cx.listener(finish))
    }
}
