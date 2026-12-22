use super::*;
use crate::desktop::usage::UsagePanel;
use oven_app::trace::UsageSummary;

const MODEL_ROW_HEIGHT: f32 = 54.;
const MAX_VISIBLE_MODELS: usize = 5;

const PERIODS: [Key; 4] = [
    Key::UsageWeek,
    Key::UsageMonth,
    Key::UsageYear,
    Key::NoteAll,
];

// Four equal intervals with a readable step just above one quarter of the peak.
fn tick_step(peak: u64) -> u64 {
    let minimum = peak.div_ceil(4).max(1);
    let unit = 10_u64.pow(minimum.ilog10());
    [1, 2, 3, 4, 5, 6, 8, 10]
        .into_iter()
        .map(|n| unit.saturating_mul(n))
        .find(|&step| step >= minimum)
        .unwrap_or(minimum)
}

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

pub(super) fn exact(n: u64) -> String {
    let mut s = n.to_string();
    for i in (1..s.len()).rev().skip(2).step_by(3) {
        s.insert(i, ',');
    }
    s
}

fn hit_rate(input: u64, cached: Option<u64>, partial: bool) -> (String, Option<f32>) {
    let Some(hits) = cached.filter(|&n| input > 0 && n <= input) else {
        return ("—".into(), None);
    };
    // Round lower bounds down so they never overstate the known hits.
    let tenths = (u128::from(hits) * 1000 + if partial { 0 } else { u128::from(input) / 2 })
        / u128::from(input);
    let prefix = if partial { "≥" } else { "" };
    (
        format!("{prefix}{}.{:01}%", tenths / 10, tenths % 10),
        Some(hits as f32 / input as f32),
    )
}

impl Desktop {
    pub(super) fn usage_overlay(&self, panel: &UsagePanel, w: &Window, cx: &Context<Self>) -> Div {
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
                .min_h(px(144.))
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
            Some(Ok(data)) => {
                let summary = &data[panel.period];
                // Leave room for the model list on short windows.
                let plot_height = if summary.rows.len() >= 3 && w.viewport_size().height < px(640.)
                {
                    56.
                } else {
                    84.
                };
                self.usage_table(summary, panel.period, plot_height)
            }
        };
        ui::overlay()
            .p_2()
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
                    .max_w(px(800.))
                    .max_h(relative(1.))
                    .rounded(px(ui::PANEL_RADIUS))
                    .border_1()
                    .border_color(rgb(t.line))
                    .overflow_hidden()
                    .child(header)
                    .child(column().px_4().py_3().gap_3().child(ranges).child(body)),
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

    fn rate_hint(&self, partial: bool) -> String {
        let mut hint = self.t(Key::UsageRateHint).to_owned();
        if partial {
            hint.push_str(" · ");
            hint.push_str(self.t(Key::UsageCachePartial));
        }
        hint
    }

    fn usage_trend(&self, data: &UsageSummary, plot_height: f32) -> Div {
        let t = self.theme;
        let peak = data.trend.iter().map(|p| p.tokens).max().unwrap_or(0);
        let step = tick_step(peak);
        let ceiling = step as f64 * 4.;
        let time = |ms| local_timestamp(ms, "%Y-%m-%d %H:%M").unwrap_or_default();
        let count = data.trend.len();
        let long_range = data
            .trend
            .first()
            .zip(data.trend.last())
            .is_some_and(|(a, b)| b.end_ms.saturating_sub(a.start_ms) > 365 * 86_400_000);
        let date_format = if long_range { "%y/%m/%d" } else { "%m/%d" };
        let ticks = if count <= 7 { count } else { 5 };

        let grid = (0..=4).map(|i| {
            div()
                .absolute()
                .top(px(plot_height * (4 - i) as f32 / 4.))
                .w_full()
                .h(px(1.))
                .bg(rgb(if i == 0 { t.muted } else { t.line }))
                .child(
                    div()
                        .absolute()
                        .left(px(-4.))
                        .w(px(4.))
                        .h(px(1.))
                        .bg(rgb(t.muted)),
                )
                .child(
                    t.muted(compact(step.saturating_mul(i)))
                        .debug_selector(move || format!("usage-y-{i}"))
                        .absolute()
                        .left(px(-50.))
                        .top(px(-7.))
                        .w(px(42.))
                        .text_right()
                        .text_size(px(11.))
                        .line_height(px(14.)),
                )
        });
        let bars = data.trend.iter().enumerate().map(|(i, p)| {
            let hint = format!(
                "{} – {} · {} tokens",
                time(p.start_ms),
                time(p.end_ms),
                exact(p.tokens)
            );
            let show_tick = (0..ticks).any(|j| j * (count - 1) / (ticks - 1).max(1) == i);
            column()
                .id(("usage-interval", i))
                .debug_selector(move || format!("usage-interval-{i}"))
                .relative()
                .flex_1()
                .h_full()
                .px(px(2.))
                .justify_end()
                .items_center()
                .tooltip(ui::hint(t, hint))
                .hover(|b| b.bg(rgb(t.hover)))
                .when(p.tokens > 0, |b| {
                    b.child(
                        div()
                            .w_full()
                            .max_w(px(28.))
                            .rounded_t(px(3.))
                            .bg(rgb(t.accent))
                            .h(px(
                                (plot_height * (p.tokens as f64 / ceiling) as f32).max(1.)
                            )),
                    )
                })
                .when(show_tick, |b| {
                    b.child(
                        div()
                            .absolute()
                            .left(relative(0.5))
                            .top(px(plot_height))
                            .w(px(1.))
                            .h(px(4.))
                            .bg(rgb(t.muted)),
                    )
                    .child(
                        t.muted(local_timestamp(p.end_ms, date_format).unwrap_or_default())
                            .debug_selector(move || format!("usage-x-{i}"))
                            .absolute()
                            .left(relative(0.5))
                            .ml(px(-30.))
                            .top(px(plot_height + 6.))
                            .w(px(60.))
                            .text_center()
                            .text_size(px(11.))
                            .line_height(px(14.)),
                    )
                })
        });
        let plot = bar()
            .relative()
            .gap_0()
            .ml(px(50.))
            .mr(px(if long_range { 23. } else { 14. }))
            .h(px(plot_height))
            .border_l_1()
            .border_color(rgb(t.muted))
            .children(grid)
            .children(bars);
        column()
            .flex_1()
            .h_full()
            .px_3()
            .py_2()
            .gap_3()
            .rounded(px(ui::RADIUS))
            .border_1()
            .border_color(rgb(t.line))
            .child(
                bar()
                    .justify_between()
                    .line_height(px(18.))
                    .child(self.t(Key::UsageTrend))
                    .child(t.muted(format!("{} {}", self.t(Key::UsagePeak), compact(peak)))),
            )
            .child(plot)
    }

    fn usage_breakdown(&self, data: &UsageSummary) -> Div {
        let t = self.theme;
        let (rate, fraction) = hit_rate(data.input, data.cached, data.missing_cache);
        let input = data.input as f64 / (data.input + data.output) as f64;
        let track = |fraction: f32, background| {
            div()
                .h(px(7.))
                .w_full()
                .rounded_full()
                .overflow_hidden()
                .bg(rgb(background))
                .child(div().h_full().w(relative(fraction)).bg(rgb(t.accent)))
        };
        let label = |key, percent: f64, color| {
            bar()
                .gap_1()
                .child(div().size(px(8.)).rounded_full().bg(rgb(color)))
                .child(format!("{} {:.1}%", self.t(key), percent * 100.))
        };
        column()
            .w(relative(0.42))
            .h_full()
            .justify_between()
            .p_3()
            .rounded(px(ui::RADIUS))
            .border_1()
            .border_color(rgb(t.line))
            .child(
                bar()
                    .justify_between()
                    .child(label(Key::TraceInput, input, t.accent))
                    .child(label(Key::TraceOutput, 1. - input, t.focus)),
            )
            .child(track(input as f32, t.focus))
            .child(
                bar()
                    .id("usage-hit-rate")
                    .debug_selector(|| "usage-hit-rate".into())
                    .justify_between()
                    .tooltip(ui::hint(t, self.rate_hint(data.missing_cache)))
                    .child(self.t(Key::UsageHitRate))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(rate)),
            )
            .child(track(fraction.unwrap_or_default(), t.line))
    }

    fn usage_table(&self, data: &UsageSummary, period: usize, plot_height: f32) -> Div {
        let t = self.theme;
        let total = data.input + data.output;
        let summary = bar().children(
            [
                (Key::UsageTokens, Icon::Tokens, Some(total)),
                (Key::TraceInput, Icon::Input, Some(data.input)),
                (Key::UsageCached, Icon::Cache, data.cached),
                (Key::TraceOutput, Icon::Output, Some(data.output)),
            ]
            .into_iter()
            .map(|(key, icon, value)| {
                let (text, hint) = self.usage_count(key, value, data.missing_cache);
                column()
                    .flex_1()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .rounded(px(ui::RADIUS))
                    .border_1()
                    .border_color(rgb(t.line))
                    .child(
                        bar()
                            .gap_1()
                            .child(icon.draw(16.).text_color(rgb(t.muted)))
                            .child(t.muted(self.t(key))),
                    )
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
        let body = column().gap_2().child(summary);
        if data.rows.is_empty() {
            return body.child(
                t.muted(self.t(Key::UsageEmpty))
                    .min_h(px(104.))
                    .flex()
                    .items_center()
                    .justify_center(),
            );
        }
        let charts = bar()
            .h(px(plot_height + 72.))
            .child(self.usage_trend(data, plot_height))
            .child(self.usage_breakdown(data));
        let cell = |text: String| div().w(relative(0.125)).text_right().child(text);
        let labels = bar()
            .py_1()
            .border_b_1()
            .border_color(rgb(t.line))
            .text_size(px(12.))
            .text_color(rgb(t.muted))
            .child(div().flex_1().child(self.t(Key::ByModel)))
            .children(
                [
                    Key::TraceInput,
                    Key::UsageCached,
                    Key::UsageRate,
                    Key::TraceOutput,
                    Key::TraceTotal,
                ]
                .map(|k| cell(self.t(k).into())),
            );
        let rows = column()
            .id(("usage-models", period))
            .debug_selector(|| "usage-list".into())
            .h(px(
                MODEL_ROW_HEIGHT * data.rows.len().min(MAX_VISIBLE_MODELS) as f32
            ))
            .overflow_y_scroll()
            .children(data.rows.iter().enumerate().map(|(i, row)| {
                let value = |id: &'static str, key, n| {
                    let (text, hint) = self.usage_count(key, n, row.missing_cache);
                    cell(text).id((id, i)).tooltip(ui::hint(t, hint))
                };
                let sum = row.sent + row.received;
                let (rate, _) = hit_rate(row.sent, row.cached, row.missing_cache);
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
                            .child(Icon::model(&row.model).draw(17.).text_color(rgb(t.ink)))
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
                    .h(px(MODEL_ROW_HEIGHT))
                    .text_size(px(ui::LABEL))
                    .border_b_1()
                    .border_color(rgb(t.line))
                    .child(name)
                    .child(value("usage-input", Key::TraceInput, Some(row.sent)))
                    .child(value("usage-cached", Key::UsageCached, row.cached))
                    .child(
                        cell(rate)
                            .id(("usage-rate", i))
                            .text_color(rgb(t.ink))
                            .tooltip(ui::hint(t, self.rate_hint(row.missing_cache))),
                    )
                    .child(value("usage-output", Key::TraceOutput, Some(row.received)))
                    .child(
                        value("usage-total", Key::TraceTotal, Some(sum))
                            .font_weight(FontWeight::MEDIUM),
                    )
            }));
        body.child(charts).child(column().child(labels).child(rows))
    }
}

#[cfg(test)]
mod tests {
    use super::{compact, exact, hit_rate, tick_step};

    #[test]
    fn trend_ticks_cover_the_peak() {
        assert_eq!(tick_step(0), 1);
        assert_eq!(tick_step(4), 1);
        assert_eq!(tick_step(720_040), 200_000);
        assert_eq!(tick_step(800_000), 200_000);
        assert!(tick_step(u64::MAX) >= u64::MAX.div_ceil(4));
    }

    #[test]
    fn context_hit_rate_uses_input_and_preserves_lower_bounds() {
        assert_eq!(hit_rate(708220, Some(624640), false).0, "88.2%");
        assert_eq!(hit_rate(3, Some(2), false).0, "66.7%");
        assert_eq!(hit_rate(3, Some(2), true).0, "≥66.6%");
        assert_eq!(hit_rate(1, Some(0), false).0, "0.0%");
        assert_eq!(hit_rate(u64::MAX, Some(u64::MAX), false).0, "100.0%");
        for (input, cached) in [(0, Some(0)), (1, None), (1, Some(2))] {
            assert_eq!(hit_rate(input, cached, false), ("—".into(), None));
        }
    }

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
