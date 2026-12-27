use super::{Icon, Theme, ui};
use gpui::{prelude::*, *};
use std::{
    f32::consts::{FRAC_PI_2, PI},
    time::Duration,
};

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

pub(super) enum ToggleIcon {
    Workspace(String),
    Activity(Icon),
    Cycle,
}

#[derive(IntoElement)]
pub(super) struct HoverToggle {
    pub button: Stateful<Div>,
    pub title: AnyElement,
    pub icon: ToggleIcon,
    pub expanded: bool,
    pub theme: Theme,
}

impl RenderOnce for HoverToggle {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = Element::id(&self.button).unwrap();
        let hover = w.use_keyed_state(id, cx, |_, _| false);
        let hovered = *hover.read(cx);
        let t = self.theme;
        let expanded = self.expanded;
        let size = if matches!(self.icon, ToggleIcon::Workspace(_)) {
            17.
        } else {
            SIZE
        };
        let (name, show_arrow, right, icon) = match &self.icon {
            ToggleIcon::Workspace(_) => (
                "workspace",
                hovered,
                !expanded,
                Some(if expanded {
                    Icon::FolderOpen
                } else {
                    Icon::Folder
                }),
            ),
            ToggleIcon::Activity(icon) => ("activity", hovered, expanded, Some(*icon)),
            ToggleIcon::Cycle => ("activity", hovered, expanded, None),
        };
        let slot = div().relative().size(px(size)).flex_shrink_0().with_spring(
            "toggle-hover",
            transition(show_arrow),
            move |slot, phase| {
                let amount = phase.clamp(0.0..=1.0).0;
                slot.when(amount < 1., |slot| {
                    let Some(icon) = icon else {
                        return slot.child(cycle(t.muted, 1. - amount));
                    };
                    let color = match icon {
                        Icon::Close => t.bad,
                        Icon::Check => t.good,
                        _ => t.muted,
                    };
                    slot.child(
                        icon.draw(size)
                            .text_color(rgb(color))
                            .debug_selector(move || format!("{name}-icon"))
                            .with_transformation(reveal(1. - amount)),
                    )
                })
                .when(amount > 0., |slot| {
                    slot.child(div().absolute().inset_0().child(chevron(
                        name,
                        t.ink,
                        size,
                        Turn::Branch(right),
                        amount,
                    )))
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
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .on_hover(move |inside, _, cx| hover.write(cx, *inside))
            .child(match self.icon {
                ToggleIcon::Workspace(path) => div()
                    .id("workspace-path")
                    .flex_shrink_0()
                    .tooltip(ui::hint(t, path))
                    .child(slot)
                    .into_any_element(),
                _ => slot.into_any_element(),
            })
            .child(self.title)
    }
}

enum Turn {
    Branch(bool),
    Menu(bool),
}

fn chevron(
    name: impl std::fmt::Display + Clone + 'static,
    color: u32,
    size: f32,
    turn: Turn,
    opacity: f32,
) -> impl IntoElement {
    let (target, angle, direction) = match turn {
        Turn::Branch(right) => (right, -FRAC_PI_2, "right"),
        Turn::Menu(open) => (open, PI, "up"),
    };
    Icon::Down.draw(size).text_color(rgb(color)).with_spring(
        "arrow-turn",
        transition(target),
        move |svg, turn| {
            let state = match turn.0 {
                0. => "down",
                1. => direction,
                _ => "turning",
            };
            svg.when(opacity > 0., |svg| {
                let name = name.clone();
                svg.debug_selector(move || format!("{name}-{state}"))
            })
            .with_transformation(reveal(opacity).with_rotation(radians(angle * turn.0)))
        },
    )
}

pub(super) fn branch_arrow(color: u32, size: f32, expanded: bool) -> impl IntoElement {
    chevron("branch", color, size, Turn::Branch(!expanded), 1.)
}

pub(super) fn menu_arrow(color: u32, size: f32, open: bool) -> impl IntoElement {
    chevron("menu", color, size, Turn::Menu(open), 1.)
}

#[derive(IntoElement)]
pub(super) struct HoverMenu {
    pub button: Stateful<Div>,
    pub open: bool,
    pub theme: Theme,
    pub hover_group: Option<&'static str>,
}

impl RenderOnce for HoverMenu {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = Element::id(&self.button).unwrap();
        let hover = w.use_keyed_state(id.clone(), cx, |_, _| false);
        let highlighted = self.open || *hover.read(cx);
        let t = self.theme;
        let slot = div()
            .size(px(ui::LABEL))
            .flex_shrink_0()
            .when_some(self.hover_group.filter(|_| !self.open), |slot, group| {
                slot.invisible().group_hover(group, |s| s.visible())
            });
        let slot = slot.with_spring("menu-hover", transition(highlighted), move |slot, phase| {
            let opacity = 0.6 + 0.4 * phase.clamp(0.0..=1.0).0;
            slot.child(chevron(
                id.clone(),
                t.ink,
                ui::LABEL,
                Turn::Menu(self.open),
                opacity,
            ))
        });
        self.button
            .role(Role::Button)
            .cursor_pointer()
            .when(self.hover_group.is_none(), |b| b.rounded(px(ui::RADIUS)))
            .when(self.open, |b| b.bg(rgb(t.selected)))
            .hover(move |b| b.text_color(rgb(t.ink)))
            .active(|b| b.opacity(0.8))
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .on_hover(move |inside, _, cx| hover.write(cx, *inside))
            .child(slot)
    }
}

pub(super) fn cycle(color: u32, opacity: f32) -> impl IntoElement {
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
