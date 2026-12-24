use gpui::{App, Div, Element, HoverListenerMode, Stateful, Window, prelude::*};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

const DURATION: Duration = Duration::from_millis(120);

#[derive(Default)]
pub(super) struct Fade {
    inside: bool,
    changed: Option<Instant>,
    from: f32,
}

impl Fade {
    fn position(&self, now: Instant) -> f32 {
        let target = u8::from(self.inside) as f32;
        let Some(start) = self.changed else {
            return target;
        };
        let progress = now.saturating_duration_since(start).as_secs_f32() / DURATION.as_secs_f32();
        self.from + (target - self.from) * progress.min(1.)
    }

    pub(super) fn set(&mut self, inside: bool, cx: &App) {
        if self.inside != inside {
            let now = cx.background_executor().now();
            self.from = self.position(now);
            self.changed = (!cx.reduce_motion()).then_some(now);
            self.inside = inside;
        }
    }

    pub(super) fn opacity(&self, w: &Window, cx: &App) -> Option<f32> {
        let target = u8::from(self.inside) as f32;
        let amount = if cx.reduce_motion() {
            target
        } else {
            self.position(cx.background_executor().now())
        };
        if amount != target {
            w.request_animation_frame();
        }
        (self.inside || amount > 0.).then_some(amount * amount * (3. - 2. * amount))
    }
}

// The row computes one opacity before its children render, including controls
// nested in different layout containers. Hidden controls keep their space.
#[derive(Default)]
pub(super) struct HoverGroup(Rc<Cell<Option<f32>>>);

impl HoverGroup {
    pub(super) fn controls(&self, content: Div) -> impl IntoElement + use<> {
        Controls {
            opacity: self.0.clone(),
            content,
        }
    }

    pub(super) fn row(self, row: Stateful<Div>) -> impl IntoElement {
        Row { group: self, row }
    }
}

#[derive(IntoElement)]
struct Row {
    group: HoverGroup,
    row: Stateful<Div>,
}

impl RenderOnce for Row {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = Element::id(&self.row).unwrap();
        let fade = w.use_keyed_state(id, cx, |_, _| Fade::default());
        self.group.0.set(fade.read(cx).opacity(w, cx));
        self.row
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .on_hover(move |inside, _, cx| {
                fade.update(cx, |state, cx| {
                    state.set(*inside, cx);
                    cx.notify();
                });
            })
    }
}

#[derive(IntoElement)]
struct Controls {
    opacity: Rc<Cell<Option<f32>>>,
    content: Div,
}

impl RenderOnce for Controls {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        match self.opacity.get() {
            Some(opacity) => self.content.opacity(opacity),
            None => self.content.invisible(),
        }
    }
}
