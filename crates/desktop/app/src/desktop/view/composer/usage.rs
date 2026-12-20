use super::*;
use crate::i18n::UsageMeter;
use std::f32::consts::TAU;

const RING_SIZE: f32 = 14.;
const RING_STROKE: f32 = 2.;

fn usage_meter(t: Theme, id: &'static str, meter: UsageMeter) -> Stateful<Div> {
    let details = SharedString::from(meter.details);
    bar()
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Meter)
        .aria_label(details.clone())
        .tooltip(ui::hint(t, details))
        .gap_1()
        .child(t.muted(meter.label))
        .child(usage_ring(t, meter.fraction))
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
        let c = self.active_chat().unwrap();
        let levels = &c.frame.levels;
        let (context, cache) = crate::i18n::token_usage(
            self.lang,
            c.frame.response.map_or(levels.last_turn_usage, |r| r.usage),
            levels.context_window,
            c.frame.response.map_or(0, |r| r.provider_ms),
        );
        bar()
            .w_full()
            .h(px(USAGE_HEIGHT))
            .px_1()
            .gap_1()
            .when_some(self.git_branch.clone(), |b, branch| {
                b.child(Icon::Fork.draw(13.).text_color(rgb(t.muted)))
                    .child(t.muted(branch).min_w_0().truncate())
            })
            .child(div().flex_1())
            .when_some(context, |b, meter| {
                b.child(usage_meter(t, "context-usage", meter))
            })
            .when_some(cache, |b, meter| {
                b.child(usage_meter(t, "cache-hit", meter).ml_2())
            })
    }
}
