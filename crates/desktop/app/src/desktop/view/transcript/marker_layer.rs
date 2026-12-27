//! Keep a densely marked plain paragraph as a single shaping run. GPUI
//! otherwise asks CoreText to shape each change of background separately.
use super::Styles;
use gpui::{
    Bounds, IntoElement, Styled, TextAlign, TextLayout, Window, canvas, fill, point, px, size,
};

pub(super) fn behind_text(layout: TextLayout, marks: Styles) -> impl IntoElement {
    canvas(|_, _, _| (), move |_, _, w, _| paint(&layout, &marks, w))
        .absolute()
        .size_full()
}

fn paint(layout: &TextLayout, marks: &Styles, w: &mut Window) {
    let bounds = layout.bounds();
    let clip = w.content_mask().bounds.intersect(&bounds);
    if clip.is_empty() {
        return;
    }
    let height = layout.line_height();
    let lines = layout.line_layouts();
    let Some(line) = lines.first() else { return };
    let mut y = bounds.top();
    let mut start = 0;
    let mut next = 0;
    let align = w.text_style().text_align;
    let ends = line
        .wrap_boundaries()
        .iter()
        .map(|b| line.runs()[b.run_ix].glyphs[b.glyph_ix].index)
        .chain([line.len()]);
    for end in ends {
        if y >= clip.bottom() || next == marks.len() {
            break;
        }
        if y + height <= clip.top() {
            y += height;
            start = end;
            continue;
        }
        // At a soft wrap GPUI returns the end of the preceding row.
        let x = |i| {
            if i == start {
                px(0.)
            } else {
                line.position_for_index(i, height).map_or(px(0.), |p| p.x)
            }
        };
        let left = bounds.left()
            + match align {
                TextAlign::Left => px(0.),
                TextAlign::Center => (bounds.size.width - x(end)) * 0.5,
                TextAlign::Right => bounds.size.width - x(end),
            };
        while let Some((range, style)) = marks.get(next) {
            if range.start >= end {
                break;
            }
            if range.end > start
                && let Some(color) = style.background_color
            {
                let from = x(start.max(range.start));
                let to = x(end.min(range.end));
                if from < to {
                    w.paint_quad(fill(
                        Bounds {
                            origin: point(left + from, y),
                            size: size(to - from, height),
                        },
                        color,
                    ));
                }
            }
            if range.end > end {
                break;
            }
            next += 1;
        }
        y += height;
        start = end;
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
        let before = ui.cx.debug_bounds("text-0-0-0").unwrap();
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
        assert_eq!(ui.cx.debug_bounds("text-0-0-0"), Some(before));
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
