use super::{Icon, Theme, ui};
use gpui::{prelude::*, *};
use std::{f32::consts::FRAC_PI_2, time::Duration};

const SIZE: f32 = 15.;

// Critically damped so a quick pointer reversal can interrupt either transition.
fn transition(target: bool) -> SpringAnimation<bool> {
    SpringAnimation::new(SpringConfig::new(2500., 100., 1.))
        .to(target)
        .with_epsilon(0.01)
}

fn reveal(opacity: f32) -> Transformation {
    let scale = 0.78 + 0.22 * opacity;
    Transformation::scale(size(scale, scale)).with_alpha(opacity)
}

#[derive(IntoElement)]
pub(super) struct ActivityToggle {
    pub button: Stateful<Div>,
    pub title: AnyElement,
    pub icon: Icon,
    pub cycling: bool,
    pub expanded: bool,
    pub theme: Theme,
}

impl RenderOnce for ActivityToggle {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = Element::id(&self.button).unwrap();
        let hover = w.use_keyed_state(id, cx, |_, _| false);
        let hovered = *hover.read(cx);
        let t = self.theme;
        let expanded = self.expanded;
        let color = match self.icon {
            Icon::Close => t.bad,
            Icon::Check => t.good,
            _ => t.muted,
        };
        let slot = div().relative().size(px(SIZE)).flex_shrink_0().with_spring(
            "activity-hover",
            transition(hovered),
            move |slot, phase| {
                let amount = phase.clamp(0.0..=1.0).0;
                slot.when(amount < 1., |slot| {
                    if self.cycling {
                        slot.child(cycle(color, 1. - amount))
                    } else {
                        slot.child(
                            self.icon
                                .draw(SIZE)
                                .text_color(rgb(color))
                                .debug_selector(|| "activity-icon".into())
                                .with_transformation(reveal(1. - amount)),
                        )
                    }
                })
                .when(amount > 0., |slot| {
                    slot.child(arrow(t.ink, expanded, amount))
                })
            },
        );
        self.button
            .role(Role::Button)
            .cursor_pointer()
            .aria_expanded(expanded)
            .text_size(px(ui::LABEL))
            .hover(move |b| b.text_color(rgb(t.ink)))
            .active(|b| b.opacity(0.8))
            .on_hover(move |inside, _, cx| hover.write(cx, *inside))
            .child(slot)
            .child(self.title)
    }
}

fn arrow(color: u32, expanded: bool, opacity: f32) -> impl IntoElement {
    Icon::Down
        .draw(SIZE)
        .absolute()
        .top_0()
        .left_0()
        .text_color(rgb(color))
        .with_spring("activity-turn", transition(expanded), move |svg, turn| {
            let selector = if turn.0 == 1. {
                "activity-right"
            } else if turn.0 == 0. {
                "activity-down"
            } else {
                "activity-turning"
            };
            svg.debug_selector(move || selector.into())
                .with_transformation(reveal(opacity).with_rotation(radians(-FRAC_PI_2 * turn.0)))
        })
}

fn cycle(color: u32, opacity: f32) -> impl IntoElement {
    const ICONS: [(Icon, &str); 4] = [
        (Icon::Layers, "process-layers"),
        (Icon::Search, "process-search"),
        (Icon::Cpu, "process-cpu"),
        (Icon::BriefcaseBusiness, "process-briefcase"),
    ];
    const STEP_MS: u64 = 1200;
    const FADE_MS: f32 = 240.;
    div()
        .relative()
        .size(px(SIZE))
        .debug_selector(|| "process-cycle".into())
        .with_animation(
            "process-icons",
            Animation::new(Duration::from_millis(STEP_MS * ICONS.len() as u64))
                .repeat_synced()
                .with_max_fps(30.),
            move |el, phase| {
                let step = phase * ICONS.len() as f32;
                let index = step as usize;
                let remaining = (1. - step.fract()) * STEP_MS as f32;
                let blend = ease_in_out((1. - remaining / FADE_MS).max(0.));
                let layer = |i: usize, y: f32, alpha: f32| {
                    let (icon, selector) = ICONS[i % ICONS.len()];
                    icon.draw(SIZE)
                        .absolute()
                        .top_0()
                        .left_0()
                        .text_color(rgb(color))
                        .debug_selector(move || selector.into())
                        .with_transformation(
                            reveal(opacity)
                                .with_translation(point(px(0.), px(y)))
                                .with_alpha(alpha * opacity),
                        )
                };
                el.child(layer(index, -6. * blend, 1. - blend))
                    .when(blend > 0., |el| {
                        el.child(layer(index + 1, 6. * (1. - blend), blend))
                    })
            },
        )
}
