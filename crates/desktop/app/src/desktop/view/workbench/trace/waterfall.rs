use super::{
    Desktop, Icon, Key, Kind, Locale, Run, Span, Theme, TraceLayout, TracePanel, TraceRow, bar,
    column, duration, label, line, tick, ui,
};
use crate::ui::Scrollable;
use gpui::{prelude::*, *};
use std::time::Duration;

const TIME: f32 = 64.;

impl Desktop {
    pub(super) fn trace_waterfall(
        &self,
        state: &TracePanel,
        run: &Run,
        layout: TraceLayout,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        let lang = self.lang;
        let id = self.active.unwrap();
        let extra = state.extra_ms();
        let total = run.stats.elapsed_ms.saturating_add(extra);
        let spans = run.spans.clone();
        let rows = state.rows.clone();
        let tasks = run.tasks.clone();
        let selected = state.detail.as_ref().map(|d| d.index);
        let view = cx.weak_entity();
        let slow = state.slow;
        let scale = if slow {
            rows.first()
                .and_then(|r| r.index())
                .map_or(total, |i| spans[i].elapsed(extra))
        } else {
            total
        };
        let header = line()
            .h(px(20.))
            .gap_1()
            .child(t.muted(self.t(Key::TraceEvent)).w(relative(layout.event)))
            .child(grid(t, layout.ticks).children((0..layout.ticks).map(|i| {
                t.muted(tick(scale.saturating_mul(i as u64) / layout.ticks as u64))
                    .pl_1()
                    .w(relative(1. / layout.ticks as f32))
                    .truncate()
            })))
            .child(t.muted(self.t(Key::TraceDuration)).w(px(TIME)).text_right());
        let style = Style {
            layout,
            t,
            lang,
            extra,
            scale,
            slow,
        };
        let list = uniform_list("trace-spans", rows.len(), move |range, _, _| {
            range
                .map(|idx| {
                    let row = rows[idx];
                    let view = view.clone();
                    let toggle = view.clone();
                    let active = selected.is_some() && selected == row.index();
                    let mut item = style
                        .row(row, &spans, &tasks)
                        .id(("trace-event", idx))
                        .debug_selector(move || format!("trace-event-{idx}"))
                        .role(Role::Button)
                        .aria_selected(active)
                        .rounded(px(ui::RADIUS))
                        .cursor_pointer()
                        .hover(move |b| b.bg(rgb(t.hover)))
                        .when(active, |b| b.bg(rgb(t.selected)));
                    if let Some(button) = toggle_button(row, idx, id, toggle, t, lang) {
                        item = item.child(button);
                    }
                    let tip = style.tip(row, &spans, &tasks);
                    item.aria_label(tip.clone())
                        .tooltip(ui::hint(t, tip))
                        .on_click(move |_, _, cx| {
                            let _ = view.update(cx, |s, cx| s.activate_trace_row(id, row, cx));
                        })
                })
                .collect()
        })
        .scrollable_with(&state.scroll)
        .flex_1()
        .w_full();
        column()
            .flex_1()
            .when(!layout.compact, |p| p.child(header))
            .child(list)
    }
}

fn toggle_button(
    row: TraceRow,
    idx: usize,
    id: crate::desktop::LocalSessionId,
    view: WeakEntity<Desktop>,
    t: Theme,
    lang: Locale,
) -> Option<Stateful<Div>> {
    let (collapsed, offset, key) = match row {
        TraceRow::Turn {
            collapsed,
            expandable: true,
            ..
        } => (collapsed, 0., Key::TraceTurn),
        TraceRow::Child {
            collapsed,
            expandable: true,
            depth,
            ..
        } => (collapsed, indent(depth), Key::TraceChild),
        _ => return None,
    };
    Some(
        bar()
            .id(("trace-fold", idx))
            .debug_selector(move || format!("trace-fold-{idx}"))
            .absolute()
            .left(px(offset))
            .top_0()
            .h_full()
            .w(px(22.))
            .justify_center()
            .aria_expanded(!collapsed)
            .role(Role::Button)
            .aria_label(lang.get(key))
            .child(super::branch_arrow(t.muted, 13., !collapsed))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                let _ = view.update(cx, |s, cx| {
                    let Some(c) = s.sessions.get_mut(&id) else {
                        return;
                    };
                    match row {
                        TraceRow::Turn { task, .. } => c.trace.toggle(task),
                        TraceRow::Child { index, .. } => c.trace.toggle_child(index),
                        _ => {}
                    }
                    cx.notify();
                });
            }),
    )
}

fn indent(depth: usize) -> f32 {
    12. + depth.min(3) as f32 * 10.
}

fn grid(t: Theme, ticks: usize) -> Div {
    div()
        .relative()
        .flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .items_center()
        .overflow_hidden()
        .children((0..ticks).map(|i| {
            div()
                .absolute()
                .left(relative(i as f32 / ticks as f32))
                .w(px(1.))
                .h_full()
                .bg(rgb(t.line).opacity(0.55))
        }))
}

struct Style {
    layout: TraceLayout,
    t: Theme,
    lang: Locale,
    extra: u64,
    scale: u64,
    slow: bool,
}

type Tasks = [crate::model::timeline::TaskUsage];

impl Style {
    fn times(&self, row: TraceRow, spans: &[Span]) -> (u64, u64) {
        if let Some(i) = row.index() {
            return (spans[i].start_ms, spans[i].elapsed(self.extra));
        }
        let TraceRow::Turn { start, end, .. } = row else {
            unreachable!()
        };
        (start, end.saturating_sub(start))
    }

    fn turn_summary(&self, task: usize, tools: usize, tasks: &Tasks) -> String {
        let total = &tasks[task].total;
        format!(
            "{} {} · {} {} · {}",
            total.steps,
            self.lang.get(Key::TraceModel),
            tools,
            self.lang.get(Key::TraceTools),
            super::cost(total)
        )
    }

    fn tip(&self, row: TraceRow, spans: &[Span], tasks: &Tasks) -> String {
        let (start, ms) = self.times(row, spans);
        let name = match row {
            TraceRow::Turn { task, tools, .. } => format!(
                "{} #{} · {}",
                self.lang.get(Key::TraceTurn),
                task + 1,
                self.turn_summary(task, tools, tasks)
            ),
            TraceRow::Event(i, _) | TraceRow::Child { index: i, .. } => label(&spans[i], self.lang),
        };
        let status = row
            .index()
            .and_then(|i| spans[i].status)
            .map_or("", |k| self.lang.get(k));
        format!(
            "{name} {status} · {} +{} · {}",
            self.lang.get(Key::TraceStart),
            duration(start),
            duration(ms)
        )
    }

    fn event_name(
        &self,
        row: TraceRow,
        spans: &[Span],
        tasks: &Tasks,
        color: u32,
        failed: bool,
    ) -> Div {
        let t = self.t;
        let status = row.index().and_then(|i| spans[i].status);
        let running = status == Some(Key::Running);
        let mut name = bar().gap_1().min_w_0().overflow_hidden().flex_1();
        match row {
            TraceRow::Turn { task, tools, .. } => {
                name = name
                    .pl(px(22.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{} {}", self.lang.get(Key::TraceTurn), task + 1)),
                    )
                    .when(failed, |b| {
                        b.child(Icon::Close.draw(14.).text_color(rgb(t.bad)))
                    })
                    .child(
                        t.muted_marquee(self.turn_summary(task, tools, tasks))
                            .min_w_0()
                            .truncate(),
                    );
            }
            TraceRow::Child {
                depth, index: i, ..
            }
            | TraceRow::Event(i, depth) => {
                let s = &spans[i];
                let left = if self.slow {
                    2.
                } else {
                    indent(depth)
                        + if matches!(row, TraceRow::Child { .. }) {
                            22.
                        } else {
                            0.
                        }
                };
                let icon = match &s.kind {
                    Kind::Step(_) => Icon::Cpu,
                    Kind::Tool(name, _) => match name.as_str() {
                        "bash" => Icon::Terminal,
                        "file_read" => Icon::Book,
                        "file_edit" | "file_write" => Icon::NotebookPen,
                        "grep" | "glob" => Icon::Search,
                        "task" => Icon::Bot,
                        _ => Icon::Check,
                    },
                    Kind::Retry(_) => Icon::Refresh,
                    Kind::ChildTurn => Icon::Bot,
                    Kind::Turn => Icon::Layers,
                };
                let title = label(s, self.lang);
                let (action, target) = if matches!(s.kind, Kind::Tool(..)) {
                    title.split_once(' ').unwrap_or((&title, ""))
                } else {
                    (title.as_str(), "")
                };
                name = name
                    .pl(px(left))
                    .when(self.slow, |b| b.child(t.muted(format!("#{}", s.task + 1))))
                    .child(
                        if failed {
                            Icon::Close
                        } else if status == Some(Key::Stopped) {
                            Icon::Stop
                        } else {
                            icon
                        }
                        .draw(14.)
                        .flex_shrink_0()
                        .text_color(rgb(if failed {
                            t.bad
                        } else {
                            t.muted
                        })),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .when(!target.is_empty() && action.chars().count() < 8, |d| {
                                d.flex_shrink_0()
                            })
                            .child(t.marquee(action.to_owned())),
                    )
                    .when(!target.is_empty(), |b| {
                        b.child(t.muted_marquee(target.to_owned()).min_w_0().truncate())
                    })
                    .when_some(status.filter(|_| !running), |b, k| {
                        b.child(
                            t.muted(self.lang.get(k))
                                .text_color(rgb(color))
                                .flex_shrink_0(),
                        )
                    });
            }
        }
        name
    }

    fn row(&self, row: TraceRow, spans: &[Span], tasks: &Tasks) -> Div {
        let t = self.t;
        let (start, ms) = self.times(row, spans);
        let span = row.index().map(|i| &spans[i]);
        let status = span.and_then(|s| s.status);
        let running = status == Some(Key::Running);
        let failed = matches!(status, Some(Key::Failed | Key::TraceRejected))
            || matches!(row, TraceRow::Turn { failed: true, .. });
        let turn = matches!(row, TraceRow::Turn { .. });
        let color = if failed {
            t.bad
        } else if status == Some(Key::Stopped) {
            t.muted
        } else {
            match span.map(|s| &s.kind) {
                Some(Kind::Tool(..)) => t.trace_tools(),
                Some(Kind::Step(_)) => t.brand,
                Some(Kind::ChildTurn) => t.context_colors()[0],
                Some(Kind::Retry(_)) => t.focus,
                _ => t.muted,
            }
        };
        let name = self.event_name(row, spans, tasks, color, failed);
        let compact = self.layout.compact || turn;
        let scale = self.scale.max(1) as f32;
        let left = if self.slow {
            0.
        } else {
            (start as f32 / scale).min(1.)
        };
        let width = (ms as f32 / scale).min(1. - left);
        let track = grid(t, if compact { 0 } else { self.layout.ticks })
            .when(compact, |d| {
                d.flex_none()
                    .w_full()
                    .h(px(4.))
                    .rounded_full()
                    .bg(rgb(t.line).opacity(0.35))
            })
            .child(
                div()
                    .absolute()
                    .left(relative(left))
                    .w(relative(width))
                    .min_w(px(2.))
                    .h(px(if compact { 4. } else { 8. }))
                    .rounded_full()
                    .bg(rgb(color).opacity(if turn { 0.55 } else { 0.88 })),
            );
        let mut content = line()
            .gap_1()
            .when(!compact, |b| b.h_full())
            .child(name.when(!compact, |b| b.flex_none().w(relative(self.layout.event))));
        let mut container = column()
            .w_full()
            .relative()
            .justify_center()
            .h(px(if self.layout.compact { 46. } else { 40. }));
        let time = bar()
            .justify_end()
            .gap_1()
            .w(px(TIME))
            .text_size(px(12.))
            .font_family(if cfg!(windows) { "Consolas" } else { "Menlo" })
            .text_color(rgb(t.muted))
            .when(running, |b| {
                b.child(
                    Icon::Dot
                        .draw(6.)
                        .text_color(rgb(color))
                        .with_timed_transformation(
                            TimedTransformation::new(Duration::from_millis(900))
                                .to(Transformation::default().with_alpha(0.3))
                                .alternate()
                                .with_max_fps(12.),
                        ),
                )
            })
            .child(div().truncate().child(duration(ms)));
        if compact {
            let track = if self.layout.compact {
                track
            } else {
                line()
                    .gap_1()
                    .child(div().w(relative(self.layout.event)))
                    .child(div().flex_1().child(track))
                    .child(div().w(px(TIME)))
            };
            container = container.gap_1().child(content.child(time)).child(track);
        } else {
            content = content.child(track).child(time);
            container = container.child(content);
        }
        container
    }
}
