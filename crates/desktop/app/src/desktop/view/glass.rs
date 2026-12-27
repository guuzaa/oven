//! GPUI composites native views behind the entire window. To frost the
//! text behind a control, sample its already-shaped glyphs in that area.
//! Keep the normal layout for text selection and accessibility.
use gpui::{prelude::*, *};
use std::{cell::Cell, rc::Rc};

// Radius in logical pixels and number of glyph samples.
const CONTROL_BLUR: (f32, usize) = (4., 16);
const PREVIEW_BLUR: (f32, usize) = (1.5, 8);

#[derive(Default)]
pub(in crate::desktop) struct Glass {
    pub header: Cell<Option<Bounds<Pixels>>>,
    pub latest: Cell<Option<Bounds<Pixels>>>,
    preview_edge: Cell<Option<Pixels>>,
}

impl Glass {
    pub(super) fn preview(
        self: &Rc<Self>,
        content: Vec<AnyElement>,
        line_height: Pixels,
        page: Rgba,
    ) -> Div {
        let begin = self.clone();
        let end = self.clone();
        // Scope the blur to this preview's paint pass. Several folded replies
        // can share the same session glass, even when partially scrolled away.
        let edge = canvas(
            |_, _, _| (),
            move |bounds, _, _, _| {
                if bounds.size.height > line_height * 1.5 {
                    begin.preview_edge.set(Some(bounds.bottom() - line_height));
                }
            },
        );
        let fade = canvas(
            |_, _, _| (),
            move |bounds, _, w, _| {
                if end.preview_edge.take().is_none() {
                    return;
                }
                let gradient = linear_gradient(
                    180.,
                    linear_color_stop(page.opacity(0.), 0.),
                    linear_color_stop(page, 1.),
                );
                w.paint_quad(fill(bounds, gradient));
            },
        );
        crate::ui::column()
            .relative()
            .overflow_hidden()
            .child(edge.absolute().size_full())
            .children(content)
            .child(
                fade.absolute()
                    .bottom_0()
                    .w_full()
                    .h(line_height * 2.)
                    .max_h(relative(2. / 3.)),
            )
    }
}

pub(super) struct Text(pub StyledText, pub Rc<Glass>);

impl Element for Text {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        w: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        self.0.request_layout(id, inspector, w, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        self.0.prepaint(id, inspector, bounds, state, w, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut (),
        pre: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        let mut clear = w.content_mask().bounds;
        let header = self.1.header.get().filter(|b| b.intersects(&bounds));
        let latest = self.1.latest.get().filter(|b| b.intersects(&bounds));
        let edge = self
            .1
            .preview_edge
            .get()
            .filter(|y| bounds.intersects(&clear) && *y < bounds.bottom().min(clear.bottom()));
        if header.is_none() && latest.is_none() && edge.is_none() {
            self.0.paint(id, inspector, bounds, state, pre, w, cx);
            return;
        }
        let layout = self.0.layout().clone();
        let _ = layout.paint_background(w, cx);
        if let Some(header) = header {
            self.blur(bounds, header, CONTROL_BLUR, w, cx);
            clear =
                Bounds::from_corners(point(clear.left(), header.bottom()), clear.bottom_right());
        }
        if let Some(y) = edge {
            let tail = Bounds::from_corners(
                point(clear.left(), y.max(clear.top())),
                clear.bottom_right(),
            );
            self.blur(bounds, tail, PREVIEW_BLUR, w, cx);
            clear = Bounds::from_corners(clear.origin, point(clear.right(), y));
        }
        let mut sharp = |area: Bounds<Pixels>| {
            if !area.is_empty() && area.intersects(&bounds) {
                w.with_content_mask(Some(ContentMask { bounds: area }), |w| {
                    let _ = layout.paint_foreground(w, cx);
                });
            }
        };
        let Some(button) = latest.filter(|b| b.intersects(&clear)) else {
            sharp(clear);
            return;
        };
        let cut = clear.intersect(&button);
        sharp(Bounds::from_corners(
            clear.origin,
            point(clear.right(), cut.top()),
        ));
        sharp(Bounds::from_corners(
            point(clear.left(), cut.bottom()),
            clear.bottom_right(),
        ));
        sharp(Bounds::from_corners(
            point(clear.left(), cut.top()),
            cut.bottom_left(),
        ));
        sharp(Bounds::from_corners(
            cut.top_right(),
            point(clear.right(), cut.bottom()),
        ));
        self.blur(bounds, cut, CONTROL_BLUR, w, cx);
    }
}

impl Text {
    fn blur(
        &mut self,
        bounds: Bounds<Pixels>,
        area: Bounds<Pixels>,
        (radius, samples): (f32, usize),
        w: &mut Window,
        cx: &mut App,
    ) {
        if area.is_empty() {
            return;
        }
        // A disk of subpixel samples softens edges in both axes. The mask
        // culls glyphs outside the small overlapping part of the paragraph.
        w.with_content_mask(Some(ContentMask { bounds: area }), |w| {
            div().opacity(1. / samples as f32).interactivity().paint(
                None,
                None,
                bounds,
                None,
                w,
                cx,
                |_, w, cx| {
                    for i in 0..samples {
                        let (y, x) = (i as f32 * 2.3999631).sin_cos();
                        let radius = px(radius * ((i as f32 + 0.5) / samples as f32).sqrt());
                        let mut shifted = bounds;
                        // Keep each sample on the same subpixel phase as the
                        // sharp text so the blur can reuse its atlas entries.
                        let scale = w.scale_factor();
                        let dx = (radius * x * scale).round() / scale;
                        shifted.origin += point(dx, radius * y);
                        self.0.prepaint(None, None, shifted, &mut (), w, cx);
                        let _ = self.0.layout().paint_foreground(w, cx);
                    }
                    self.0.prepaint(None, None, bounds, &mut (), w, cx);
                },
            );
        });
    }
}
