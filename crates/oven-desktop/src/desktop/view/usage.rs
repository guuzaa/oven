use super::*;
use crate::desktop::usage::UsagePanel;
use oven_app::trace::UsageSummary;

const PERIODS: [Key; 4] = [
    Key::UsageWeek,
    Key::UsageMonth,
    Key::UsageYear,
    Key::NoteAll,
];

fn compact(n: u64) -> String {
    if n < 1000 {
        return n.to_string();
    }
    let units = ["K", "M", "B", "T", "P", "E"];
    let mut unit = 0;
    let n = u128::from(n);
    let mut hundredths = (n + 5) / 10;
    while hundredths >= 100_000 && unit + 1 < units.len() {
        unit += 1;
        let divisor = 10 * 1000_u128.pow(unit as u32);
        hundredths = (n + divisor / 2) / divisor;
    }
    let text = format!("{}.{:02}", hundredths / 100, hundredths % 100);
    format!(
        "{}{}",
        text.trim_end_matches('0').trim_end_matches('.'),
        units[unit]
    )
}

fn exact(n: u64) -> String {
    let mut s = n.to_string();
    for i in (1..s.len()).rev().skip(2).step_by(3) {
        s.insert(i, ',');
    }
    s
}

impl Desktop {
    pub(super) fn usage_overlay(&self, panel: &UsagePanel, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let header = bar()
            .px_4()
            .h(px(ui::HEADER))
            .border_b_1()
            .border_color(rgb(t.line))
            .child(Icon::Usage.draw(18.))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(16.))
                    .child(self.t(Key::TraceUsage)),
            )
            .child(t.muted(self.t(Key::UsageScope)).flex_1())
            .when(panel.data.is_some(), |b| {
                b.child(
                    t.icon_button(
                        "usage-reload",
                        format!("{} · R", self.t(Key::Reload)),
                        Icon::Refresh.draw(17.),
                    )
                    .w(px(32.))
                    .on_click(cx.listener(|s, _, _, cx| s.show_usage(cx))),
                )
            })
            .child(
                t.icon_button("usage-close", self.t(Key::Dismiss), Icon::Close.draw(18.))
                    .w(px(32.))
                    .on_click(cx.listener(|s, _, _, cx| s.close_usage(cx))),
            );
        let ranges = bar()
            .gap_1()
            .p_1()
            .rounded(px(ui::RADIUS))
            .bg(rgb(t.surface))
            .children(PERIODS.into_iter().enumerate().map(|(i, key)| {
                let active = i == panel.period;
                t.button(("usage-period", i), self.t(key), false)
                    .debug_selector(move || format!("usage-period-{i}"))
                    .flex_1()
                    .aria_selected(active)
                    .text_color(rgb(if active { t.ink } else { t.muted }))
                    .when(active, |b| {
                        b.bg(rgb(t.page))
                            .shadow_sm()
                            .font_weight(FontWeight::MEDIUM)
                    })
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(panel) = &mut s.usage {
                            panel.period = i;
                            cx.notify();
                        }
                    }))
            }));
        let message = |text: String| {
            column()
                .flex_1()
                .items_center()
                .justify_center()
                .child(t.muted(text).max_w(px(600.)))
        };
        let body = match &panel.data {
            None => message(self.t(Key::TraceLoading).into()),
            Some(Err(e)) => message(e.to_string()).child(
                t.button("usage-retry", self.t(Key::Retry), false)
                    .on_click(cx.listener(|s, _, _, cx| s.show_usage(cx))),
            ),
            Some(Ok(data)) => self.usage_table(&data[panel.period], panel.period),
        };
        ui::overlay()
            .child(
                ui::backdrop(0x00000066)
                    .id("usage-backdrop")
                    .occlude()
                    .on_click(cx.listener(|s, _, _, cx| s.close_usage(cx))),
            )
            .child(
                t.modal_surface()
                    .id("usage-dialog")
                    .debug_selector(|| "usage-dialog".into())
                    .occlude()
                    .size_full()
                    .max_w(px(720.))
                    .max_h(px(550.))
                    .rounded(px(ui::PANEL_RADIUS))
                    .border_1()
                    .border_color(rgb(t.line))
                    .overflow_hidden()
                    .child(header)
                    .child(column().flex_1().p_5().gap_4().child(ranges).child(body)),
            )
    }

    fn usage_count(&self, key: Key, value: Option<u64>, missing_cache: bool) -> (String, String) {
        let Some(n) = value else {
            return ("—".into(), self.t(Key::TraceMissing).into());
        };
        let cached = key == Key::UsageCached;
        let partial = cached && missing_cache;
        let prefix = if partial { "≥" } else { "" };
        let mut hint = format!("{prefix}{}", exact(n));
        if cached {
            hint.push_str(" · ");
            hint.push_str(self.t(Key::UsageCacheHint));
        }
        if partial {
            hint.push_str(" · ");
            hint.push_str(self.t(Key::UsageCachePartial));
        }
        (format!("{prefix}{}", compact(n)), hint)
    }

    fn usage_table(&self, data: &UsageSummary, period: usize) -> Div {
        let t = self.theme;
        let total = data.input + data.output;
        let summary = bar().gap_0().children(
            [
                (Key::UsageTokens, Some(total)),
                (Key::TraceInput, Some(data.input)),
                (Key::UsageCached, data.cached),
                (Key::TraceOutput, Some(data.output)),
            ]
            .into_iter()
            .map(|(key, value)| {
                let (text, hint) = self.usage_count(key, value, data.missing_cache);
                column()
                    .flex_1()
                    .gap_1()
                    .when(key != Key::UsageTokens, |b| {
                        b.border_l_1().border_color(rgb(t.line)).pl_4()
                    })
                    .child(t.muted(self.t(key)))
                    .child(
                        div()
                            .id(("usage-stat", key as usize))
                            .truncate()
                            .tooltip(ui::hint(t, hint))
                            .text_size(px(22.))
                            .line_height(px(30.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(text),
                    )
            }),
        );
        let mut body = column().flex_1().gap_3().child(summary);
        if data.rows.is_empty() {
            return body.child(
                t.muted(self.t(Key::UsageEmpty))
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center(),
            );
        }
        let cell = |text: String| div().w(relative(0.15)).text_right().child(text);
        let labels = bar()
            .py_2()
            .border_b_1()
            .border_color(rgb(t.line))
            .text_size(px(12.))
            .text_color(rgb(t.muted))
            .child(div().flex_1().child(self.t(Key::ByModel)))
            .children(
                [
                    Key::TraceInput,
                    Key::UsageCached,
                    Key::TraceOutput,
                    Key::TraceTotal,
                ]
                .map(|k| cell(self.t(k).into())),
            );
        let rows = column()
            .id(("usage-models", period))
            .debug_selector(|| "usage-list".into())
            .flex_1()
            .overflow_y_scroll()
            .children(data.rows.iter().enumerate().map(|(i, row)| {
                let value = |id: &'static str, key, n| {
                    let (text, hint) = self.usage_count(key, n, row.missing_cache);
                    cell(text).id((id, i)).tooltip(ui::hint(t, hint))
                };
                let sum = row.sent + row.received;
                let share = sum as f64 / total as f64;
                let percent = if share < 0.001 {
                    "<0.1%".to_owned()
                } else {
                    format!("{:.1}%", share * 100.)
                };
                let name = column()
                    .flex_1()
                    .gap_1()
                    .child(
                        bar()
                            .child(
                                div()
                                    .id(("usage-name", i))
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .tooltip(ui::hint(t, row.model.clone()))
                                    .child(row.model.clone()),
                            )
                            .child(t.muted(percent)),
                    )
                    .child(
                        div().h(px(4.)).rounded_full().bg(rgb(t.line)).child(
                            div()
                                .h_full()
                                .rounded_full()
                                .bg(rgb(t.accent))
                                .w(relative(share as f32)),
                        ),
                    );
                bar()
                    .h(px(54.))
                    .text_size(px(ui::LABEL))
                    .border_b_1()
                    .border_color(rgb(t.line))
                    .child(name)
                    .child(value("usage-input", Key::TraceInput, Some(row.sent)))
                    .child(value("usage-cached", Key::UsageCached, row.cached))
                    .child(value("usage-output", Key::TraceOutput, Some(row.received)))
                    .child(
                        value("usage-total", Key::TraceTotal, Some(sum))
                            .font_weight(FontWeight::MEDIUM),
                    )
            }));
        body = body.child(column().flex_1().child(labels).child(rows));
        body
    }
}

#[cfg(test)]
mod tests {
    use super::{compact, exact};

    #[test]
    fn token_labels_round_and_promote_units() {
        for (n, label) in [
            (0, "0"),
            (999, "999"),
            (1000, "1K"),
            (12_345, "12.35K"),
            (999_995, "1M"),
            (2_500_000, "2.5M"),
            (1_000_000_000, "1B"),
            (1_234_000_000_000, "1.23T"),
            (999_995_000_000_000, "1P"),
            (1_000_000_000_000_000, "1P"),
            (2_500_000_000_000_000, "2.5P"),
            (999_995_000_000_000_000, "1E"),
            (1_000_000_000_000_000_000, "1E"),
            (u64::MAX, "18.45E"),
        ] {
            assert_eq!(compact(n), label);
        }
        assert_eq!(exact(u64::MAX), "18,446,744,073,709,551,615");
        assert_eq!(exact(1_234_000_000_000), "1,234,000,000,000");
    }
}
