use super::*;
use crate::model::timeline::{Kind, Span};
impl Desktop {
    pub(super) fn trace_button(
        &self,
        id: &'static str,
        label: &'static str,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let chat_id = self.active.unwrap();
        self.theme
            .button(id, label, false)
            .on_click(cx.listener(move |s, _, _, cx| {
                s.load_trace(chat_id, cx);
            }))
    }

    pub(super) fn trace_panel(&self, chat: &Chat, cx: &Context<Self>) -> Div {
        let state = &chat.trace;
        let t = self.theme;
        let lang = self.lang;
        let panel = column().flex_1().px_6().py_3().gap_3().child(
            bar()
                .child(heading(self.t(Key::TraceTitle)))
                .child(div().flex_1())
                .when(!state.runs.is_empty(), |b| {
                    b.child(self.action(
                        "by-model",
                        self.t(if state.by_model {
                            Key::ByTask
                        } else {
                            Key::ByModel
                        }),
                        false,
                        cx,
                        |c, _| c.trace.by_model = !c.trace.by_model,
                    ))
                })
                .when(!state.loading, |b| {
                    b.child(
                        self.trace_button("reload-trace", self.t(Key::Reload), cx)
                            .bg(rgb(t.surface)),
                    )
                }),
        );
        if state.loading {
            return panel.child(t.muted(self.t(Key::TraceLoading)));
        }
        if let Some(error) = &state.error {
            return panel.child(ui::panel_error("trace-error", error.clone()));
        }
        let Some(run) = state.runs.get(state.selected) else {
            return panel.child(
                t.empty_state(Icon::Trace.draw(30.), self.t(Key::TraceEmpty))
                    .gap_3(),
            );
        };
        let stats = &run.stats;
        let pos = state.selected;
        let labels = match lang {
            Locale::Zh => ["轮次", "步骤", "工具调用", "输入 / 输出 tokens"],
            Locale::Ja => ["ターン", "ステップ", "ツール", "入力 / 出力トークン"],
            Locale::Ko => ["턴", "단계", "도구 호출", "입력 / 출력 토큰"],
            Locale::En => ["Turns", "Steps", "Tool calls", "Tokens in / out"],
        };
        let models = stats.models.iter().cloned().collect::<Vec<_>>().join(", ");
        let total = stats.elapsed_ms;
        let panel = panel
            .child(
                bar()
                    .child(
                        t.muted(format!("{} / {}", pos + 1, state.runs.len()))
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(t.surface))
                            .flex_shrink_0(),
                    )
                    .child(
                        t.muted(run.id.clone())
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .id("trace-id")
                            .tooltip(ui::hint(t, run.id.clone())),
                    )
                    .when(pos > 0, |b| {
                        b.child(
                            self.action("older", self.t(Key::TraceOlder), false, cx, |c, _| {
                                c.trace.selected = c.trace.selected.saturating_sub(1)
                            }),
                        )
                    })
                    .when(pos + 1 < state.runs.len(), |b| {
                        b.child(
                            self.action("newer", self.t(Key::TraceNewer), false, cx, |c, _| {
                                c.trace.selected += 1
                            }),
                        )
                    }),
            )
            .child(
                column()
                    .p_3()
                    .rounded(px(ui::RADIUS))
                    .gap_2()
                    .bg(rgb(t.surface))
                    .child(
                        bar()
                            .child(Icon::Trace.draw(17.).text_color(rgb(t.brand)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(models.clone())
                                    .id("trace-model-list")
                                    .tooltip(ui::hint(t, models)),
                            )
                            .child(heading(duration(total)).flex_shrink_0()),
                    )
                    .child(
                        bar()
                            .border_t_1()
                            .border_color(rgb(t.line))
                            .pt_2()
                            .child(metric(t, labels[0], stats.turns.to_string()))
                            .child(metric(t, labels[1], stats.steps.to_string()))
                            .child(metric(t, labels[2], stats.tools.to_string()))
                            .child(
                                metric(t, labels[3], format!("{} / {}", stats.input, stats.output))
                                    .flex_none()
                                    .w(relative(0.42)),
                            ),
                    )
                    .when(run.damaged > 0, |d| {
                        d.child(t.muted(self.t(Key::TracePartial)).text_color(rgb(t.bad)))
                    }),
            );
        let panel = panel.when(!run.tasks.is_empty(), |p| {
            p.child(self.trace_tasks(run, pos, state.by_model))
        });
        let spans = run.spans.clone();
        if spans.is_empty() {
            return panel.child(t.muted(self.t(Key::TracePending)));
        }
        panel.child(self.timeline_header()).child(
            uniform_list(("trace-spans", pos), spans.len(), move |range, _, _| {
                range
                    .map(|i| span_row(i, &spans[i], total, lang, t))
                    .collect()
            })
            .flex_1()
            .w_full(),
        )
    }

    fn timeline_header(&self) -> Div {
        let t = self.theme;
        timeline_row()
            .h(px(30.))
            .rounded_md()
            .bg(rgb(t.surface))
            .child(t.muted(self.t(Key::TraceEvent)).w(relative(EVENT_WIDTH)))
            .child(
                t.muted(self.t(Key::TraceStart))
                    .w(px(TIME_WIDTH))
                    .text_right(),
            )
            .child(div().flex_1())
            .child(
                t.muted(self.t(Key::TraceDuration))
                    .w(px(TIME_WIDTH))
                    .text_right(),
            )
    }

    fn trace_tasks(
        &self,
        run: &crate::model::timeline::Run,
        pos: usize,
        by_model: bool,
    ) -> impl IntoElement + use<> {
        let t = self.theme;
        let lang = self.lang;
        let tasks = run.tasks.clone();
        let mut rows = vec![];
        if by_model {
            for (i, task) in tasks.iter().enumerate() {
                for j in 0..task.models.len().max(1) {
                    rows.push((i, j));
                }
            }
        }
        let count = if by_model { rows.len() } else { tasks.len() };
        let height = ui::CONTROL * count.min(3) as f32;
        let id = if by_model {
            "trace-models"
        } else {
            "trace-tasks"
        };
        uniform_list((id, pos), count, move |range, _, _| {
            range
                .map(|idx| {
                    let (i, j) = if by_model { rows[idx] } else { (idx, 0) };
                    let (label, task) =
                        if by_model && let Some((name, model)) = tasks[i].models.iter().nth(j) {
                            (format!("#{} {name}", i + 1), model)
                        } else {
                            (
                                format!("{} #{}", lang.get(Key::Task), i + 1),
                                &tasks[i].total,
                            )
                        };
                    let cost = match task.cost() {
                        Some(n) => format!("{} ${n:.6}", lang.get(Key::EstimatedCost)),
                        None => lang.get(Key::UnknownCost).to_owned(),
                    };
                    bar()
                        .h(px(ui::CONTROL))
                        .px_2()
                        .rounded_md()
                        .hover(|s| s.bg(rgb(t.hover)))
                        .flex_shrink_0()
                        .text_size(px(ui::LABEL))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(label.clone())
                                .id(("trace-task", idx))
                                .tooltip(ui::hint(t, label)),
                        )
                        .child(t.muted(format!("↑ {}  ↓ {}", task.input, task.output)))
                        .when(task.retries > 0, |r| {
                            r.child(t.muted(format!("↻ {} · {} ms", task.retries, task.waited_ms)))
                        })
                        .child(cost)
                })
                .collect()
        })
        .w_full()
        .h(px(height))
        .flex_shrink_0()
    }
}

fn duration(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        format!("{:.2} s", ms as f64 / 1000.)
    }
}

fn metric(t: Theme, label: &'static str, value: String) -> Div {
    column().flex_1().min_w_0().child(t.muted(label)).child(
        div()
            .text_size(px(ui::BODY))
            .font_weight(FontWeight::SEMIBOLD)
            .child(value),
    )
}

const EVENT_WIDTH: f32 = 0.35;
const TIME_WIDTH: f32 = 76.;

fn timeline_row() -> Div {
    bar().w_full().px_2().text_size(px(ui::LABEL))
}

fn span_row(i: usize, span: &Span, total: u64, lang: Locale, t: Theme) -> Div {
    let (icon, label, color) = match &span.kind {
        Kind::Turn => (Icon::Chat, lang.get(Key::TraceTurn).to_owned(), t.ink),
        Kind::Step(n) => (
            Icon::Agent,
            format!("{} {n}", lang.get(Key::TraceModel)),
            t.brand,
        ),
        Kind::Tool(name) => (Icon::Plug, name.clone(), t.good),
    };
    let color = if span.status.is_some() { t.bad } else { color };
    let scale = total.max(1) as f32;
    let start = (span.start_ms as f32 / scale).min(1.);
    let width = (span.duration_ms as f32 / scale).min(1. - start);
    timeline_row()
        .h(px(52.))
        .rounded_md()
        .hover(|s| s.bg(rgb(t.hover)))
        .child(
            bar()
                .w(relative(EVENT_WIDTH))
                .child(icon.draw(16.).text_color(rgb(color)).flex_shrink_0())
                .child(
                    column()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .truncate()
                                .child(label.clone())
                                .id(("trace-event", i))
                                .tooltip(ui::hint(t, label)),
                        )
                        .child(
                            bar()
                                .child(t.muted(format!("#{}", span.task + 1)))
                                .when_some(span.status, |b, key| {
                                    b.child(t.muted(lang.get(key)).text_color(rgb(t.bad)))
                                }),
                        ),
                ),
        )
        .child(
            t.muted(format!("+{}", duration(span.start_ms)))
                .w(px(TIME_WIDTH))
                .text_right(),
        )
        .child(
            div()
                .relative()
                .flex_1()
                .h(px(7.))
                .rounded_full()
                .bg(rgb(t.line))
                .child(
                    div()
                        .absolute()
                        .left(relative(start))
                        .w(relative(width))
                        .min_w(px(2.))
                        .h_full()
                        .rounded_full()
                        .bg(rgb(color)),
                ),
        )
        .child(
            div()
                .w(px(TIME_WIDTH))
                .text_right()
                .font_weight(FontWeight::SEMIBOLD)
                .child(duration(span.duration_ms)),
        )
}
