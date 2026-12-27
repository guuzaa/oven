use super::{
    Desktop, Icon, Key, Locale, Run, TracePanel, bar, column, duration, local_timestamp, ui,
};
use gpui::{prelude::*, *};

fn run_title(lang: Locale, index: usize, run: &Run) -> String {
    if run.id.is_empty() {
        return lang.get(Key::TraceLive).to_owned();
    }
    let n = index + 1;
    match lang {
        Locale::Zh => format!("第 {n} 次运行"),
        Locale::En => format!("Run {n}"),
        Locale::Ja => format!("{n} 回目の実行"),
        Locale::Ko => format!("{n}번째 실행"),
    }
}

fn tool_count(lang: Locale, n: usize) -> String {
    match lang {
        Locale::Zh => format!("{n} 次工具调用"),
        Locale::En if n == 1 => "1 tool call".into(),
        Locale::En => format!("{n} tool calls"),
        Locale::Ja => format!("ツール {n} 回"),
        Locale::Ko => format!("도구 호출 {n}회"),
    }
}

fn timestamp(run: &Run) -> String {
    local_timestamp(run.at, "%m-%d %H:%M").unwrap_or_default()
}

fn hint(run: &Run) -> String {
    local_timestamp(run.at, "%Y-%m-%d %H:%M:%S")
        .map_or_else(|| run.id.clone(), |date| format!("{date}  ·  {}", run.id))
}

impl Desktop {
    pub(super) fn run_selector(
        &self,
        state: &TracePanel,
        run: &Run,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.theme;
        let title = run_title(self.lang, state.selected, run);
        let date = timestamp(run);
        let text = bar()
            .min_w_0()
            .flex_shrink(1.)
            .gap_2()
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::MEDIUM)
                    .child(title.clone()),
            )
            .child(t.muted_marquee(date.clone()).min_w_0().truncate());
        if state.runs.len() == 1 {
            return text
                .id("single-trace")
                .debug_selector(|| "single-trace".into())
                .h(px(ui::CONTROL))
                .text_size(px(ui::LABEL))
                .when(!run.id.is_empty(), |b| b.tooltip(ui::hint(t, hint(run))))
                .into_any_element();
        }
        let open = state.picker.is_some();
        let button = bar()
            .id("history-trace")
            .h(px(ui::CONTROL))
            .text_size(px(ui::LABEL))
            .debug_selector(|| "history-trace".into())
            .aria_label(format!("{title}  {date}"))
            .aria_expanded(open)
            .min_w_0()
            .flex_shrink(1.)
            .px_1()
            .gap_1()
            .child(text)
            .when(!run.id.is_empty(), |b| b.tooltip(ui::hint(t, hint(run))))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, _, _, cx| {
                    if open {
                        return;
                    }
                    let Some(c) = s.active_session_mut() else {
                        return;
                    };
                    c.close_pickers();
                    let scroll = ScrollHandle::new();
                    scroll.scroll_to_item(c.trace.runs.len().saturating_sub(c.trace.selected + 1));
                    c.trace.picker = Some(scroll);
                    cx.notify();
                }),
            );
        super::HoverMenu {
            button,
            open,
            theme: t,
            hover_group: None,
        }
        .into_any_element()
    }

    pub(super) fn run_picker(
        &self,
        state: &TracePanel,
        scroll: &ScrollHandle,
        width: Pixels,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        let stacked = width < px(440.);
        let mut list = column()
            .id("trace-picker")
            .debug_selector(|| "trace-picker".into())
            .max_h(px(220.))
            .overflow_y_scroll()
            .track_scroll(scroll);
        for (i, run) in state.runs.iter().enumerate().rev() {
            let selected = i == state.selected;
            let title = run_title(self.lang, i, run);
            let date = timestamp(run);
            let tools = tool_count(self.lang, run.stats.tools);
            let time = if run.id.is_empty() {
                self.t(Key::Running).to_owned()
            } else {
                duration(run.stats.elapsed_ms)
            };
            let button = t
                .control(("pick-run", i))
                .debug_selector(move || format!("pick-run-{i}"))
                .w_full()
                .px_2()
                .gap_2()
                .justify_start()
                .aria_label(format!("{title}  {date}  {tools}  {time}"))
                .aria_selected(selected)
                .h(px(if stacked { 52. } else { 38. }))
                .when(selected, |b| b.bg(rgb(t.faint)))
                .when(!run.id.is_empty(), |b| b.tooltip(ui::hint(t, hint(run))));
            let name = div()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(t.marquee(title));
            let date = t.muted_marquee(date).truncate();
            let tools = t.muted_marquee(tools).truncate().text_right();
            let time = div().truncate().text_right().child(time);
            let button = if stacked {
                button
                    .child(column().flex_1().child(name).child(date))
                    .child(column().flex_1().child(time).child(tools))
            } else {
                button
                    .child(name.flex_1())
                    .child(date.w(px(98.)))
                    .child(tools.w(px(94.)))
                    .child(time.w(px(64.)))
            };
            let check = div().size(px(15.)).flex_shrink_0().when(selected, |d| {
                d.child(Icon::Check.draw(15.).text_color(rgb(t.ink)))
            });
            let id = run.id.clone();
            list = list.child(self.bind_action(button.child(check), cx, move |c, _| {
                c.trace.picker = None;
                if let Some(index) = c.trace.runs.iter().position(|r| r.id == id)
                    && c.trace.selected != index
                {
                    c.trace.select(index);
                }
            }));
        }
        column()
            .absolute()
            .left(px(12.))
            .right(px(12.))
            .top(px(ui::CONTROL + 12.))
            .max_w(px(468.))
            .p_1()
            .rounded(px(ui::PANEL_RADIUS))
            .bg(rgb(t.page))
            .border_1()
            .border_color(rgb(t.line))
            .shadow_md()
            .occlude()
            .on_mouse_down_out(cx.listener(|s, _, _, cx| {
                if let Some(c) = s.active_session_mut() {
                    c.trace.picker = None;
                    cx.notify();
                }
            }))
            .child(list)
    }
}
