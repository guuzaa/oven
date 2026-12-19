use super::{Styles, Theme};
use gpui::{HighlightStyle, rgb};
use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag, TagEnd};

// A single fence can span an entire streamed reply. Bound the number of
// styled runs GPUI needs to shape without truncating the selectable text.
const MAX_SPANS: usize = 8192;

pub(super) fn highlight(
    source: &str,
    language: &str,
    offset: usize,
    t: Theme,
    styles: &mut Styles,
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

// User bubbles retain the original Markdown, so use source offsets instead
// of the block-local offsets used for rendered assistant messages.
pub(super) fn user_message(source: &str, t: Theme) -> Styles {
    let mut styles = Styles::new();
    if !source.contains("```") && !source.contains("~~~") {
        return styles;
    }
    let mut events = Parser::new(source).into_offset_iter();
    while let Some((event, _)) = events.next() {
        let Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) = event else {
            continue;
        };
        let Some(language) = info.split_whitespace().next() else {
            continue;
        };
        let mut lines = events
            .by_ref()
            .take_while(|(e, _)| *e != Event::End(TagEnd::CodeBlock));
        if let Some((_, first)) = lines.next() {
            let end = lines.last().map_or(first.end, |(_, last)| last.end);
            highlight(
                &source[first.start..end],
                language,
                first.start,
                t,
                &mut styles,
            );
        }
    }
    styles
}

#[cfg(test)]
mod tests {
    use super::{MAX_SPANS, Theme, highlight, user_message};
    use crate::desktop::view::transcript::selection::selection_styles;
    use gpui::{WindowAppearance, rgb};
    use limn::TokenKind;

    #[test]
    fn streaming_ranges_are_local_and_selection_keeps_token_colors() {
        let source = "let name = \"中文🦀\"; // 说明";
        for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
            let t = Theme::new(appearance);
            let mut styles = Vec::new();
            for end in source.char_indices().map(|(i, _)| i).chain([source.len()]) {
                let partial = &source[..end];
                styles.clear();
                highlight(partial, "Rust", 0, t, &mut styles);
                let mut previous = 0;
                for (range, _) in &styles {
                    assert!(range.start >= previous && !range.is_empty());
                    assert!(partial.get(range.clone()).is_some());
                    previous = range.end;
                }
            }
            let start = source.find('中').unwrap();
            let selected = start..start + "中文🦀".len();
            let styles = selection_styles(styles, selected.clone(), t);
            for (word, kind) in [
                ("let", TokenKind::Keyword),
                ("中文🦀", TokenKind::String),
                ("// 说明", TokenKind::Comment),
            ] {
                let (range, style) = styles
                    .iter()
                    .find(|(r, _)| &source[r.clone()] == word)
                    .unwrap();
                assert_eq!(style.color, Some(rgb(t.syntax_color(kind).unwrap()).into()));
                assert_eq!(
                    style.background_color,
                    (*range == selected).then(|| rgb(t.highlight).into())
                );
            }
        }
    }

    #[test]
    fn user_fences_keep_raw_offsets_and_ignore_unmarked_or_unknown_text() {
        let t = Theme::new(WindowAppearance::Light);
        let source =
            "中文 `let`\n\n```py title\ndef greet():\n    return '🦀'\n```\n\n~~~TS\nconst x = 42;";
        let styles = user_message(source, t);
        let spans: Vec<_> = styles.iter().map(|(r, _)| &source[r.clone()]).collect();
        for word in ["def", "return", "'🦀'", "const", "42"] {
            assert!(spans.contains(&word), "{spans:?}");
        }
        for tag in ["", "text", "unrecognized-language"] {
            assert!(user_message(&format!("```{tag}\nlet x = 42;\n```"), t).is_empty());
        }
    }

    #[test]
    fn dense_code_bounds_styled_runs() {
        let mut styles = Vec::new();
        let source = "1, ".repeat(MAX_SPANS + 1);
        highlight(
            &source,
            "js",
            0,
            Theme::new(WindowAppearance::Dark),
            &mut styles,
        );
        assert_eq!(styles.len(), MAX_SPANS);
    }
}
