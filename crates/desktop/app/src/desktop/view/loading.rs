use super::*;
use std::f32::consts::TAU;

const RING_STROKE: f32 = 2.;
pub(super) const UPDATE_SIZE: f32 = 16.;

// GPUI updates only the sprite between presents. All visible indicators
// share the scene clock and respect the system's reduced-motion setting.
pub(super) fn spinner(t: Theme, size: f32) -> Svg {
    Icon::LoaderCircle
        .draw(size)
        .text_color(rgb(t.accent))
        .with_timed_transformation(
            TimedTransformation::rotation(Duration::from_millis(900), Default::default())
                .with_max_fps(30.),
        )
}

pub(super) fn progress_ring(size: f32, color: u32, progress: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, w, _| {
            let color = rgb(color);
            let track = if progress >= 1. {
                color
            } else {
                color.opacity(0.25)
            };
            w.paint_quad(
                outline(bounds, track, BorderStyle::Solid)
                    .corner_radii(px(size / 2.))
                    .border_widths(px(RING_STROKE)),
            );
            if progress <= 0. || progress >= 1. {
                return;
            }
            let center = bounds.center();
            let radius = px((size - RING_STROKE) / 2.);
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
    .size(px(size))
    .flex_shrink_0()
}

pub(super) fn download_progress(row: Stateful<Div>, t: Theme, percent: u8) -> Stateful<Div> {
    row.aria_min_numeric_value(0.)
        .aria_max_numeric_value(100.)
        .aria_numeric_value(f64::from(percent))
        .aria_value(format!("{percent}%"))
        .child(progress_ring(
            UPDATE_SIZE,
            t.accent,
            f32::from(percent) / 100.,
        ))
}

fn pulse(element: Div, cx: &App) -> AnyElement {
    if cx.reduce_motion() {
        return element.into_any_element();
    }
    element
        .with_animation(
            "loading-pulse",
            Animation::new(Duration::from_millis(1400))
                .repeat_synced()
                .with_max_fps(24.),
            |el, phase| el.opacity(0.78 - 0.22 * (TAU * phase).cos()),
        )
        .into_any_element()
}

impl Desktop {
    pub(super) fn startup_surface(&self, cx: &App) -> Div {
        let t = self.theme;
        let page = div().size_full().relative();
        #[cfg(target_os = "macos")]
        let page = page.when_some(self.glass.as_ref(), |page, glass| {
            page.child(div().absolute().inset_0().child(glass.clone()))
                .child(div().absolute().inset_0().bg(t.glass_tint()))
        });
        page.child(
            column()
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(MouseButton::Left, ui::drag_titlebar)
                .items_center()
                .justify_center()
                .child(pulse(
                    div().debug_selector(|| "startup-logo".into()).child(
                        div()
                            .id("oven-logo")
                            .aria_label("Oven")
                            .child(Icon::Oven.draw(64.).text_color(rgb(t.ink))),
                    ),
                    cx,
                )),
        )
    }

    pub(super) fn loading_session(&self, w: &Window, cx: &App) -> Div {
        let t = self.theme;
        let line = |width| {
            div()
                .w(relative(width))
                .h(px(12.))
                .rounded_full()
                .bg(rgb(t.selected))
        };
        let body = column()
            .w_full()
            .max_w(px(ui::CONTENT))
            .gap_3()
            .child(
                bar().justify_end().child(
                    div()
                        .w(relative(0.48))
                        .h(px(42.))
                        .rounded(px(20.))
                        .bg(rgb(t.bubble)),
                ),
            )
            .child(div().h(px(12.)))
            .child(line(0.87))
            .child(line(0.94))
            .child(line(0.56));
        let header = self
            .panel_header(w)
            .on_mouse_down(MouseButton::Left, ui::drag_titlebar)
            .child(
                div()
                    .ml_2()
                    .w(px(128.))
                    .h(px(12.))
                    .rounded_full()
                    .id("loading-title")
                    .aria_label(self.t(Key::LoadingSession))
                    .debug_selector(|| "loading-title".into())
                    .bg(rgb(t.selected)),
            );
        let skeleton = column()
            .w_full()
            .child(header)
            .child(column().p_6().items_center().child(body));
        column()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgb(t.page))
            .debug_selector(|| "session-skeleton".into())
            .child(pulse(skeleton, cx))
    }
}
