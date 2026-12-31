//! GPUI composites native views behind the entire window. To frost the
//! text behind a control, sample its already-shaped glyphs in that area.
//! Keep the normal layout for text selection and accessibility.
use super::markdown::Styles;
use gpui::{
    App, Bounds, ContentMask, DecorationRun, Element, ElementId, GlobalElementId,
    InspectorElementId, InteractiveElement, LayoutId, LineLayout, Pixels, ShapedGlyphs, ShapedRun,
    Style, Styled, StyledText, TextLayout, TextStyle, Window, WrapBoundary, WrappedLineLayout, div,
    point, px,
};
use std::{cell::Cell, rc::Rc, sync::Arc};

// Radius in logical pixels and number of glyph samples.
const CONTROL_BLUR: (f32, usize) = (4., 16);
const MIN_SAMPLE_BYTES: usize = 512;

#[derive(Default)]
pub(in crate::desktop) struct Glass {
    pub header: Cell<Option<Bounds<Pixels>>>,
    pub show_latest: Cell<bool>,
    pub hidden_waiting: Cell<usize>,
    pub latest: Cell<Option<Bounds<Pixels>>>,
}

pub(super) struct Text {
    inner: StyledText,
    glass: Rc<Glass>,
    styles: Option<Styles>,
}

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
        self.inner.request_layout(id, inspector, w, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.inner.prepaint(id, inspector, bounds, state, w, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut (),
        pre: &mut Self::PrepaintState,
        w: &mut Window,
        cx: &mut App,
    ) {
        let mut clear = w.content_mask().bounds;
        if !clear.intersects(&bounds) {
            return;
        }
        let header = self.glass.header.get().filter(|b| b.intersects(&bounds));
        let latest = self.glass.latest.get().filter(|b| b.intersects(&bounds));
        if header.is_none() && latest.is_none() {
            self.inner.paint(id, inspector, bounds, state, pre, w, cx);
            return;
        }
        let layout = self.inner.layout().clone();
        let _ = layout.paint_background(w, cx);
        if let Some(header) = header {
            self.blur(bounds, header, w, cx);
            clear =
                Bounds::from_corners(point(clear.left(), header.bottom()), clear.bottom_right());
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
        self.blur(bounds, cut, w, cx);
    }
}

impl Text {
    pub(super) fn new(inner: StyledText, glass: Rc<Glass>) -> Self {
        Self {
            inner,
            glass,
            styles: None,
        }
    }

    pub(super) fn highlighted(mut self, styles: Styles, source: &str) -> Self {
        if source.len() >= MIN_SAMPLE_BYTES {
            self.inner = self.inner.with_highlights(styles.iter().cloned());
            self.styles = Some(styles);
        } else {
            self.inner = self.inner.with_highlights(styles);
        }
        self
    }

    fn blur(&mut self, bounds: Bounds<Pixels>, area: Bounds<Pixels>, w: &mut Window, cx: &mut App) {
        if area.is_empty() {
            return;
        }
        let (radius, samples) = CONTROL_BLUR;
        let height = self.inner.layout().line_height();
        let text = w.text_style();
        let rows = self
            .styles
            .as_ref()
            .filter(|_| bounds.size.height > area.size.height + height * 2.)
            .and_then(|styles| band(self.inner.layout(), area, styles, &text));
        // A disk of subpixel samples softens edges in both axes. The mask
        // culls glyphs outside the small overlapping part of the paragraph.
        let paint = |_: &Style, w: &mut Window, cx: &mut App| {
            for i in 0..samples {
                let (y, x) = (i as f32 * 2.3999631).sin_cos();
                let radius = px(radius * ((i as f32 + 0.5) / samples as f32).sqrt());
                let mut shifted = bounds;
                // Keep each sample on the same subpixel phase as the
                // sharp text so the blur can reuse its atlas entries.
                let scale = w.scale_factor();
                let dx = (radius * x * scale).round() / scale;
                shifted.origin += point(dx, radius * y);
                let Some(rows) = &rows else {
                    self.inner.prepaint(None, None, shifted, &mut (), w, cx);
                    let _ = self.inner.layout().paint_foreground(w, cx);
                    continue;
                };
                for row in rows {
                    let origin = point(shifted.left(), row.y + radius * y);
                    let _ = row.line.paint(
                        origin,
                        height,
                        text.text_align,
                        Some(bounds.size.width),
                        &row.decorations,
                        w,
                        cx,
                    );
                }
            }
            if rows.is_none() {
                self.inner.prepaint(None, None, bounds, &mut (), w, cx);
            }
        };
        w.with_content_mask(Some(ContentMask { bounds: area }), |w| {
            div()
                .opacity(1. / samples as f32)
                .interactivity()
                .paint(None, None, bounds, None, w, cx, paint);
        });
    }
}

// Copy the small band behind a control once. GPUI masks glyphs in paint(),
// but otherwise still walks the whole paragraph for each of the 16 samples.
// Keep GPUI's original shaping and wrap positions, including font overrides.
struct Row {
    y: Pixels,
    line: Arc<LineLayout>,
    decorations: Vec<DecorationRun>,
}

fn band(
    layout: &TextLayout,
    area: Bounds<Pixels>,
    styles: &Styles,
    style: &TextStyle,
) -> Option<Vec<Row>> {
    let height = layout.line_height();
    let mut y = layout.bounds().top();
    let mut base = 0;
    let mut rows = Vec::new();
    // Guard both sides for glyph overhang and subpixel sample offsets.
    for line in layout.line_layouts() {
        if y >= area.bottom() + height {
            break;
        }
        let count = line.wrap_boundaries().len() + 1;
        let first = (((area.top() - y) / height) as usize).saturating_sub(1);
        for row in first..count {
            let top = y + height * row;
            if top >= area.bottom() + height {
                break;
            }
            let (shaped, offset) = visual_row(&line, row)?;
            if shaped.len == 0 {
                continue;
            }
            let start = base + offset;
            let end = start + shaped.len;
            let mut decorations = Vec::new();
            let mut pos = start;
            let mut span = |stop: usize, text: &TextStyle| {
                if stop > pos {
                    decorations.push(DecorationRun {
                        len: (stop - pos) as u32,
                        color: text.color,
                        background_color: text.background_color,
                        underline: text.underline,
                        strikethrough: text.strikethrough,
                    });
                    pos = stop;
                }
            };
            let from = styles.partition_point(|(r, _)| r.end <= start);
            for (range, highlight) in styles[from..].iter().take_while(|(r, _)| r.start < end) {
                span(range.start, style);
                span(range.end.min(end), &style.clone().highlight(*highlight));
            }
            span(end, style);
            rows.push(Row {
                y: top,
                line: shaped,
                decorations,
            });
        }
        y += height * count;
        base += line.len() + 1;
    }
    Some(rows)
}

fn visual_row(line: &WrappedLineLayout, row: usize) -> Option<(Arc<LineLayout>, usize)> {
    let wraps = line.wrap_boundaries();
    if wraps.is_empty() {
        return Some((line.unwrapped_layout.clone(), 0));
    }
    let boundary = |b: &WrapBoundary| {
        let glyph = &line.runs()[b.run_ix].glyphs[b.glyph_ix];
        (b.run_ix, b.glyph_ix, glyph.index, glyph.position.x)
    };
    let (first, from, start, left) = row
        .checked_sub(1)
        .map_or((0, 0, 0, px(0.)), |i| boundary(&wraps[i]));
    let (last, to, end, right) = wraps.get(row).map_or_else(
        || {
            let last = line.runs().len() - 1;
            (
                last,
                line.runs()[last].glyphs.len(),
                line.len(),
                line.unwrapped_layout.width,
            )
        },
        boundary,
    );
    let mut runs = Vec::new();
    for i in first..=last {
        let run = &line.runs()[i];
        let a = if i == first { from } else { 0 };
        let b = if i == last { to } else { run.glyphs.len() };
        if a == b {
            continue;
        }
        let mut glyphs = ShapedGlyphs::with_capacity(b - a);
        for mut glyph in run.glyphs[a..b].iter().cloned() {
            // Fall back to the full line if a bidirectional run crosses the cut.
            if !(start..end).contains(&glyph.index) {
                return None;
            }
            glyph.index -= start;
            glyph.position.x -= left;
            glyphs.push(glyph);
        }
        runs.push(ShapedRun {
            font_id: run.font_id,
            glyphs,
        });
    }
    Some((
        Arc::new(LineLayout {
            font_size: line.font_size(),
            width: right - left,
            ascent: line.ascent(),
            descent: line.descent(),
            runs,
            len: end.checked_sub(start)?,
        }),
        start,
    ))
}

#[cfg(test)]
mod tests {
    use super::visual_row;
    use crate::desktop::gpui_tests::fixture::Ui;
    use gpui::{FontWeight, TestAppContext, px};

    #[gpui::test]
    fn glass_samples_match_full_line_positions_across_wraps(cx: &mut TestAppContext) {
        Ui::new(cx).session(|_, w, _| {
            let text = "英文 office 中文 🦀 e\u{301} 12345 ".repeat(24);
            let style = w.text_style();
            let mut runs = vec![style.to_run(6), style.to_run(text.len() - 6)];
            runs[1].font.weight = FontWeight::BOLD;
            let lines = w
                .text_system()
                .shape_text(text.clone().into(), px(14.), &runs, Some(px(145.)), None)
                .unwrap();
            let line = &lines[0];
            assert!(line.wrap_boundaries().len() > 10);
            let mut seen = 0;
            let mut original = line
                .runs()
                .iter()
                .flat_map(|r| r.glyphs.iter().map(move |g| (r.font_id, g)));
            for row in 0..=line.wrap_boundaries().len() {
                let (shaped, index) = visual_row(line, row).unwrap();
                let left = if row == 0 {
                    px(0.)
                } else {
                    line.unwrapped_layout.x_for_index(index)
                };
                assert_eq!(index, seen);
                seen += shaped.len;
                for run in &shaped.runs {
                    for glyph in &run.glyphs {
                        let (font, old) = original.next().unwrap();
                        assert_eq!(
                            (run.font_id, glyph.id, index + glyph.index),
                            (font, old.id, old.index)
                        );
                        assert_eq!(glyph.position.x, old.position.x - left);
                    }
                }
            }
            assert!(original.next().is_none());
            assert_eq!(seen, text.len());
        });
    }
}
