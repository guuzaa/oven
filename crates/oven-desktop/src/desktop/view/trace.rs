use super::*;
use crate::desktop::trace::{Row as TraceRow, TracePanel};
use crate::model::timeline::{Kind, Run, Span, Totals};

impl Desktop {
    pub(super) fn trace_panel(&self, chat: &Chat, cx: &Context<Self>) -> Div {
        let state = &chat.trace;
        let t = self.theme;
        let lang = self.lang;
        let id = self.active.unwrap();
        let run = state.runs.get(state.selected);
        let head = bar()
            .child(heading(self.t(Key::Trace)))
            .when_some(run, |b, r| {
                b.child(
                    self.action(
                        "history-trace",
                        stamp(state.selected, r),
                        false,
                        cx,
                        |c, _| c.trace.history = !c.trace.history,
                    )
                    .aria_expanded(state.history)
                    .child(
                        if state.history { Icon::Up } else { Icon::Down }
                            .draw(14.)
                            .text_color(rgb(t.muted)),
                    )
                    .tooltip(ui::hint(t, r.id.clone())),
                )
            })
            .child(div().flex_1())
            .when(!state.loading, |b| {
                b.child(
                    t.button("reload-trace", self.t(Key::Reload), false)
                        .on_click(cx.listener(move |s, _, _, cx| s.load_trace(id, cx))),
                )
            });
        let mut panel = column()
            .flex_1()
            .min_h_0()
            .px_6()
            .py_3()
            .gap_2()
            .child(head);
        if state.loading {
            return panel.child(t.muted(self.t(Key::TraceLoading)));
        }
        if let Some(error) = &state.error {
            return panel.child(ui::panel_error("trace-error", error.clone()));
        }
        let Some(run) = run else {
            return panel.child(self.empty_panel(
                Icon::Trace,
                Key::TraceEmpty,
                Key::TraceEmptyHint,
            ));
        };
        if state.history {
            panel = panel.child(
                column()
                    .id("trace-picker")
                    .max_h(px(160.))
                    .overflow_y_scroll()
                    .bg(rgb(t.surface))
                    .rounded_md()
                    .children(state.runs.iter().enumerate().rev().map(|(i, r)| {
                        self.action(
                            ("pick-run", i),
                            format!(
                                "{}   ·   {}   ·   {} {}",
                                stamp(i, r),
                                duration(r.stats.elapsed_ms),
                                r.stats.tools,
                                self.t(Key::TraceTools)
                            ),
                            false,
                            cx,
                            move |c, _| c.trace.select(i),
                        )
                        .justify_start()
                        .w_full()
                        .when(i == state.selected, |d| d.bg(rgb(t.selected)))
                        .tooltip(ui::hint(t, r.id.clone()))
                    })),
            );
        }
        let stats = &run.stats;
        panel = panel
            .child(
                bar()
                    .py_1()
                    .child(metric(
                        t,
                        self.t(Key::TraceDuration),
                        duration(stats.elapsed_ms),
                    ))
                    .child(metric(t, self.t(Key::TraceModel), stats.steps.to_string()))
                    .child(metric(t, self.t(Key::TraceTools), stats.tools.to_string()))
                    .child(
                        metric(t, self.t(Key::TraceCost), cost(&run.total))
                            .id("trace-cost")
                            .tooltip(ui::hint(t, precise(&run.total, lang))),
                    ),
            )
            .when(run.damaged > 0, |p| {
                p.child(t.muted(self.t(Key::TracePartial)).text_color(rgb(t.bad)))
            });
        panel.child(self.trace_content(state, run, cx))
    }

    fn trace_content(&self, state: &TracePanel, run: &Run, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let lang = self.lang;
        let mut panel = column().flex_1().gap_2();
        let tabs = bar()
            .gap_1()
            .border_b_1()
            .border_color(rgb(t.line))
            .children(
                [(false, Key::TraceTitle), (true, Key::TraceUsage)]
                    .into_iter()
                    .map(|(usage, key)| {
                        self.action(
                            ("trace-tab", usage as usize),
                            self.t(key),
                            false,
                            cx,
                            move |c, _| c.trace.usage = usage,
                        )
                        .px_2()
                        .aria_selected(state.usage == usage)
                        .when(state.usage == usage, |d| {
                            d.text_color(rgb(t.brand))
                                .border_b_2()
                                .border_color(rgb(t.brand))
                        })
                    }),
            )
            .child(div().flex_1());
        if state.usage {
            return panel
                .child(tabs.child(self.action(
                    "by-model",
                    self.t(if state.by_model {
                        Key::ByTurn
                    } else {
                        Key::ByModel
                    }),
                    false,
                    cx,
                    |c, _| c.trace.by_model = !c.trace.by_model,
                )))
                .child(usage(run, state, lang, t));
        }
        panel = panel.child(
            tabs.child(
                self.action(
                    "trace-failures",
                    self.t(Key::TraceIssues),
                    false,
                    cx,
                    |c, _| {
                        c.trace.failures = !c.trace.failures;
                        c.trace.select(c.trace.selected);
                    },
                )
                .px_2()
                .when(state.failures, |d| {
                    d.bg(rgb(t.selected)).text_color(rgb(t.bad))
                }),
            )
            .child(
                self.action("trace-slow", self.t(Key::TraceSlow), false, cx, |c, _| {
                    c.trace.slow = !c.trace.slow;
                    c.trace.rebuild();
                })
                .px_2()
                .when(state.slow, |d| d.bg(rgb(t.selected))),
            ),
        );
        if run.spans.is_empty() {
            return panel.child(t.muted(self.t(Key::TracePending)));
        }
        if state.slow {
            panel = panel.child(breakdown(run, lang, t));
        }
        if state.rows.is_empty() {
            return panel.child(t.muted(self.t(if state.failures {
                Key::TraceClean
            } else {
                Key::TracePending
            })));
        }
        panel.child(self.trace_waterfall(state, run, cx))
    }

    fn trace_waterfall(&self, state: &TracePanel, run: &Run, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let lang = self.lang;
        let id = self.active.unwrap();
        let total = run.stats.elapsed_ms;
        let spans = run.spans.clone();
        let rows = state.rows.clone();
        let selected = state.detail.as_ref().map(|d| d.index);
        let view = cx.weak_entity();
        let slow = state.slow;
        let header = line()
            .h(px(26.))
            .child(t.muted(self.t(Key::TraceEvent)).w(relative(EVENT)))
            .child(grid(t).children((0..4).map(|i| {
                t.muted(tick(total.saturating_mul(i) / 4))
                    .pl_1()
                    .w(relative(0.25))
                    .truncate()
            })))
            .child(t.muted(self.t(Key::TraceDuration)).w(px(TIME)).text_right());
        let list_id = state.selected * 4 + 2 * slow as usize + state.failures as usize;
        let mut panel = column().flex_1().child(header).child(
            uniform_list(("trace-spans", list_id), rows.len(), move |range, _, _| {
                range
                    .map(|idx| {
                        let row = rows[idx];
                        let view = view.clone();
                        let active = matches!(row, TraceRow::Event(i)|TraceRow::Turn{index:Some(i),..} if selected == Some(i));
                        waterfall(idx, row, &spans, total, slow, lang, t)
                            .children(turn_toggle(row, id, view.clone()))
                            .cursor_pointer()
                            .when(active, |d| d.bg(rgb(t.selected)))
                            .hover(|s| s.bg(rgb(t.hover)))
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |s, cx| {
                                    s.activate_trace_row(id, row, cx);
                                });
                            })
                    })
                    .collect()
            })
            .flex_1()
            .w_full(),
        );
        if let Some(detail) = &state.detail {
            let span = &run.spans[detail.index];
            let body = match &detail.body {
                None => self.t(Key::TraceLoading),
                Some(None) => self.t(Key::TraceMissing),
                Some(Some(body)) => body.as_str(),
            };
            let title = format!(
                "{}  ·  {}  ·  +{}  ·  {}",
                if matches!(span.kind, Kind::Turn) {
                    format!("{} #{}", self.t(Key::TraceTurn), span.task + 1)
                } else {
                    format!(
                        "{} #{}  ·  {}",
                        self.t(Key::TraceTurn),
                        span.task + 1,
                        label(span, lang)
                    )
                },
                self.t(span.status.unwrap_or(Key::TodoDone)),
                duration(span.start_ms),
                duration(span.duration_ms)
            );
            panel = panel.child(
                column()
                    .bg(rgb(t.surface))
                    .rounded_md()
                    .px_3()
                    .pb_2()
                    .h(px(150.))
                    .min_h_0()
                    .child(
                        bar()
                            .child(
                                div()
                                    .text_size(px(ui::LABEL))
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(title),
                            )
                            .child(self.action("close-event", "×", false, cx, |c, _| {
                                c.trace.detail = None
                            })),
                    )
                    .child(
                        div()
                            .id(("trace-detail", detail.index))
                            .flex_1()
                            .overflow_y_scroll()
                            .text_size(px(ui::LABEL))
                            .child(body.to_owned()),
                    ),
            );
        }
        panel
    }
}

fn stamp(i: usize, run: &Run) -> String {
    let date = i64::try_from(run.at)
        .ok()
        .filter(|&n| n > 0)
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_default();
    format!("#{}  {date}", i + 1)
}
fn tick(ms: u64) -> String {
    if ms == 0 {
        return "0".into();
    }
    if ms < 1000 {
        return format!("{ms}ms");
    }
    if ms < 60_000 {
        return format!("{:.1}s", ms as f64 / 1000.);
    }
    format!("{}:{:02}", ms / 60_000, ms / 1000 % 60)
}

fn duration(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        format!("{:.2} s", ms as f64 / 1000.)
    }
}
fn metric(t: Theme, key: &'static str, value: String) -> Div {
    column()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .truncate()
                .child(value),
        )
        .child(t.muted(key).truncate())
}
fn cost(u: &Totals) -> String {
    match u.cost() {
        None => "—".into(),
        Some(n) if n > 0. && n < 0.0001 => "<$0.0001".into(),
        Some(n) => format!("${n:.4}"),
    }
}
fn precise(u: &Totals, lang: Locale) -> String {
    u.cost()
        .map(|n| format!("${n:.6}"))
        .unwrap_or_else(|| lang.get(Key::UnknownCost).to_owned())
}
fn breakdown(run: &Run, lang: Locale, t: Theme) -> Div {
    let s = &run.stats;
    let other = s.elapsed_ms.saturating_sub(s.provider_ms + s.tool_ms);
    bar().children(
        [
            (Key::TraceModel, s.provider_ms),
            (Key::TraceTools, s.tool_ms),
            (Key::TraceOther, other),
        ]
        .map(|(key, n)| {
            t.muted(format!(
                "{}  {} · {:.0}%",
                lang.get(key),
                duration(n),
                100. * n as f64 / s.elapsed_ms.max(1) as f64
            ))
            .flex_1()
            .truncate()
        }),
    )
}
fn usage(run: &Run, state: &TracePanel, lang: Locale, t: Theme) -> Div {
    let models = run.models.clone();
    let tasks = run.tasks.clone();
    let by_model = state.by_model;
    let count = if by_model { models.len() } else { tasks.len() };
    column()
        .flex_1()
        .min_h_0()
        .gap_2()
        .child(breakdown(run, lang, t))
        .child(
            line()
                .child(
                    t.muted(lang.get(if by_model { Key::ByModel } else { Key::ByTurn }))
                        .flex_1(),
                )
                .children(
                    [Key::TraceInput, Key::TraceOutput, Key::TraceCost]
                        .map(|k| t.muted(lang.get(k)).w(relative(0.19)).text_right()),
                ),
        )
        .child(
            uniform_list(
                (
                    if by_model {
                        "trace-models"
                    } else {
                        "trace-tasks"
                    },
                    state.selected,
                ),
                count,
                move |range, _, _| {
                    range
                        .map(|i| {
                            let (name, u) = if by_model {
                                let (name, u) = &models[i];
                                (
                                    if name.is_empty() {
                                        "—".into()
                                    } else {
                                        name.clone()
                                    },
                                    u,
                                )
                            } else {
                                (
                                    format!("{} #{}", lang.get(Key::TraceTurn), i + 1),
                                    &tasks[i].total,
                                )
                            };
                            usage_row(i, name, u, lang, t)
                        })
                        .collect()
                },
            )
            .flex_1()
            .w_full(),
        )
        .child(
            usage_row(count, lang.get(Key::TraceTotal).into(), &run.total, lang, t)
                .border_t_1()
                .border_color(rgb(t.line)),
        )
}
fn usage_row(i: usize, name: String, u: &Totals, lang: Locale, t: Theme) -> Div {
    line()
        .h(px(44.))
        .child(
            column()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .child(name.clone())
                        .id(("usage-name", i))
                        .tooltip(ui::hint(t, name)),
                )
                .when(u.retries > 0, |c| {
                    c.child(
                        t.muted(format!("↻ {} · {}", u.retries, duration(u.waited_ms)))
                            .truncate(),
                    )
                }),
        )
        .children(
            [u.input, u.output].map(|n| div().w(relative(0.19)).text_right().child(n.to_string())),
        )
        .child(
            div()
                .w(relative(0.19))
                .text_right()
                .child(cost(u))
                .id(("usage-cost", i))
                .tooltip(ui::hint(t, precise(u, lang))),
        )
}

const EVENT: f32 = 0.36;
const TIME: f32 = 72.;
fn line() -> Div {
    bar().w_full().text_size(px(ui::LABEL))
}
fn grid(t: Theme) -> Div {
    div()
        .relative()
        .flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .items_center()
        .children((0..4).map(|i| {
            div()
                .absolute()
                .left(relative(i as f32 / 4.))
                .w(px(1.))
                .h_full()
                .bg(rgb(t.line))
        }))
}
fn label(s: &Span, lang: Locale) -> String {
    match &s.kind {
        Kind::Turn => lang.get(Key::TraceTurn).into(),
        Kind::ChildTurn => lang.get(Key::TraceChild).into(),
        Kind::Step(n) => format!("{} {n}", lang.get(Key::TraceModel)),
        Kind::Retry(n) => format!("{} {n}", lang.get(Key::Retry)),
        Kind::Tool(name) => name.clone(),
    }
}
fn turn_toggle(row: TraceRow, id: ChatId, view: WeakEntity<Desktop>) -> Option<Stateful<Div>> {
    let TraceRow::Turn {
        task,
        collapsed,
        expandable: true,
        ..
    } = row
    else {
        return None;
    };
    Some(
        div()
            .absolute()
            .left_0()
            .top_0()
            .h_full()
            .w(px(22.))
            .flex()
            .items_center()
            .justify_center()
            .id(("turn-toggle", task))
            .child(if collapsed { "▸" } else { "▾" })
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                let _ = view.update(cx, |s, cx| {
                    if let Some(chat) = s.chats.get_mut(&id) {
                        chat.trace.toggle(task);
                        cx.notify();
                    }
                });
            }),
    )
}

fn waterfall(
    idx: usize,
    row: TraceRow,
    spans: &[Span],
    total: u64,
    slow: bool,
    lang: Locale,
    t: Theme,
) -> Stateful<Div> {
    let (name, color, start, ms, indent, status) = match row {
        TraceRow::Turn {
            task,
            index,
            start,
            end,
            ..
        } => {
            let status = index.and_then(|i| spans[i].status);
            (
                format!("{} #{}", lang.get(Key::TraceTurn), task + 1),
                if status == Some(Key::Failed) {
                    t.bad
                } else {
                    t.muted
                },
                start,
                end - start,
                22.,
                status,
            )
        }
        TraceRow::Event(i) => {
            let s = &spans[i];
            let color = match s.status {
                Some(Key::Stopped) => t.muted,
                Some(_) => t.bad,
                None => match s.kind {
                    Kind::Step(_) => t.brand,
                    Kind::Tool(_) => 0x299d96,
                    Kind::Retry(_) => 0xd68a32,
                    Kind::Turn | Kind::ChildTurn => t.muted,
                },
            };
            let mut name = label(s, lang);
            if slow {
                name = format!("#{}  {name}", s.task + 1);
            }
            (
                name,
                color,
                s.start_ms,
                s.duration_ms,
                if slow { 0. } else { 16. },
                s.status,
            )
        }
    };
    let scale = total.max(1) as f32;
    let left = (start as f32 / scale).min(1.);
    let width = (ms as f32 / scale).min(1. - left);
    let tip = format!(
        "{name}  ·  {} +{}  ·  {}",
        lang.get(Key::TraceStart),
        duration(start),
        duration(ms)
    );
    line()
        .h(px(34.))
        .when(matches!(row, TraceRow::Turn { .. }), |d| {
            d.font_weight(FontWeight::SEMIBOLD).bg(rgb(t.surface))
        })
        .child(
            bar()
                .w(relative(EVENT))
                .pl(px(indent))
                .gap_1()
                .when(matches!(row, TraceRow::Event(_)), |b| {
                    b.child(
                        div()
                            .size(px(6.))
                            .rounded_full()
                            .bg(rgb(color))
                            .flex_shrink_0(),
                    )
                })
                .child(div().min_w_0().truncate().child(name))
                .when_some(status, |b, k| {
                    b.child(t.muted(lang.get(k)).flex_shrink_0().text_color(rgb(color)))
                }),
        )
        .child(
            grid(t).child(
                div()
                    .absolute()
                    .left(relative(left))
                    .w(relative(width))
                    .min_w(px(2.))
                    .h(px(if matches!(row, TraceRow::Turn { .. }) {
                        3.
                    } else {
                        10.
                    }))
                    .rounded(px(2.))
                    .bg(rgb(color)),
            ),
        )
        .child(div().w(px(TIME)).text_right().child(duration(ms)))
        .id(("trace-event", idx))
        .tooltip(ui::hint(t, tip))
}
