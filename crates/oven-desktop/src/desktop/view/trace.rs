use super::*;
use crate::model::timeline::{self, Kind, Run, Span};

#[derive(Default)]
pub(in crate::desktop) struct TracePanel {
    loading: bool,
    error: Option<String>,
    runs: Vec<Run>,
    selected: usize,
    by_model: bool,
}

impl TracePanel {
    pub(in crate::desktop) fn from_runs(runs: Vec<Run>) -> Self {
        Self {
            selected: runs.len().saturating_sub(1),
            runs,
            ..Default::default()
        }
    }
}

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
                if s.active != Some(chat_id) {
                    return;
                }
                let chat = s.chats.get_mut(&chat_id).unwrap();
                chat.switch_panel(Panel::Trace);
                s.refocus = true;
                cx.notify();
                let Some(session) = chat.frame.levels.session.id.clone() else {
                    return;
                };
                if chat.trace.loading {
                    return;
                }
                chat.trace.loading = true;
                let root = chat.root.clone();
                let expected = session.clone();
                let job = s
                    .workers
                    .rt
                    .spawn(async move { timeline::load(&root, &session).await });
                cx.spawn(async move |view, cx| {
                    let result = job
                        .await
                        .map_err(|e| e.to_string())
                        .and_then(|r| r.map_err(|e| e.to_string()));
                    let _ = view.update(cx, |s, cx| {
                        let Some(chat) = s.chats.get_mut(&chat_id) else {
                            return;
                        };
                        if chat.frame.levels.session.id.as_ref() != Some(&expected) {
                            return;
                        }
                        chat.trace = match result {
                            Ok(runs) => TracePanel::from_runs(runs),
                            Err(error) => TracePanel {
                                error: Some(error),
                                ..Default::default()
                            },
                        };
                        cx.notify();
                    });
                })
                .detach();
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
            return panel.child(
                div()
                    .id("trace-error")
                    .overflow_y_scroll()
                    .child(error.clone()),
            );
        }
        let Some(run) = state.runs.get(state.selected) else {
            return panel.child(
                column()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(Icon::Trace.draw(30.))
                    .child(t.muted(self.t(Key::TraceEmpty)).text_center()),
            );
        };
        let stats = &run.stats;
        let pos = state.selected;
        let summary = match lang {
            Locale::Zh => format!(
                "{} 轮 · {} 步 · {} 次工具调用 · {} 输入 / {} 输出 tokens",
                stats.turns, stats.steps, stats.tools, stats.input, stats.output
            ),
            Locale::Ja => format!(
                "{} ターン · {} ステップ · ツール {} 回 · 入力 {} / 出力 {} トークン",
                stats.turns, stats.steps, stats.tools, stats.input, stats.output
            ),
            Locale::Ko => format!(
                "{}턴 · {}단계 · 도구 {}회 · 입력 {} / 출력 {} 토큰",
                stats.turns, stats.steps, stats.tools, stats.input, stats.output
            ),
            Locale::En => format!(
                "Turns {} · Steps {} · Tools {} · Tokens {} in / {} out",
                stats.turns, stats.steps, stats.tools, stats.input, stats.output
            ),
        };
        let total = stats.elapsed_ms;
        let panel = panel
            .child(
                bar()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                        "{} / {}   {}",
                        pos + 1,
                        state.runs.len(),
                        run.id
                    )))
                    .child(div().flex_1())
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
                    .rounded_lg()
                    .gap_1()
                    .bg(rgb(t.surface))
                    .child(
                        bar()
                            .child(
                                div().flex_1().min_w_0().truncate().child(
                                    stats.models.iter().cloned().collect::<Vec<_>>().join(", "),
                                ),
                            )
                            .child(duration(total)),
                    )
                    .child(t.muted(summary))
                    .when(run.damaged > 0, |d| d.child(self.t(Key::TracePartial))),
            );
        let by_model = state.by_model;
        let panel = panel.when(!run.tasks.is_empty(), |panel| {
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
            let height = 34. * count.min(3) as f32;
            let id = if by_model {
                "trace-models"
            } else {
                "trace-tasks"
            };
            panel.child(
                uniform_list((id, pos), count, move |range, _, _| {
                    range
                        .map(|idx| {
                            let (i, j) = if by_model { rows[idx] } else { (idx, 0) };
                            let (label, task) = if by_model
                                && let Some((name, model)) = tasks[i].models.iter().nth(j)
                            {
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
                                .h(px(34.))
                                .flex_shrink_0()
                                .text_size(px(13.))
                                .child(div().flex_1().min_w_0().truncate().child(label))
                                .child(t.muted(format!("↑ {}  ↓ {}", task.input, task.output)))
                                .when(task.retries > 0, |r| {
                                    r.child(t.muted(format!(
                                        "↻ {} · {} ms",
                                        task.retries, task.waited_ms
                                    )))
                                })
                                .child(cost)
                        })
                        .collect()
                })
                .w_full()
                .h(px(height))
                .flex_shrink_0(),
            )
        });
        let spans = run.spans.clone();
        if spans.is_empty() {
            return panel.child(t.muted(self.t(Key::TracePending)));
        }
        panel
            .child(
                bar()
                    .h(px(20.))
                    .child(t.muted(self.t(Key::TraceEvent)).w(px(126.)))
                    .child(t.muted(self.t(Key::TraceStart)).w(px(78.)).text_right())
                    .child(div().flex_1())
                    .child(t.muted(self.t(Key::TraceDuration)).w(px(76.)).text_right()),
            )
            .child(
                uniform_list(("trace-spans", pos), spans.len(), move |range, _, _| {
                    range.map(|i| span_row(&spans[i], total, lang, t)).collect()
                })
                .flex_1()
                .w_full(),
            )
    }
}

fn duration(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        format!("{:.2} s", ms as f64 / 1000.)
    }
}

fn span_row(span: &Span, total: u64, lang: Locale, t: Theme) -> Div {
    let (label, color) = match &span.kind {
        Kind::Turn => (lang.get(Key::TraceTurn).to_owned(), t.ink),
        Kind::Step(n) => (format!("{} {n}", lang.get(Key::TraceModel)), t.muted),
        Kind::Tool(name) => (name.clone(), t.muted),
    };
    let scale = total.max(1) as f32;
    let start = (span.start_ms as f32 / scale).min(1.);
    let width = (span.duration_ms as f32 / scale).min(1. - start);
    bar()
        .w_full()
        .h(px(40.))
        .border_b_1()
        .border_color(rgb(t.line))
        .text_size(px(13.))
        .child(
            div()
                .w(px(126.))
                .truncate()
                .child(format!("#{}  {label}", span.task + 1)),
        )
        .child(
            t.muted(format!("+{}", duration(span.start_ms)))
                .w(px(78.))
                .text_right(),
        )
        .child(
            t.muted(span.status.map(|key| lang.get(key)).unwrap_or_default())
                .w(px(62.)),
        )
        .child(
            div()
                .relative()
                .flex_1()
                .h(px(10.))
                .rounded_sm()
                .bg(rgb(t.surface))
                .child(
                    div()
                        .absolute()
                        .left(relative(start))
                        .w(relative(width))
                        .min_w(px(2.))
                        .h_full()
                        .rounded_sm()
                        .bg(rgb(color)),
                ),
        )
        .child(t.muted(duration(span.duration_ms)).w(px(76.)).text_right())
}
