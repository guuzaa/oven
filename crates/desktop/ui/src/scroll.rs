//! Overlay scroll indicators leave the content's layout and row indices intact.
mod area;
mod motion;
pub use area::{ScrollArea, Scrollable, horizontal_scrollbar, list_with_scrollbar};
use motion::{Interaction, Motion, Step};

use gpui::{
    Along, App, Axis, Bounds, CursorStyle, DispatchPhase, ElementId, Hitbox, HitboxBehavior,
    HitboxId, ListOffset, ListState, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Task, Window, ease_in_out, fill, point, px, size,
};
use std::{
    rc::Rc,
    time::{Duration, Instant},
};

const WIDTH: f32 = 4.;
const INSET: f32 = 3.;
const HIT_WIDTH: f32 = WIDTH + 2. * INSET;
const TRACK_PADDING: f32 = 1.;
const MIN_LENGTH: f32 = 24.;
const HOLD: Duration = Duration::from_millis(800);
const TRANSITION: Duration = Duration::from_millis(120);
const LIST_LINE_HEIGHT: f32 = 20.;
const DRAG_THRESHOLD: f32 = 2.;

// Single-line fields have 2 px below the text. Widen upward only on hover.
const FIELD_THICKNESS: f32 = 2.;
const FIELD_HIT_HEIGHT: f32 = 4.;

fn thumb(
    bounds: Bounds<Pixels>,
    axis: Axis,
    offset: Pixels,
    max: Pixels,
) -> Option<Bounds<Pixels>> {
    let viewport = bounds.size.along(axis);
    let track = viewport - px(2. * INSET);
    if max <= px(0.) || track <= px(WIDTH) || bounds.size.along(axis.invert()) < px(WIDTH + INSET) {
        return None;
    }
    let fraction = viewport / (viewport + max);
    let length = (track * fraction).max(px(MIN_LENGTH).min(track * 0.8));
    let start =
        bounds.origin.along(axis) + px(INSET) + (track - length) * (offset / max).clamp(0., 1.);
    Some(match axis {
        Axis::Vertical => Bounds::new(
            point(bounds.right() - px(INSET + WIDTH), start),
            size(px(WIDTH), length),
        ),
        Axis::Horizontal => Bounds::new(
            point(start, bounds.bottom() - px(FIELD_THICKNESS)),
            size(length, px(FIELD_THICKNESS)),
        ),
    })
}

#[derive(Clone, Copy)]
struct Drag {
    grab: Pixels,
    length: Pixels,
    fraction: f32,
}

impl Drag {
    fn move_to(&mut self, position: Pixels, track_length: Pixels) {
        let travel = track_length - self.length;
        if travel > px(0.) {
            self.fraction = ((position - self.grab) / travel).clamp(0., 1.);
        }
    }
}

#[derive(Default)]
struct Transition {
    start: Option<Instant>,
    from: f32,
    target: f32,
}

impl Transition {
    fn sample(&mut self, target: f32, now: Instant, snap: bool) -> f32 {
        if snap {
            self.start = None;
            self.target = target;
            return target;
        }
        let mut value = self.target;
        if let Some(start) = self.start {
            let elapsed = now.saturating_duration_since(start);
            if elapsed < TRANSITION {
                let t = ease_in_out(elapsed.as_secs_f32() / TRANSITION.as_secs_f32());
                value = self.from + (self.target - self.from) * t;
            } else {
                self.start = None;
            }
        }
        if self.target != target {
            self.start = (value != target).then_some(now);
            self.from = value;
            self.target = target;
        }
        value
    }
}

#[derive(Default)]
struct Visibility {
    interaction: Rc<Interaction>,
    active: bool,
    position: Option<(Pixels, Pixels)>,
    hide: Option<(Instant, Task<()>)>,
    expansion: Transition,
    opacity: Transition,
}

impl Visibility {
    fn update(
        &mut self,
        bar: &Scrollbar,
        hovered: bool,
        over_thumb: bool,
        w: &Window,
        cx: &mut App,
    ) -> (f32, f32) {
        let (offset, max) = (bar.offset, bar.max);
        let previous = self.position.replace((offset, max));
        let now = cx.background_executor().now();
        let dragging = self.interaction.drag.get().is_some();
        let released = self.active && !dragging;
        self.active = dragging;
        // Streaming content can grow while the reader stays pinned to the end.
        if dragging {
            self.hide = None;
        } else if released
            || previous.is_some_and(|(old, limit)| old != offset && (old < limit || offset < max))
        {
            let timer = cx.background_executor().timer(HOLD);
            let view = w.current_view();
            let task = cx.spawn(async move |cx| {
                timer.await;
                cx.update(|cx| cx.notify(view));
            });
            self.hide = Some((now + HOLD, task));
        }
        let visible = self.hide.as_ref().is_some_and(|(until, _)| *until > now);
        let alpha = if over_thumb || dragging {
            0.68
        } else if visible || hovered {
            0.43
        } else if bar.axis == Axis::Horizontal {
            0.28
        } else {
            0.
        };
        let snap = cx.reduce_motion();
        let expansion = self
            .expansion
            .sample(f32::from(hovered || dragging), now, snap);
        let opacity = self.opacity.sample(alpha, now, snap);
        if self.expansion.start.is_some() || self.opacity.start.is_some() {
            w.request_animation_frame();
        }
        (expansion, opacity)
    }
}

pub fn scroll_list_by(list: &ListState, mut distance: Pixels) {
    if distance == px(0.) {
        return;
    }
    let mut top = list.logical_scroll_top();
    if top.offset_in_item < px(0.) {
        // Jumps leave room for the header. GPUI 0.3 seeks forward from
        // the row start even if a small down-step still ends above it.
        let target = top.offset_in_item + distance;
        if distance > px(0.) && target <= px(0.) {
            top.offset_in_item = target;
            list.scroll_to(top);
            return;
        }
        top.offset_in_item = px(0.);
        list.scroll_to(top);
        distance = target;
    }
    list.scroll_by(distance);
}

// GPUI counts unmeasured rows as zero pixels. Until all rows are measured,
// estimate progress from the fractional row indices at the viewport edges.
fn list_range(list: &ListState, bottom: Pixels) -> (Pixels, Pixels, Option<Pixels>) {
    let viewport = list.viewport_bounds();
    let offset = -list.scroll_px_offset_for_scrollbar().y;
    let count = list.item_count();
    let top = list.logical_scroll_top();
    if list.is_scrolled_to_end().is_some() || count == 0 {
        let max = list.max_offset_for_scrollbar().y;
        // The transcript extends behind the composer with bottom padding,
        // which GPUI excludes from max_offset_for_scrollbar.
        let max = if max > px(0.) {
            max + (viewport.bottom() - bottom)
        } else {
            list.bounds_for_item(count.saturating_sub(1))
                .map_or(px(0.), |last| offset + last.bottom() - bottom)
        };
        return (offset, max, None);
    }
    let mut lo = top.item_ix;
    let mut hi = count;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if list
            .bounds_for_item(mid)
            .is_some_and(|row| row.bottom() < bottom)
        {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    let position = |i: usize, y: Pixels| {
        let fraction = list.bounds_for_item(i).map_or(0., |row| {
            ((y - row.top()) / row.size.height.max(px(1.))).clamp(0., 1.)
        });
        i as f32 + fraction
    };
    let start = position(top.item_ix, viewport.top());
    let end = position(lo, bottom);
    if end <= start {
        return (offset, list.max_offset_for_scrollbar().y, None);
    }
    let row_height = (bottom - viewport.top()) / (end - start);
    (
        row_height * start,
        row_height * (count as f32 - end + start),
        Some(row_height),
    )
}

pub struct Scrollbar {
    id: ElementId,
    axis: Axis,
    bounds: Bounds<Pixels>,
    offset: Pixels,
    max: Pixels,
    estimated_row: Option<Pixels>,
    track: Option<(Hitbox, Bounds<Pixels>, HitboxId)>,
}

impl Scrollbar {
    pub fn new(
        id: ElementId,
        bounds: Bounds<Pixels>,
        offset: Pixels,
        max: Pixels,
        w: &mut Window,
    ) -> Self {
        Self::for_axis(id, bounds, Axis::Vertical, offset, max, w)
    }

    fn for_axis(
        id: ElementId,
        bounds: Bounds<Pixels>,
        axis: Axis,
        offset: Pixels,
        max: Pixels,
        w: &mut Window,
    ) -> Self {
        let track = thumb(bounds, axis, offset, max).map(|rect| {
            let mut track = bounds;
            match axis {
                Axis::Vertical => {
                    track.size.width = track.size.width.min(px(HIT_WIDTH));
                    track.origin.x = bounds.right() - track.size.width;
                }
                Axis::Horizontal => {
                    track.size.height = px(FIELD_HIT_HEIGHT);
                    track.origin.y = bounds.bottom() - track.size.height;
                }
            }
            let viewport = w.insert_hitbox(bounds, HitboxBehavior::Normal);
            (
                w.insert_hitbox(track, HitboxBehavior::Normal),
                rect,
                viewport.id,
            )
        });
        Self {
            id,
            axis,
            bounds,
            offset,
            max,
            estimated_row: None,
            track,
        }
    }

    pub fn list(id: ElementId, bounds: Bounds<Pixels>, list: &ListState, w: &mut Window) -> Self {
        let (offset, max, estimated_row) = list_range(list, bounds.bottom());
        Self {
            estimated_row,
            ..Self::new(id, bounds, offset, max, w)
        }
    }

    pub fn paint_list(
        &self,
        list: ListState,
        w: &mut Window,
        cx: &mut App,
        changed: impl Fn(&mut App) + Clone + 'static,
    ) {
        let estimated = self.estimated_row;
        let max = self.max;
        self.paint_inner(w, cx, px(LIST_LINE_HEIGHT), move |step, cx| {
            let fraction = match step {
                Step::Wheel { distance, .. } => {
                    if distance < px(0.) || !list.is_following_tail() {
                        scroll_list_by(&list, distance);
                        changed(cx);
                    }
                    return;
                }
                Step::Seek(fraction) => fraction,
            };
            if fraction <= 0. {
                list.scroll_to(ListOffset::default());
            } else if fraction >= 1. {
                list.scroll_to_end();
            } else if let Some(height) = estimated {
                // Pixel offsets cannot seek across rows GPUI hasn't laid out yet.
                let index = fraction * (max / height);
                let item_ix = index as usize;
                let height = list
                    .bounds_for_item(item_ix)
                    .map_or(height, |row| row.size.height);
                list.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item: height * index.fract(),
                });
            } else {
                list.set_offset_from_scrollbar(point(px(0.), -max * fraction));
            }
            changed(cx);
        });
    }

    pub fn paint(
        &self,
        w: &mut Window,
        cx: &mut App,
        line_height: Pixels,
        seek: impl Fn(f32, &mut App) + Clone + 'static,
    ) {
        let max = self.max;
        self.paint_inner(w, cx, line_height, move |step, cx| {
            let fraction = match step {
                Step::Seek(fraction) => fraction,
                Step::Wheel { position, .. } => (position / max).clamp(0., 1.),
            };
            seek(fraction, cx);
        });
    }

    fn paint_inner(
        &self,
        w: &mut Window,
        cx: &mut App,
        line_height: Pixels,
        seek: impl Fn(Step, &mut App) + Clone + 'static,
    ) {
        let Some((track, mut rect, viewport)) = self.track.clone() else {
            return;
        };
        let (offset, max) = (self.offset, self.max);
        let hovered = track.is_hovered(w);
        let axis = self.axis;
        let hit = Bounds::new(
            track.origin.apply_along(axis, |_| rect.origin.along(axis)),
            track.size.apply_along(axis, |_| rect.size.along(axis)),
        );
        let over_thumb = hovered && hit.contains(&w.mouse_position());
        let (expansion, opacity, interaction) = w.with_global_id(self.id.clone(), |id, w| {
            w.with_element_state(id, |state: Option<Visibility>, w| {
                let mut state = state.unwrap_or_default();
                let (expansion, opacity) = state.update(self, hovered, over_thumb, w, cx);
                ((expansion, opacity, state.interaction.clone()), state)
            })
        });
        // Keep the grabbed point under the pointer while virtual rows are measured.
        let length = track.size.along(axis) - px(2. * INSET);
        let origin = track.origin.along(axis) + px(INSET);
        if let Some(d) = interaction.drag.get() {
            let thumb_length = d.length.min(length);
            rect.size = rect.size.apply_along(axis, |_| thumb_length);
            rect.origin = rect
                .origin
                .apply_along(axis, |_| origin + (length - thumb_length) * d.fraction);
            w.set_window_cursor_style(CursorStyle::ClosedHand);
        } else if over_thumb {
            w.set_cursor_style(CursorStyle::OpenHand, &track);
        } else {
            w.set_cursor_style(CursorStyle::PointingHand, &track);
        }
        let color = w.text_style().color;
        if expansion > 0. {
            let cross = axis.invert();
            w.paint_quad(
                fill(track.bounds, color.opacity(0.12 * expansion))
                    .corner_radii(track.size.along(cross) * 0.5),
            );
            match axis {
                Axis::Vertical => {
                    let wide = track.size.width - px(2. * TRACK_PADDING);
                    rect.size.width += (wide - rect.size.width) * expansion;
                    rect.origin.x = track.center().x - rect.size.width * 0.5;
                }
                Axis::Horizontal => {
                    rect.size.height += (track.size.height - rect.size.height) * expansion;
                    rect.origin.y = track.bottom() - rect.size.height;
                }
            }
        }
        if opacity > 0. {
            w.paint_quad(
                fill(rect, color.opacity(opacity))
                    .corner_radii(rect.size.along(axis.invert()) * 0.5),
            );
        }
        let view = w.current_view();
        interaction.listen(viewport, axis, offset, max, line_height, w);
        if interaction.motion.get().is_some() {
            interaction.animate(w, seek.clone());
        }
        let start = interaction.clone();
        let jump = seek.clone();
        let id = track.id;
        let bounds = self.bounds;
        w.on_mouse_event(move |e: &MouseDownEvent, phase, w, cx| {
            if phase != DispatchPhase::Capture
                || e.button != MouseButton::Left
                || !bounds.contains(&e.position)
            {
                return;
            }
            start.motion.set(None);
            if !id.is_hovered(w) {
                return;
            }
            let from = (offset / max).clamp(0., 1.);
            let mut d = Drag {
                grab: e.position.along(axis) - rect.origin.along(axis),
                length: rect.size.along(axis),
                fraction: from,
            };
            if !hit.contains(&e.position) {
                let position = e.position.along(axis) - origin;
                d.grab = d.length * 0.5;
                d.move_to(position, length);
                // At either end the thumb cannot center on the pointer.
                d.grab = position - d.fraction * (length - d.length);
                if cx.reduce_motion() || d.fraction == from {
                    jump(Step::Seek(d.fraction), cx);
                } else {
                    start.motion.set(Some(Motion::Jump {
                        start: cx.background_executor().now(),
                        press: e.position.along(axis),
                        from,
                        target: d.fraction,
                    }));
                    d.fraction = from;
                }
            }
            start.drag.set(Some(d));
            w.prevent_default();
            cx.stop_propagation();
            cx.notify(view);
        });
        let moving = interaction.clone();
        w.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            let Some(mut d) = moving.drag.get() else {
                if hovered != id.is_hovered(w)
                    || (hovered && over_thumb != hit.contains(&e.position))
                {
                    cx.notify(view);
                }
                return;
            };
            if !e.dragging() {
                moving.drag.set(None);
                cx.notify(view);
                return;
            }
            cx.stop_propagation();
            if let Some(Motion::Jump { press, .. }) = moving.motion.get()
                && (e.position.along(axis) - press).abs() <= px(DRAG_THRESHOLD)
            {
                return;
            }
            moving.motion.set(None);
            d.move_to(e.position.along(axis) - origin, length);
            moving.drag.set(Some(d));
            seek(Step::Seek(d.fraction), cx);
            cx.notify(view);
        });
        w.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture
                && e.button == MouseButton::Left
                && interaction.drag.take().is_some()
            {
                cx.stop_propagation();
                cx.notify(view);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{INSET, MIN_LENGTH, WIDTH, thumb};
    use gpui::{Axis, Bounds, point, px, size};

    #[test]
    fn scrollbar_fits_the_viewport_and_tracks_both_ends() {
        let area = Bounds::new(point(px(10.), px(25.)), size(px(250.), px(200.)));
        assert!(thumb(area, Axis::Vertical, px(0.), px(0.)).is_none());
        let top = thumb(area, Axis::Vertical, px(-1.), px(200.)).unwrap();
        assert_eq!(top.top(), area.top() + px(INSET));
        assert_eq!(top.right(), area.right() - px(INSET));
        assert_eq!(top.size.width, px(WIDTH));
        assert_eq!(top.size.height, area.size.height * 0.5 - px(INSET));
        let middle = thumb(area, Axis::Vertical, px(100.), px(200.)).unwrap();
        assert_eq!(middle.center().y, area.center().y);
        let bottom = thumb(area, Axis::Vertical, px(50_001.), px(50_000.)).unwrap();
        assert_eq!(bottom.size.height, px(MIN_LENGTH));
        assert_eq!(bottom.bottom(), area.bottom() - px(INSET));
    }
}
