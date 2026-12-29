//! Paint text backgrounds without splitting the text into extra shaping runs.
use super::Styles;
use gpui::{
    Bounds, Hsla, IntoElement, PaintQuad, Pixels, Styled, TextAlign, TextLayout, Window, canvas,
    fill, point, px, size,
};
use std::ops::Range;

pub(super) fn behind_text(layout: TextLayout, marks: Styles) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, _, w, _| {
            let ranges = marks
                .iter()
                .filter_map(|(range, style)| Some((range, style.background_color?)));
            paint_ranges(&layout, ranges, w, fill);
        },
    )
    .absolute()
    .size_full()
}

// Ranges are sorted and disjoint. At a soft wrap GPUI maps the shared byte
// index to the preceding row's end. Intersect with each half-open row first
// so a span starting there paints only on the next row.
pub(super) fn paint_ranges<'a>(
    layout: &TextLayout,
    ranges: impl Iterator<Item = (&'a Range<usize>, Hsla)>,
    w: &mut Window,
    quad: impl Fn(Bounds<Pixels>, Hsla) -> PaintQuad,
) {
    let bounds = layout.bounds();
    let clip = w.content_mask().bounds.intersect(&bounds);
    if clip.is_empty() {
        return;
    }
    let height = layout.line_height();
    let align = w.text_style().text_align;
    let mut ranges = ranges.peekable();
    let mut y = bounds.top();
    let mut base = 0;
    for line in layout.line_layouts() {
        let mut start = base;
        let mut start_x = px(0.);
        let ends = line
            .wrap_boundaries()
            .iter()
            .map(|b| {
                let glyph = &line.runs()[b.run_ix].glyphs[b.glyph_ix];
                (base + glyph.index, glyph.position.x)
            })
            .chain([(base + line.len(), line.unwrapped_layout.width)]);
        for (end, end_x) in ends {
            if y >= clip.bottom() || ranges.peek().is_none() {
                return;
            }
            let width = end_x - start_x;
            let left = bounds.left()
                + match align {
                    TextAlign::Left => px(0.),
                    TextAlign::Center => (bounds.size.width - width) * 0.5,
                    TextAlign::Right => bounds.size.width - width,
                };
            let x = |i| {
                if i <= start {
                    px(0.)
                } else if i >= end {
                    width
                } else {
                    line.unwrapped_layout.x_for_index(i - base) - start_x
                }
            };
            while y + height > clip.top()
                && let Some(&(range, color)) = ranges.peek()
            {
                if range.start >= end {
                    break;
                }
                let from = x(range.start);
                let to = x(range.end);
                if from < to {
                    let rect = Bounds {
                        origin: point(left + from, y),
                        size: size(to - from, height),
                    };
                    w.paint_quad(quad(rect, color));
                }
                if range.end > end {
                    break;
                }
                ranges.next();
            }
            start = end;
            start_x = end_x;
            y += height;
        }
        // GPUI splits the text at each explicit newline, excluding its byte.
        base += line.len() + 1;
    }
}

#[cfg(test)]
mod tests {
    use crate::desktop::{commands::ThemeChoice, gpui_tests::fixture::Ui};
    use crate::model::{Block, BlockKind};
    use crate::runtime::preferences::Appearance;
    use crate::ui::input::inline::{Quote, QuotePart};
    use gpui::{Background, TestAppContext, px, rgb};
    use std::sync::Arc;

    #[gpui::test]
    fn wrapped_marks_keep_the_layout_and_paint_both_colors(cx: &mut TestAppContext) {
        for appearance in [Appearance::Light, Appearance::Dark] {
            for size in [crate::minimum_size(), gpui::size(px(1080.), px(760.))] {
                let mut ui = Ui::new(cx);
                ui.cx.dispatch_action(ThemeChoice(appearance));
                ui.cx.simulate_resize(size);
                check_marks(&mut ui);
            }
        }
    }

    fn check_marks(ui: &mut Ui) {
        let word = "文 ";
        ui.session(|session, _, cx| {
            let mut frame = session.frame.clone();
            frame.live = vec![Arc::new(Block::new(BlockKind::Assistant, word.repeat(56)))];
            session.update(frame, cx);
            session.list.scroll_to(Default::default());
        });
        let bounds = |ui: &mut Ui| {
            if cfg!(debug_assertions) {
                ui.cx.debug_bounds("text-0-0-0")
            } else {
                ui.session(|s, _, _| s.list.bounds_for_item(0))
            }
        };
        let before = bounds(ui).unwrap();
        ui.session(|session, _, _| {
            let reading = &mut session.reading;
            for i in 0..56 {
                let q = Quote {
                    text: "文".into(),
                    parts: Arc::from([QuotePart {
                        block: (0, 0, 0),
                        start: word.len() * i,
                        excerpt: 0.."文".len(),
                    }]),
                    ..Default::default()
                };
                if i % 2 == 0 {
                    reading.marks.saved.push(q);
                } else {
                    reading.marks.side.push(q);
                }
            }
            reading.revision += 1;
        });
        assert_eq!(bounds(ui), Some(before));
        ui.step(|desktop, w, _| {
            for color in [
                desktop.theme.quote_marker(),
                desktop.theme.selection_marker(),
            ] {
                let background = Background::from(rgb(color));
                let quads = w.painted_quads();
                let marks: Vec<_> = quads
                    .iter()
                    .filter(|q| q.background == background)
                    .collect();
                assert_eq!(marks.len(), 28);
                assert!(marks.iter().any(|q| q.bounds.top() > marks[0].bounds.top()));
            }
        });
    }
}
