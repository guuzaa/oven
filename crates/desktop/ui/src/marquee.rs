//! A single-line label. Keep GPUI's ellipsized layout for the entire animation.
use crate::{Theme, hint};
use gpui::{
    App, Bounds, ContentMask, DispatchPhase, Element, ElementId, GlobalElementId, Hitbox,
    HitboxBehavior, InspectorElementId, InteractiveText, LayoutId, LineLayout, MouseExitEvent,
    MouseMoveEvent, Pixels, Role, SharedString, StyledText, Task, TextOverflow, Window, point,
    prelude::*, px,
};
use std::{
    cell::Cell,
    panic::Location,
    rc::Rc,
    time::{Duration, Instant},
};

const DELAY: f32 = 0.5;
const HOLD: f32 = 1.5;
const RESET: f32 = 0.28;
const REPLAY: f32 = 2.5;
const EXIT: f32 = 0.15;
const SPEED: f32 = 36.;
const MAX_SPEED: f32 = 90.;
const FADE: f32 = 10.;

#[derive(IntoElement)]
pub struct MarqueeText {
    theme: Theme,
    label: SharedString,
    id: ElementId,
}

impl Theme {
    /// Use inside a single-line truncating container. Give repeated rows distinct IDs.
    #[track_caller]
    pub fn marquee(self, label: impl Into<SharedString>) -> MarqueeText {
        let mut label = label.into();
        if label.contains(['\n', '\r']) {
            label = label.replace(['\n', '\r'], " ").into();
        }
        MarqueeText {
            theme: self,
            label,
            id: ElementId::CodeLocation(*Location::caller()),
        }
    }
}

impl RenderOnce for MarqueeText {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { theme, label, id } = self;
        let text = StyledText::new(label.clone());
        if cx.reduce_motion() {
            let layout = text.layout().clone();
            return InteractiveText::new(id, text)
                .tooltip(move |_, w, cx| {
                    (layout.text() != label.as_str()).then(|| hint(theme, label.clone())(w, cx))
                })
                .into_any_element();
        }
        Line { id, label, text }.into_any_element()
    }
}

struct Line {
    id: ElementId,
    label: SharedString,
    text: StyledText,
}

struct Playback {
    label: SharedString,
    started: Instant,
    leaving: Option<f32>,
    offset: f32,
    wake: Option<(Instant, Task<()>)>,
}

fn back(start: f32, t: f32) -> f32 {
    start * (1. - t.clamp(0., 1.)).powi(3)
}

// Return the translation and the time until the next visible change.
fn frame(elapsed: f32, distance: f32) -> (f32, f32) {
    if elapsed < DELAY {
        return (0., DELAY - elapsed);
    }
    let speed = (distance / 10.).clamp(SPEED, MAX_SPEED);
    let travel = distance / speed;
    let cycle = travel + HOLD + RESET + REPLAY;
    let t = (elapsed - DELAY) % cycle;
    if t < travel {
        (speed * t, 0.)
    } else if t < travel + HOLD {
        (distance, travel + HOLD - t)
    } else if t < travel + HOLD + RESET {
        (back(distance, (t - travel - HOLD) / RESET), 0.)
    } else {
        (0., cycle - t)
    }
}

impl Playback {
    fn schedule(&mut self, now: Instant, wait: f32, w: &Window, cx: &mut App) {
        if wait <= 0. {
            self.wake = None;
            w.request_animation_frame();
            return;
        }
        let delay = Duration::from_secs_f32(wait).max(Duration::from_millis(1));
        // Resizing can change the next deadline while stopped at the end.
        if self.wake.as_ref().is_some_and(|(until, _)| {
            *until > now && *until <= now + delay + Duration::from_millis(1)
        }) {
            return;
        }
        let timer = cx.background_executor().timer(delay);
        let view = w.current_view();
        let task = cx.spawn(async move |cx| {
            timer.await;
            cx.update(|cx| cx.notify(view));
        });
        self.wake = Some((now + delay, task));
    }
}

impl Element for Line {
    type RequestLayoutState = ();
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }
    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn a11y_role(&self) -> Option<Role> {
        Some(Role::Label)
    }

    fn write_a11y_info(&self, node: &mut gpui::accesskit::Node) {
        node.set_value(self.label.to_string());
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        w: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        self.text.request_layout(None, inspector, w, cx)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) -> Option<Hitbox> {
        self.text.prepaint(None, inspector, bounds, state, w, cx);
        let layout = self.text.layout();
        // An ellipsis can replace a suffix of exactly three UTF-8 bytes.
        (bounds.size.width > px(0.)
            && (layout.len() != self.label.len() || layout.text() != self.label.as_str()))
        .then(|| w.insert_hitbox(bounds, HitboxBehavior::Normal))
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut (),
        hit: &mut Option<Hitbox>,
        w: &mut Window,
        cx: &mut App,
    ) {
        if let Some(hit) = hit.take() {
            let moving = w.with_element_state(id.unwrap(), |state: Option<Hover>, w| {
                let mut state = state.unwrap_or_default();
                let hovered = state.track(hit, w, cx);
                let (moving, playback) = self.animate(state.playback, hovered, bounds, w, cx);
                state.playback = playback;
                (moving, state)
            });
            if moving {
                return;
            }
        }
        self.text
            .paint(None, inspector, bounds, state, &mut (), w, cx);
    }
}

#[derive(Default)]
struct Hover {
    // GPUI retains the last mouse position when the pointer leaves a window.
    exited: Rc<Cell<bool>>,
    playback: Option<Playback>,
}

impl Hover {
    fn track(&self, hit: Hitbox, w: &mut Window, cx: &App) -> bool {
        let view = w.current_view();
        let hovered = !self.exited.get() && hit.is_hovered(w) && !cx.has_active_drag();
        let exited = self.exited.clone();
        w.on_mouse_event(move |_: &MouseMoveEvent, phase, w, cx| {
            if phase == DispatchPhase::Capture {
                exited.set(false);
                if hovered != (hit.is_hovered(w) && !cx.has_active_drag()) {
                    cx.notify(view);
                }
            }
        });
        if hovered {
            let exited = self.exited.clone();
            w.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    exited.set(true);
                    cx.notify(view);
                }
            });
        }
        hovered
    }
}

impl Line {
    fn animate(
        &self,
        state: Option<Playback>,
        hovered: bool,
        bounds: Bounds<Pixels>,
        w: &mut Window,
        cx: &mut App,
    ) -> (bool, Option<Playback>) {
        let now = cx.background_executor().now();
        let mut play = match state.filter(|s| s.label == self.label) {
            Some(s) => s,
            None if hovered => Playback {
                label: self.label.clone(),
                started: now,
                leaving: None,
                offset: 0.,
                wake: None,
            },
            None => return (false, None),
        };
        if hovered == play.leaving.is_some() {
            play.started = now;
            play.leaving = (!hovered).then_some(play.offset);
            play.wake = None;
        }
        let elapsed = now.saturating_duration_since(play.started).as_secs_f32();
        if !hovered && (elapsed >= EXIT || play.offset == 0.) {
            return (false, None);
        }
        let style = w.text_style();
        let size = style.font_size.to_pixels(w.rem_size());
        let line = w.text_system().layout_line(
            self.label.clone(),
            size,
            &[style.to_run(self.label.len())],
            None,
        );
        let distance = f32::from(line.width - bounds.size.width);
        if distance <= 0. {
            return (false, None);
        }
        let (offset, wait) = match play.leaving {
            Some(from) => (back(from, elapsed / EXIT), 0.),
            None => frame(elapsed, distance),
        };
        play.offset = offset.min(distance);
        play.schedule(now, wait, w, cx);
        if play.offset > 0. {
            // Paths with a leading ellipsis initially show the file name.
            let offset = if matches!(style.text_overflow, Some(TextOverflow::TruncateStart(_))) {
                distance - play.offset
            } else {
                play.offset
            };
            w.paint_layer(|w| paint_line(&line, bounds, offset, w));
        }
        (play.offset > 0., Some(play))
    }
}

// Fade glyphs rather than overlaying a guessed background on selected or hovered rows.
fn paint_line(line: &LineLayout, bounds: Bounds<Pixels>, offset: f32, w: &mut Window) {
    let color = w.text_style().color;
    let width = f32::from(bounds.size.width);
    let remaining = f32::from(line.width) - width - offset;
    let baseline = (bounds.size.height + line.ascent - line.descent) / 2.;
    let origin = bounds.origin + point(px(-offset), baseline);
    w.with_content_mask(Some(ContentMask { bounds }), |w| {
        for run in &line.runs {
            for glyph in &run.glyphs {
                let pos = origin + glyph.position;
                if pos.x < bounds.left() - line.font_size * 2. || pos.x > bounds.right() {
                    continue;
                }
                if glyph.is_emoji {
                    let _ = w.paint_emoji(pos, run.font_id, glyph.id, line.font_size);
                } else {
                    let x = f32::from(pos.x - bounds.left() + line.font_size * 0.3);
                    let edge =
                        (x + (FADE - offset).max(0.)).min(width - x + (FADE - remaining).max(0.));
                    let alpha = (edge / FADE).clamp(0., 1.);
                    let _ = w.paint_glyph(
                        pos,
                        run.font_id,
                        glyph.id,
                        line.font_size,
                        color.opacity(alpha),
                    );
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{back, frame};

    fn near(value: f32, expected: f32) {
        assert!((value - expected).abs() < 0.001, "{value} != {expected}");
    }

    #[test]
    fn marquee_waits_scrolls_holds_returns_and_replays() {
        let at = |seconds| frame(seconds, 72.);
        assert_eq!(at(0.), (0., 0.5));
        assert_eq!(at(1.5), (36., 0.));
        assert_eq!(at(2.5), (72., 1.5));
        assert_eq!(at(3.5), (72., 0.5));
        near(at(4.14).0, 9.);
        assert_eq!(at(5.).0, 0.);
        near(at(5.).1, 1.78);
        near(at(7.78).0, 36.);
        near(back(36., 0.5), 4.5);
        near(back(36., 1.), 0.);
    }

    #[test]
    fn marquee_limits_speed_for_long_paths() {
        assert_eq!(frame(1.5, 600.), (60., 0.));
        assert_eq!(frame(1.5, 3000.), (90., 0.));
    }
}
