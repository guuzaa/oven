use super::{Styles, glass};
use gpui::{
    App, HighlightStyle, IntoElement, RenderOnce, SharedString, Window, combine_highlights,
};
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;

const FADE: Duration = Duration::from_millis(120);
const TAIL: usize = 16;

#[derive(Default)]
struct Tail {
    len: usize,
    arrivals: Vec<(usize, Instant)>,
}

impl Tail {
    fn highlights(&mut self, text: &str, now: Instant) -> Styles {
        if text.len() < self.len {
            self.arrivals.clear();
        }
        if text.len() > self.len {
            self.arrivals.push((self.len, now));
        }
        self.len = text.len();
        self.arrivals
            .retain(|&(_, time)| now.duration_since(time) < FADE);
        let mut spans = Styles::new();
        if self.arrivals.is_empty() {
            return spans;
        }
        let mut end = text.len();
        for (start, _) in text.grapheme_indices(true).rev().take(TAIL) {
            let Some(&(_, time)) = self
                .arrivals
                .iter()
                .rev()
                .find(|(offset, _)| *offset <= start)
            else {
                break;
            };
            // A burst arrives in one frame. Lighten its leading glyphs first.
            let elapsed = now.duration_since(time).as_secs_f32() / FADE.as_secs_f32();
            let lead = spans.len() as f32 / TAIL as f32;
            let progress = elapsed + (1. - elapsed) * lead;
            spans.push((
                start..end,
                HighlightStyle {
                    fade_out: Some(0.65 * (1. - progress).powi(2)),
                    ..Default::default()
                },
            ));
            end = start;
        }
        spans
    }
}

#[derive(IntoElement)]
pub(super) struct LiveText {
    pub part: usize,
    pub body: SharedString,
    pub text: glass::Text,
    pub styles: Styles,
}

impl RenderOnce for LiveText {
    fn render(mut self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        if !cx.reduce_motion() {
            let tail = w.use_keyed_state(("stream-tail", self.part), cx, |_, _| Tail::default());
            let now = cx.background_executor().now();
            let spans = tail.update(cx, |tail, _| tail.highlights(&self.body, now));
            if let Some((first, _)) = spans.last() {
                // Styles are ordered. Only tokens touching the fading tail need merging.
                let split = self
                    .styles
                    .partition_point(|(range, _)| range.end <= first.start);
                let tail = self.styles.split_off(split);
                self.styles.extend(combine_highlights(tail, spans));
                w.request_animation_frame();
            }
        }
        self.text.highlighted(self.styles, &self.body)
    }
}

#[cfg(test)]
mod tests {
    use super::{FADE, Instant, Tail};

    #[test]
    fn appended_graphemes_fade_independently_and_settle() {
        let mut tail = Tail::default();
        let start = Instant::now();
        let emoji = "👩‍💻";
        assert_eq!(tail.highlights(emoji, start).len(), 1);
        let text = "👩‍💻好";
        let spans = tail.highlights(text, start + FADE / 2);
        assert_eq!(spans[0].0, emoji.len()..text.len());
        assert!(spans[0].1.fade_out > spans[1].1.fade_out);
        assert!(tail.highlights(text, start + FADE * 2).is_empty());
    }
}
