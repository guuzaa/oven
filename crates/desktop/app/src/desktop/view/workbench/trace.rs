mod history;
mod inspector;
mod waterfall;
use super::*;
use crate::desktop::session::trace::{Row as TraceRow, TracePanel};
use crate::model::timeline::{Kind, Run, Span, Totals};

impl Desktop {
    pub(in crate::desktop::view) fn trace_panel(
        &self,
        session: &Session,
        width: Pixels,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let state = &session.trace;
        let t = self.theme;
        let lang = self.lang;
        let id = self.active.unwrap();
        let run = state.runs.get(state.selected);
        let layout = TraceLayout::new(width, w.viewport_size().height);
        let extra = state.extra_ms();
        let head = bar()
            .when(session.panel() != Panel::Session, |b| {
                b.child(heading(self.t(Key::Trace)))
            })
            .when_some(run, |b, r| b.child(self.run_selector(state, r, cx)))
            .child(div().flex_1())
            .when_some(run, |b, r| {
                let status = if r.id.is_empty() {
                    Key::Running
                } else if r.stats.failed_turns > 0 {
                    Key::Failed
                } else if r.stats.cancelled > 0 {
                    Key::Stopped
                } else if r.stats.turns > 0
                    && r.spans
                        .iter()
                        .filter(|s| matches!(s.kind, Kind::Turn | Kind::ChildTurn))
                        .count()
                        >= r.stats.turns
                {
                    Key::TodoDone
                } else {
                    Key::TracePartial
                };
                b.child(
                    t.muted_marquee(self.t(status))
                        .truncate()
                        .when(status == Key::Failed, |d| d.text_color(rgb(t.bad))),
                )
            })
            .when(
                session.frame.levels.session.id.is_some()
                    && (run.is_some()
                        || state.error.is_some()
                        || !session.frame.history.blocks.is_empty()),
                |b| {
                    b.child(
                        t.icon_button(
                            "reload-trace",
                            self.t(Key::Reload),
                            Icon::Refresh.draw(15.).text_color(rgb(t.muted)),
                        )
                        .size(px(28.))
                        .debug_selector(|| "reload-trace".into())
                        .when(state.loading, |d| d.opacity(0.5))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.load_trace(id, cx);
                            cx.notify();
                        })),
                    )
                },
            );
        let mut panel = column()
            .flex_1()
            .min_h_0()
            .px_3()
            .py_2()
            .relative()
            .gap_2()
            .child(head);
        if state.loading && run.is_none() {
            return panel.child(t.muted(self.t(Key::TraceLoading)));
        }
        if let Some(error) = &state.error {
            panel = panel.child(ui::panel_error("trace-error", self.inline_error(error, cx)));
        }
        let Some(run) = run else {
            if state.error.is_some() {
                return panel;
            }
            return panel.child(self.empty_panel(
                Icon::Trace,
                Key::TraceEmpty,
                Key::TraceEmptyHint,
            ));
        };
        let stats = &run.stats;
        panel = panel
            .child(
                bar()
                    .py_1()
                    .child(metric(
                        t,
                        lang,
                        Key::TraceDuration,
                        duration(stats.elapsed_ms.saturating_add(extra)),
                    ))
                    .child(metric(t, lang, Key::TraceModel, stats.steps.to_string()))
                    .child(metric(t, lang, Key::TraceTools, stats.tools.to_string()))
                    .child(
                        metric(t, lang, Key::TraceCost, cost(&run.total))
                            .tooltip(ui::hint(t, precise(&run.total, lang))),
                    ),
            )
            .child(breakdown(run, extra, lang, t))
            .when(run.damaged > 0, |p| {
                p.child(t.muted(self.t(Key::TracePartial)).text_color(rgb(t.bad)))
            });
        panel
            .child(self.trace_content(state, run, layout, cx))
            .when_some(
                state.picker.as_ref().filter(|_| state.runs.len() > 1),
                |p, scroll| p.child(self.run_picker(state, scroll, width, cx)),
            )
            .when(state.drag.is_some(), |p| {
                p.child(self.trace_drag(layout, cx))
            })
    }

    fn trace_content(
        &self,
        state: &TracePanel,
        run: &Run,
        layout: TraceLayout,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        let lang = self.lang;
        let mut panel = column().flex_1().gap_1();
        let tabs = bar()
            .flex_wrap()
            .gap_1()
            .py_1()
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
                        .h(px(28.))
                        .aria_selected(state.usage == usage)
                        .when(state.usage == usage, |d| {
                            d.bg(rgb(t.selected)).font_weight(FontWeight::MEDIUM)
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
                        c.trace.scroll = UniformListScrollHandle::new();
                        c.trace.rebuild();
                    },
                )
                .px_1()
                .h(px(28.))
                .text_size(px(12.))
                .aria_selected(state.failures)
                .when(state.failures, |d| {
                    d.bg(rgb(t.selected)).text_color(rgb(t.bad))
                }),
            )
            .child(
                self.action("trace-slow", self.t(Key::TraceSlow), false, cx, |c, _| {
                    c.trace.slow = !c.trace.slow;
                    c.trace.scroll = UniformListScrollHandle::new();
                    c.trace.rebuild();
                })
                .px_1()
                .h(px(28.))
                .text_size(px(12.))
                .aria_selected(state.slow)
                .when(state.slow, |d| d.bg(rgb(t.selected))),
            ),
        );
        if run.spans.is_empty() {
            return panel.child(t.muted(self.t(Key::TracePending)));
        }

        if state.rows.is_empty() {
            return panel.child(t.muted(self.t(if state.failures {
                Key::TraceClean
            } else {
                Key::TracePending
            })));
        }
        panel
            .child(self.trace_waterfall(state, run, layout, cx))
            .when_some(state.detail.as_ref(), |p, detail| {
                p.child(self.trace_inspector(state, run, detail, layout, cx))
            })
    }
}

#[derive(Clone, Copy)]
struct TraceLayout {
    compact: bool,
    ticks: usize,
    event: f32,
    height: Pixels,
}
impl TraceLayout {
    fn new(width: Pixels, height: Pixels) -> Self {
        let wide = width >= px(600.);
        Self {
            compact: width < px(360.),
            ticks: if wide { 4 } else { 2 },
            event: if wide { 0.42 } else { 0.46 },
            height: height - px(ui::HEADER),
        }
    }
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
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{:.2}s", ms as f64 / 1000.)
    } else {
        format!("{}m {:02}s", ms / 60_000, ms / 1000 % 60)
    }
}
fn metric(t: Theme, lang: Locale, key: Key, value: String) -> Stateful<Div> {
    column()
        .id(("trace-metric", key as usize))
        .flex_1()
        .min_w_0()
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .truncate()
                .child(t.marquee(value)),
        )
        .child(t.muted_marquee(lang.get(key)).truncate())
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
fn breakdown(run: &Run, extra: u64, lang: Locale, t: Theme) -> Div {
    let s = &run.stats;
    let active = |model| {
        run.spans.iter().any(|e| {
            e.status == Some(Key::Running)
                && if model {
                    matches!(e.kind, Kind::Step(_))
                } else {
                    matches!(e.kind, Kind::Tool(..))
                }
        })
    };
    let total = s.elapsed_ms.saturating_add(extra);
    let provider = s.provider_ms + if extra > 0 && active(true) { extra } else { 0 };
    let tools = s.tool_ms
        + if extra > 0 && provider == s.provider_ms && active(false) {
            extra
        } else {
            0
        };
    let parts = [
        (Key::TraceModel, provider, t.brand),
        (Key::TraceTools, tools, t.trace_tools()),
        (
            Key::TraceOther,
            total.saturating_sub(provider + tools),
            t.muted,
        ),
    ];
    let mut strip = bar()
        .gap_0()
        .h(px(6.))
        .rounded_full()
        .overflow_hidden()
        .bg(rgb(t.faint))
        .debug_selector(|| "trace-distribution".into());
    let mut legend = bar().gap_1().justify_between();
    for (i, (key, ms, color)) in parts.into_iter().enumerate() {
        let fraction = ms as f32 / total.max(1) as f32;
        let label = format!("{} {:.0}%", lang.get(key), fraction * 100.);
        let tip = format!("{label} · {}", duration(ms));
        strip = strip.child(
            div()
                .id(("trace-share", i))
                .h_full()
                .w(relative(fraction))
                .bg(rgb(color))
                .tooltip(ui::hint(t, tip.clone())),
        );
        legend = legend.child(
            bar()
                .id(("trace-legend", i))
                .gap_1()
                .flex_shrink(1.)
                .min_w_0()
                .child(
                    div()
                        .size(px(6.))
                        .rounded_full()
                        .bg(rgb(color))
                        .flex_shrink_0(),
                )
                .child(t.muted_marquee(label).truncate())
                .aria_label(tip.clone())
                .tooltip(ui::hint(t, tip)),
        );
    }
    column().gap_1().flex_shrink_0().child(strip).child(legend)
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
        .child(
            line()
                .gap_1()
                .child(
                    t.muted(lang.get(if by_model { Key::ByModel } else { Key::ByTurn }))
                        .flex_1(),
                )
                .children(
                    [Key::TraceInput, Key::TraceOutput, Key::TraceCost].map(|k| {
                        t.muted_marquee(lang.get(k))
                            .id(("trace-heading", k as usize))
                            .w(relative(0.21))
                            .truncate()
                            .text_right()
                    }),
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
            .scrollable()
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
        .gap_1()
        .child(
            column()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .id(("usage-name", i))
                        .child(t.marquee(name)),
                )
                .when(u.retries > 0, |c| {
                    c.child(
                        t.muted_marquee(format!("↻ {} · {}", u.retries, duration(u.waited_ms)))
                            .id(("usage-retries", i))
                            .truncate(),
                    )
                }),
        )
        .children([u.input, u.output].map(|n| {
            div()
                .w(relative(0.21))
                .truncate()
                .text_right()
                .child(n.to_string())
        }))
        .child(
            div()
                .w(relative(0.21))
                .truncate()
                .text_right()
                .child(cost(u))
                .id(("usage-cost", i))
                .tooltip(ui::hint(t, precise(u, lang))),
        )
}

fn line() -> Div {
    bar().w_full().text_size(px(ui::LABEL))
}

fn label(s: &Span, lang: Locale) -> String {
    match &s.kind {
        Kind::Turn => lang.get(Key::TraceTurn).into(),
        Kind::ChildTurn => lang.get(Key::TraceChild).into(),
        Kind::Step(n) => format!("{} {n}", lang.get(Key::TraceModel)),
        Kind::Retry(n) => format!("{} {n}", lang.get(Key::Retry)),
        Kind::Tool(name, _) => {
            let (key, verb) = match name.as_str() {
                "file_read" => (Key::TraceRead, "Read"),
                "file_edit" => (Key::TraceEdit, "Edited"),
                "file_write" => (Key::TraceWrite, "Wrote"),
                "bash" => (Key::TraceRun, "Ran"),
                "grep" => (Key::TraceSearch, "Searched"),
                "glob" => (Key::TraceSearch, "Found"),
                _ => {
                    return if s.summary.is_empty() {
                        name.clone()
                    } else {
                        Activity::tool_label(&s.summary, lang)
                    };
                }
            };
            let target = s.summary.strip_prefix(verb).unwrap_or(&s.summary).trim();
            format!("{} {target}", lang.get(key)).trim_end().to_owned()
        }
    }
}
