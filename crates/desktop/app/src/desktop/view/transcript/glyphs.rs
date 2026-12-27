//! Fill a bounded part of the macOS glyph atlas between first paint and
//! scrolling. A clipped glyph resolves the cache entry without adding a sprite.
use super::{BlockKind, Reading, Session, Theme};
use gpui::{
    ContentMask, FontId, GlyphId, IntoElement, SUBPIXEL_VARIANTS_X, Styled, Window, canvas, point,
    px, rgb,
};
use std::{
    cell::RefCell,
    collections::HashSet,
    rc::Rc,
    time::{Duration, Instant},
};

const MIN_HISTORY: usize = 8 * 1024;
const MAX_CHARS: usize = 128;
const FRAME_BUDGET: Duration = Duration::from_millis(3);

#[derive(Default)]
pub(super) enum Warmup {
    #[default]
    New,
    Pending(Rc<RefCell<Batch>>),
    Done,
}

#[derive(Default)]
pub(super) struct Batch {
    source: String,
    glyphs: Vec<(FontId, GlyphId)>,
    variant: u8,
}

fn sample(session: &Session) -> String {
    let mut seen = HashSet::new();
    let mut text = String::new();
    let rows = &session.frame.history.blocks;
    // Scan a fixed-size window near both ends, including the end of a
    // single large reply. Do not copy a full message just to shape a sample.
    for row in rows.iter().rev().take(12).chain(rows.iter().take(12)) {
        if row.kind != BlockKind::Assistant {
            continue;
        }
        let body = &row.body;
        let tail = body.ceil_char_boundary(body.len().saturating_sub(2048));
        for ch in body[tail..].chars().chain(body.chars().take(1024)) {
            if !ch.is_whitespace() && !ch.is_control() && seen.insert(ch) {
                text.push(ch);
                if seen.len() == MAX_CHARS {
                    return text;
                }
            }
        }
    }
    text
}

impl Batch {
    fn paint(&mut self, w: &mut Window, t: Theme) {
        let start = Instant::now();
        let size = px(t.session_size);
        if !self.source.is_empty() {
            let source = std::mem::take(&mut self.source);
            let run = w.text_style().to_run(source.len());
            let line = w
                .text_system()
                .shape_line(source.into(), size, &[run], None);
            for run in &line.runs {
                for glyph in run.glyphs.iter().filter(|g| !g.is_emoji) {
                    self.glyphs.push((run.font_id, glyph.id));
                }
            }
        }
        w.with_content_mask(Some(ContentMask::default()), |w| {
            while let Some(&(font, glyph)) = self.glyphs.last() {
                if start.elapsed() >= FRAME_BUDGET {
                    break;
                }
                let x = f32::from(self.variant) / f32::from(SUBPIXEL_VARIANTS_X) / w.scale_factor();
                let _ = w.paint_glyph(point(px(x), px(0.)), font, glyph, size, rgb(t.ink).into());
                self.variant += 1;
                if self.variant == SUBPIXEL_VARIANTS_X {
                    self.variant = 0;
                    self.glyphs.pop();
                }
            }
        });
        if self.glyphs.is_empty() {
            self.glyphs = Vec::new();
        } else {
            w.request_animation_frame();
        }
    }
}

impl Reading {
    pub(in crate::desktop::view) fn warm_glyphs(
        &self,
        session: &Session,
        t: Theme,
    ) -> Option<impl IntoElement + use<>> {
        let mut state = self.glyphs.borrow_mut();
        if matches!(*state, Warmup::Done) {
            return None;
        }
        if !session.list.is_following_tail()
            || !session.idle()
            || session.saved_id().is_none()
            || session.frame.history.cache_bytes < MIN_HISTORY
        {
            *state = Warmup::Done;
            return None;
        }
        let batch = match &*state {
            Warmup::New => {
                let batch = Rc::new(RefCell::new(Batch {
                    source: sample(session),
                    ..Default::default()
                }));
                *state = Warmup::Pending(batch);
                None
            }
            Warmup::Pending(batch)
                if batch.borrow().source.is_empty() && batch.borrow().glyphs.is_empty() =>
            {
                *state = Warmup::Done;
                return None;
            }
            Warmup::Pending(batch) => Some(batch.clone()),
            Warmup::Done => return None,
        };
        Some(
            canvas(
                |_, _, _| (),
                move |_, _, w, _| {
                    if let Some(batch) = batch {
                        batch.borrow_mut().paint(w, t);
                    } else {
                        w.request_animation_frame();
                    }
                },
            )
            .absolute(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_CHARS, sample};
    use crate::desktop::gpui_tests::fixture::Ui;
    use crate::model::{Block, BlockKind};
    use gpui::TestAppContext;
    use std::sync::Arc;

    #[gpui::test]
    fn sample_is_bounded_and_preserves_utf8_at_both_ends(cx: &mut TestAppContext) {
        Ui::new(cx).session(|s, _, _| {
            let body = format!("首{} \n尾", "文".repeat(4096));
            Arc::make_mut(&mut s.frame.history).blocks = vec![
                Arc::new(Block::new(BlockKind::Assistant, body)),
                Arc::new(Block::new(BlockKind::User, "跳过")),
            ];
            assert_eq!(sample(s), "文尾首");

            let many = ('一'..='龥').take(MAX_CHARS * 2).collect::<String>();
            Arc::make_mut(&mut s.frame.history).blocks =
                vec![Arc::new(Block::new(BlockKind::Assistant, many))];
            assert_eq!(sample(s).chars().count(), MAX_CHARS);
        });
    }
}
