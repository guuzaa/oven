use super::*;
use crate::desktop::view::usage::exact;
use crate::i18n::{UsageMeter, context_shares};
use crate::model::ResponseMetrics;
use std::f32::consts::TAU;
use std::fmt::Write;

const RING_SIZE: f32 = 14.;
const RING_STROKE: f32 = 2.;

#[derive(Clone)]
struct ContextHint {
    theme: Theme,
    lang: Locale,
    meter: UsageMeter,
    rows: [Share; 3],
    cache: Option<String>,
}

#[derive(Clone)]
struct Share {
    label: &'static str,
    tokens: String,
    percent: String,
    fraction: f32,
    color: u32,
}

fn shares(t: Theme, lang: Locale, metrics: ResponseMetrics) -> Option<[Share; 3]> {
    let breakdown = metrics.breakdown?;
    let usage = metrics.usage;
    let used = usage.input_tokens.checked_add(usage.output_tokens)?;
    let parts = [breakdown.system, breakdown.tools, breakdown.messages];
    if usage.input_tokens == 0
        || breakdown.messages < usage.output_tokens
        || parts.into_iter().try_fold(0u32, u32::checked_add)? != used
    {
        return None;
    }
    let labels = [Key::ContextSystem, Key::ContextTools, Key::ContextMessages];
    let colors = t.context_colors();
    let mut percentages = context_shares(parts, used);
    Some(std::array::from_fn(|i| Share {
        label: lang.get(labels[i]),
        tokens: exact(u64::from(parts[i])),
        percent: std::mem::take(&mut percentages[i]),
        fraction: parts[i] as f32 / used as f32,
        color: colors[i],
    }))
}

impl Render for ContextHint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let meter = &self.meter;
        column()
            .debug_selector(|| "context-hint".into())
            .w(px(300.))
            .p_3()
            .gap_1()
            .rounded(px(ui::PANEL_RADIUS))
            .bg(rgb(t.page))
            .border_1()
            .border_color(rgb(t.line))
            .shadow_lg()
            .text_size(px(ui::LABEL))
            .line_height(px(19.))
            .text_color(rgb(t.ink))
            .child(
                bar()
                    .justify_between()
                    .font_weight(FontWeight::MEDIUM)
                    .child(meter.label)
                    .child(meter.percent.clone()),
            )
            .child(t.muted(meter.tokens.clone()))
            .child(t.muted(self.lang.get(Key::ContextShares)).mt_1())
            .child(
                div()
                    .flex()
                    .w_full()
                    .h(px(7.))
                    .rounded_full()
                    .overflow_hidden()
                    .mb_1()
                    .children(self.rows.iter().enumerate().map(|(i, row)| {
                        div()
                            .debug_selector(move || format!("context-share-{i}"))
                            .h_full()
                            .w(relative(row.fraction))
                            .bg(rgb(row.color))
                    })),
            )
            .children(self.rows.iter().map(|row| {
                bar()
                    .child(div().size(px(8.)).rounded_full().bg(rgb(row.color)))
                    .child(div().flex_1().child(row.label))
                    .child(row.tokens.clone())
                    .child(div().w(px(54.)).text_right().child(row.percent.clone()))
            }))
            .when_some(self.cache.clone(), |b, cache| {
                b.child(t.muted(cache).debug_selector(|| "cache-details".into()))
            })
            .when_some(meter.speed.clone(), |panel, speed| {
                panel.child(
                    bar()
                        .mt_1()
                        .pt_2()
                        .border_t_1()
                        .border_color(rgb(t.line))
                        .justify_between()
                        .child(t.muted(self.lang.get(Key::ContextSpeed)))
                        .child(speed),
                )
            })
    }
}

fn usage_meter(t: Theme, id: &'static str, meter: &UsageMeter) -> Stateful<Div> {
    bar()
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Meter)
        .gap_1()
        .child(t.muted(format!("{} {}", meter.label, meter.percent)))
        .child(usage_ring(t, meter.fraction))
}

fn context_meter(
    t: Theme,
    lang: Locale,
    meter: UsageMeter,
    metrics: ResponseMetrics,
    cache: Option<UsageMeter>,
) -> Stateful<Div> {
    let element = usage_meter(t, "context-usage", &meter);
    let mut details = meter.details();
    let cache = cache.map(|m| m.details());
    if let Some(cache) = &cache {
        let _ = write!(details, " · {cache}");
    }
    let Some(rows) = shares(t, lang, metrics) else {
        return element
            .aria_label(details.clone())
            .tooltip(ui::hint(t, details));
    };
    details.push_str(" · ");
    details.push_str(lang.get(Key::ContextShares));
    for row in &rows {
        let _ = write!(details, " · {} {} {}", row.label, row.tokens, row.percent);
    }
    let hint = ContextHint {
        theme: t,
        lang,
        meter,
        cache,
        rows,
    };
    element
        .aria_label(details)
        .tooltip(move |_, cx| cx.new(|_| hint.clone()).into())
}

fn usage_ring(t: Theme, progress: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, w, _| {
            let color = rgb(t.muted);
            let track = if progress >= 1. {
                color
            } else {
                color.opacity(0.25)
            };
            w.paint_quad(
                outline(bounds, track, BorderStyle::Solid)
                    .corner_radii(px(RING_SIZE / 2.))
                    .border_widths(px(RING_STROKE)),
            );
            if progress <= 0. || progress >= 1. {
                return;
            }
            let center = bounds.center();
            let radius = px((RING_SIZE - RING_STROKE) / 2.);
            let (sin, cos) = (progress * TAU).sin_cos();
            let mut arc = PathBuilder::stroke(px(RING_STROKE));
            arc.move_to(center - point(px(0.), radius));
            arc.arc_to(
                point(radius, radius),
                px(0.),
                progress > 0.5,
                true,
                center + point(radius * sin, -radius * cos),
            );
            if let Ok(path) = arc.build() {
                w.paint_path(path, color);
            }
        },
    )
    .size(px(RING_SIZE))
}

impl Desktop {
    pub(in crate::desktop::view) fn usage_bar(&self) -> Div {
        let t = self.theme;
        let c = self.active_session().unwrap();
        let metrics = c.frame.metrics();
        let (context, cache) = crate::i18n::token_usage(
            self.lang,
            metrics.usage,
            c.frame.levels.context_window,
            metrics.provider_ms,
        );
        bar()
            .w_full()
            .h(px(USAGE_HEIGHT))
            .debug_selector(|| "composer-usage".into())
            .block_mouse_except_scroll()
            .px_3()
            .gap_1()
            .when_some(self.git_branch.clone(), |b, branch| {
                b.child(Icon::Fork.draw(13.).text_color(rgb(t.muted)))
                    .child(t.muted_marquee(branch).min_w_0().truncate())
            })
            .child(div().flex_1())
            .map(|b| {
                if let Some(meter) = context {
                    b.child(context_meter(t, self.lang, meter, metrics, cache))
                } else {
                    b.when_some(cache, |b, meter| {
                        let details = SharedString::from(meter.details());
                        b.child(
                            usage_meter(t, "cache-hit", &meter)
                                .ml_2()
                                .aria_label(details.clone())
                                .tooltip(ui::hint(t, details)),
                        )
                    })
                }
            })
    }
}
