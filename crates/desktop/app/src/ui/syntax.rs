use super::Theme;
use gpui::{HighlightStyle, rgb};
use std::ops::Range;

// A single fence can span an entire streamed reply. Bound the number of
// styled runs GPUI needs to shape without truncating the selectable text.
pub(crate) const MAX_SPANS: usize = 8192;

pub(crate) fn highlight(
    source: &str,
    language: &str,
    offset: usize,
    t: Theme,
    styles: &mut Vec<(Range<usize>, HighlightStyle)>,
) {
    if source.is_empty() || language.is_empty() || styles.len() >= MAX_SPANS {
        return;
    }
    limn::lang::all().each_token_while(source, language, |token| {
        if let Some(color) = t.syntax_color(token.kind) {
            let (start, end) = token.span();
            styles.push((
                offset + start..offset + end,
                HighlightStyle {
                    color: Some(rgb(color).into()),
                    ..Default::default()
                },
            ));
        }
        styles.len() < MAX_SPANS
    });
}
