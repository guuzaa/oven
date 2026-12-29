use super::Drag;
use gpui::{
    Along, App, Axis, DispatchPhase, HitboxId, KeyDownEvent, Pixels, ScrollDelta, ScrollEvent,
    Window, ease_in_out, px,
};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

const SCROLL_DURATION: Duration = Duration::from_millis(180);
const EASE_SECONDS: f32 = 0.055;
const LIST_LINE_HEIGHT: f32 = 20.;

pub(super) enum Wheel {
    List,
    Absolute(Pixels),
}

#[derive(Clone, Copy)]
pub(super) enum Motion {
    Jump {
        start: Instant,
        press: Pixels,
        from: f32,
        target: f32,
    },
    Wheel {
        last: Instant,
        position: Pixels,
        remaining: Pixels,
    },
}

pub(super) enum Step {
    Seek(f32),
    // Row-based terminals need the accumulated position. Virtual lists need
    // the delta because their estimated total height changes as rows appear.
    Wheel { position: Pixels, distance: Pixels },
}

#[derive(Default)]
pub(super) struct Interaction {
    pub drag: Cell<Option<Drag>>,
    pub motion: Cell<Option<Motion>>,
    scheduled: Cell<bool>,
}

impl Interaction {
    pub fn listen(
        self: &Rc<Self>,
        viewport: HitboxId,
        axis: Axis,
        offset: Pixels,
        max: Pixels,
        wheel: Wheel,
        w: &mut Window,
    ) {
        let line_height = match wheel {
            Wheel::List => px(LIST_LINE_HEIGHT),
            Wheel::Absolute(height) => height,
        };
        let view = w.current_view();
        let state = self.clone();
        // Children register first and can consume the wheel event before
        // GPUI applies its immediate scroll in the bubble phase.
        w.on_mouse_event(move |e: &ScrollEvent, phase, w, cx| {
            if phase != DispatchPhase::Capture || !viewport.should_handle_scroll(w) {
                return;
            }
            let previous = state.motion.take();
            let ScrollDelta::Lines(lines) = e.delta else {
                return;
            };
            let delta = lines.along(axis);
            if cx.reduce_motion() || delta == 0. || lines.along(axis.invert()).abs() > delta.abs() {
                return;
            }
            cx.stop_propagation();
            if state.drag.get().is_some() {
                return;
            }
            let distance = line_height * -delta;
            let now = cx.background_executor().now();
            let (last, position, pending) = match previous {
                Some(Motion::Wheel {
                    last,
                    position,
                    remaining,
                }) if (remaining < px(0.)) == (distance < px(0.)) => (last, position, remaining),
                _ => (now, offset, px(0.)),
            };
            // Virtual rows can change the estimated range between two events.
            // Only ListState knows how much of a relative step fits at the edge.
            let remaining = match wheel {
                Wheel::List => pending + distance,
                Wheel::Absolute(_) => (pending + distance).clamp(-position, max - position),
            };
            if remaining != px(0.) {
                state.motion.set(Some(Motion::Wheel {
                    last,
                    position,
                    remaining,
                }));
                cx.notify(view);
            }
        });
    }

    pub fn animate(self: &Rc<Self>, w: &mut Window, seek: impl Fn(Step, &mut App) + 'static) {
        let keys = self.clone();
        w.on_key_event(move |_: &KeyDownEvent, _, _, _| keys.motion.set(None));
        if self.scheduled.replace(true) {
            return;
        }
        let view = w.current_view();
        let weak = Rc::downgrade(self);
        // Apply the offset before layout so the content and thumb move in the same frame.
        w.on_next_frame(move |_, cx| {
            let Some(state) = weak.upgrade() else { return };
            state.scheduled.set(false);
            let Some(motion) = state.motion.take() else {
                return;
            };
            let now = cx.background_executor().now();
            let step = match motion {
                Motion::Jump {
                    start,
                    from,
                    target,
                    ..
                } => {
                    let elapsed = now.saturating_duration_since(start);
                    let fraction = if cx.reduce_motion() || elapsed >= SCROLL_DURATION {
                        target
                    } else {
                        state.motion.set(Some(motion));
                        let t = ease_in_out(elapsed.as_secs_f32() / SCROLL_DURATION.as_secs_f32());
                        from + (target - from) * t
                    };
                    if let Some(mut drag) = state.drag.get() {
                        drag.fraction = fraction;
                        state.drag.set(Some(drag));
                    }
                    Step::Seek(fraction)
                }
                Motion::Wheel {
                    last,
                    position,
                    remaining,
                } => {
                    let elapsed = now.saturating_duration_since(last).as_secs_f32();
                    let mut rest = remaining * (-elapsed / EASE_SECONDS).exp();
                    if cx.reduce_motion() || rest.abs() < px(0.5) {
                        rest = px(0.);
                    }
                    let distance = remaining - rest;
                    let position = position + distance;
                    if rest != px(0.) {
                        state.motion.set(Some(Motion::Wheel {
                            last: now,
                            position,
                            remaining: rest,
                        }));
                    }
                    Step::Wheel { position, distance }
                }
            };
            seek(step, cx);
            cx.notify(view);
        });
    }
}
