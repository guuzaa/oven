use super::Scrollbar;
use gpui::{
    Along, AnyElement, App, Axis, Bounds, Div, Element, ElementId, GlobalElementId,
    InspectorElementId, InteractiveElement, Interactivity, LayoutId, List, ListState, Pixels,
    ScrollHandle, Stateful, StyleRefinement, UniformList, UniformListScrollHandle, Window,
    prelude::*,
};
use std::panic::Location;

pub trait Scrollable: Element {
    type Handle: Clone + Default + 'static;

    fn bind(self, handle: &Self::Handle) -> (Self, ScrollHandle);

    fn scrollable(self) -> ScrollArea<Self> {
        ScrollArea {
            content: self,
            handle: None,
            show: None,
        }
    }

    fn scrollable_with(self, handle: &Self::Handle) -> ScrollArea<Self> {
        ScrollArea {
            content: self,
            handle: Some(handle.clone()),
            show: None,
        }
    }
}

impl Scrollable for Stateful<Div> {
    type Handle = ScrollHandle;

    fn bind(self, handle: &ScrollHandle) -> (Self, ScrollHandle) {
        (
            self.overflow_y_scroll().track_scroll(handle),
            handle.clone(),
        )
    }
}

impl Scrollable for UniformList {
    type Handle = UniformListScrollHandle;

    fn bind(self, handle: &UniformListScrollHandle) -> (Self, ScrollHandle) {
        (
            self.track_scroll(handle),
            handle.0.borrow().base_handle.clone(),
        )
    }
}

type ShowScrollbar = fn(&ScrollHandle, &Window) -> bool;

#[derive(IntoElement)]
pub struct ScrollArea<E: Scrollable = Stateful<Div>> {
    content: E,
    handle: Option<E::Handle>,
    show: Option<ShowScrollbar>,
}

impl<E: Scrollable> ScrollArea<E> {
    /// Evaluate after layout, leaving the content's own scrolling intact.
    pub fn scrollbar_when(mut self, show: ShowScrollbar) -> Self {
        self.show = Some(show);
        self
    }
}

impl<E: Scrollable + Styled> Styled for ScrollArea<E> {
    fn style(&mut self) -> &mut StyleRefinement {
        self.content.style()
    }
}

impl ParentElement for ScrollArea {
    fn extend(&mut self, children: impl IntoIterator<Item = AnyElement>) {
        self.content.extend(children);
    }
}

impl InteractiveElement for ScrollArea {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.content.interactivity()
    }
}

impl<E: Scrollable> RenderOnce for ScrollArea<E> {
    fn render(self, w: &mut Window, _: &mut App) -> impl IntoElement {
        let id = self
            .content
            .id()
            .expect("scroll area requires an element id");
        let handle = self.handle.unwrap_or_else(|| {
            w.with_global_id(id.clone(), |id, w| {
                w.with_element_state(id, |handle: Option<E::Handle>, _| {
                    let handle = handle.unwrap_or_default();
                    (handle.clone(), handle)
                })
            })
        });
        let (content, scroll) = self.content.bind(&handle);
        Overlay {
            id,
            element: content.into_any_element(),
            source: Source::Scroll(scroll, Axis::Vertical, self.show),
        }
    }
}

enum Source {
    Scroll(ScrollHandle, Axis, Option<ShowScrollbar>),
    List(ListState),
}

/// Overlay the bottom edge of an existing horizontally scrolling field.
pub fn horizontal_scrollbar(content: Stateful<Div>, scroll: &ScrollHandle) -> impl IntoElement {
    Overlay {
        id: Element::id(&content).expect("scroll area requires an element id"),
        element: content.into_any_element(),
        source: Source::Scroll(scroll.clone(), Axis::Horizontal, None),
    }
}

pub fn list_with_scrollbar(id: &'static str, list: List, state: ListState) -> impl IntoElement {
    Overlay {
        id: id.into(),
        element: list.into_any_element(),
        source: Source::List(state),
    }
}

struct Overlay {
    id: ElementId,
    element: AnyElement,
    source: Source,
}

impl Element for Overlay {
    type RequestLayoutState = ();
    type PrepaintState = Option<Scrollbar>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        w: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.element.request_layout(w, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.element.prepaint(w, cx);
        Some(match &self.source {
            Source::Scroll(scroll, _, Some(show)) if !show(scroll, w) => return None,
            Source::Scroll(scroll, axis, _) => Scrollbar::for_axis(
                self.id.clone(),
                bounds,
                *axis,
                -scroll.offset().along(*axis),
                scroll.max_offset().along(*axis),
                w,
            ),
            Source::List(list) => Scrollbar::list(self.id.clone(), bounds, list, w),
        })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        scrollbar: &mut Self::PrepaintState,
        w: &mut Window,
        cx: &mut App,
    ) {
        self.element.paint(w, cx);
        let Some(scrollbar) = scrollbar else {
            return;
        };
        match &self.source {
            Source::Scroll(scroll, axis, _) => {
                let axis = *axis;
                let scroll = scroll.clone();
                scrollbar.paint(w, cx, w.line_height(), move |fraction, _| {
                    let offset = -scroll.max_offset().along(axis) * fraction;
                    scroll.set_offset(scroll.offset().apply_along(axis, |_| offset));
                });
            }
            Source::List(list) => scrollbar.paint_list(list.clone(), w, cx, |_| {}),
        }
    }
}
