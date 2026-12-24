//! Sample after the transcript and editor have been laid out, including paints
//! between two driver actions and paints skipped by Scenario::wait.
use super::Desktop;
#[cfg(debug_assertions)]
use crate::{desktop::Item, model::Block};
use gpui::{
    Bounds, Context, Div, Global, IntoElement, Pixels, Size, Styled, VisualTestContext, canvas, px,
};
#[cfg(debug_assertions)]
use std::sync::{Arc, Weak};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Clone, Default)]
pub(super) struct Recording {
    samples: Rc<RefCell<Vec<Sample>>>,
    draft: Rc<Cell<Option<Bounds<Pixels>>>>,
}
impl Global for Recording {}

#[derive(Debug)]
pub(super) struct Sample {
    pub window: Size<Pixels>,
    pub draft: Option<Bounds<Pixels>>,
    pub empty: bool,
    #[cfg(debug_assertions)]
    pub anchor: Option<(Weak<Block>, Pixels)>,
    #[cfg(debug_assertions)]
    pub following: bool,
}

// A Field retains its last scroll bounds even after it unmounts. Require a
// fresh child layout on every paint, including when the Field itself is cached.
pub(in crate::desktop) fn track_draft(field: Div, cx: &Context<Desktop>) -> Div {
    let Some(recording) = cx.try_global::<Recording>() else {
        return field;
    };
    let draft = recording.draft.clone();
    field.on_children_prepainted(move |children, _, _| draft.set(children.first().copied()))
}

pub(in crate::desktop) fn probe(cx: &Context<Desktop>) -> Option<impl IntoElement + use<>> {
    let recording = cx.try_global::<Recording>()?.clone();
    let view = cx.weak_entity();
    Some(
        canvas(
            |_, _, _| (),
            move |_, _, w, cx| {
                let view = view.upgrade().unwrap();
                let d = view.read(cx);
                let session = d.active.map(|id| &d.sessions[&id]);
                #[cfg(debug_assertions)]
                let anchor = session
                    .filter(|c| !c.list.is_following_tail())
                    .and_then(|c| {
                        let index = c.list.logical_scroll_top().item_ix;
                        let bounds = c.list.bounds_for_item(index)?;
                        let Item::Block(i) = c.activity.item(index) else {
                            return None;
                        };
                        let row = c.frame.history.blocks.get(i)?;
                        Some((
                            Arc::downgrade(row),
                            bounds.top() - c.list.viewport_bounds().top(),
                        ))
                    });
                recording.samples.borrow_mut().push(Sample {
                    window: w.viewport_size(),
                    draft: recording.draft.take(),
                    empty: session.is_some_and(|c| c.show_empty_session()),
                    #[cfg(debug_assertions)]
                    anchor,
                    #[cfg(debug_assertions)]
                    following: session.is_some_and(|c| c.list.is_following_tail()),
                });
            },
        )
        .absolute()
        .size_full(),
    )
}

impl Recording {
    pub fn start(cx: &mut VisualTestContext) -> Self {
        let recording = Self::default();
        cx.update(|w, cx| {
            cx.set_global(recording.clone());
            w.refresh();
        });
        recording
    }

    pub fn take(&self, action: &str) -> Vec<Sample> {
        let samples = self.samples.take();
        assert!(!samples.is_empty(), "{action}: no paint observed");
        samples
    }

    #[cfg(debug_assertions)]
    pub fn stable(&self, action: &str, baseline: Bounds<Pixels>) {
        let samples = self.take(action);
        for (i, sample) in samples.iter().enumerate() {
            assert!(
                sample.matches(baseline),
                "{action}, paint {i}: expected {baseline:?}, got {samples:#?}"
            );
        }
    }
}

impl Sample {
    pub fn matches(&self, expected: Bounds<Pixels>) -> bool {
        self.draft.is_some_and(|b| {
            (b.top() - expected.top()).abs() <= px(1.)
                && (b.bottom() - expected.bottom()).abs() <= px(1.)
                && (b.left() - expected.left()).abs() <= px(1.)
                && (b.right() - expected.right()).abs() <= px(1.)
        })
    }
}
