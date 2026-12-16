//! Let GPUI's variable-height list lay out only the visible parts of long
//! replies. A page is a byte range in the original row, never another message.
use super::{Item, Row, RowKind};
use pulldown_cmark::{Event, Options, Parser, TagEnd};

const BLOCKS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) struct Page {
    pub start: usize,
    pub end: usize,
}

impl Page {
    pub fn whole(row: &Row) -> Self {
        Self {
            start: 0,
            end: row.body.len(),
        }
    }
}

pub(super) fn candidate(row: &Row) -> bool {
    matches!(row.kind, RowKind::Assistant | RowKind::Stopped)
        && row.body.len() >= 1024
        && row.body.match_indices('\n').nth(BLOCKS).is_some()
}

// Paragraphs separated by blank lines cannot share inline formatting.
// Restrict this fast path to alphabetic line starts. Indentation, markup,
// reference definitions and list markers all go through the full parser.
fn prose_boundaries(source: &str) -> Option<Vec<usize>> {
    if source.contains('\r') {
        return None;
    }
    let mut ends = Vec::new();
    let mut offset = 0;
    let mut paragraphs = 0;
    let mut blank = true;
    for line in source.split_inclusive('\n') {
        if line == "\n" {
            blank = true;
        } else {
            if !line.starts_with(char::is_alphabetic) {
                return None;
            }
            if blank {
                if paragraphs == BLOCKS {
                    ends.push(offset);
                    paragraphs = 0;
                }
                paragraphs += 1;
            }
            blank = false;
        }
        offset += line.len();
    }
    Some(ends)
}

fn markdown_boundaries(source: &str) -> Vec<usize> {
    let parser = Parser::new_ext(source, Options::ENABLE_TABLES);
    // A link definition can change the interpretation of earlier paragraphs.
    if parser.reference_definitions().iter().next().is_some() {
        return Vec::new();
    }
    let mut ends = Vec::new();
    let mut depth = 0;
    let mut blocks = 0;
    for (event, range) in parser.into_offset_iter() {
        let tag = match event {
            Event::Start(_) => {
                depth += 1;
                continue;
            }
            Event::End(tag) => {
                depth -= 1;
                tag
            }
            _ => continue,
        };
        if depth != 0
            || !matches!(
                tag,
                TagEnd::Paragraph
                    | TagEnd::Heading(_)
                    | TagEnd::CodeBlock
                    | TagEnd::List(_)
                    | TagEnd::Table
            )
        {
            continue;
        }
        blocks += 1;
        if blocks == BLOCKS {
            // Keep indentation on the next line, even before a code block.
            let tail = &source[range.end..];
            let next = tail.trim_start_matches(['\n', '\r']);
            if !next.trim_start().is_empty() {
                ends.push(source.len() - next.len());
            }
            blocks = 0;
        }
    }
    ends
}

pub(super) fn split(index: usize, source: &str) -> Vec<Item> {
    split_from(index, source, 0).unwrap_or_else(|| vec![Item::Row(index)])
}

fn split_from(index: usize, source: &str, mut start: usize) -> Option<Vec<Item>> {
    let tail = &source[start..];
    let ends = prose_boundaries(tail).unwrap_or_else(|| markdown_boundaries(tail));
    if ends.is_empty() {
        return None;
    }
    let offset = start;
    let mut parts = Vec::with_capacity(ends.len() + 1);
    for end in ends.into_iter().chain([tail.len()]) {
        let end = offset + end;
        parts.push(Item::Page(index, Page { start, end }));
        start = end;
    }
    Some(parts)
}

// Replace the changed row and discard any later rows. Return the number of
// list items that can keep their measurements, excluding the old last page
// because its action buttons may move.
pub(super) fn update(
    items: &mut Vec<Item>,
    prefix: usize,
    index: usize,
    source: &str,
    previous: Option<&str>,
) -> usize {
    if let Some(old) = previous.filter(|old| source.starts_with(old)) {
        let count =
            items[prefix..].partition_point(|item| matches!(item, Item::Page(i, _) if *i == index));
        // Reparse one complete page before the unfinished one. Only resume
        // after a blank line at a known top-level block boundary.
        let restart = prefix + count.saturating_sub(2);
        if count >= 3
            && let Item::Page(_, page) = items[restart]
            && (old[..page.start].ends_with("\n\n") || old[..page.start].ends_with("\r\n\r\n"))
            && let Some(parts) = split_from(index, source, page.start)
        {
            let preserved = restart + usize::from(items[restart] == parts[0]);
            items.truncate(restart);
            items.extend(parts);
            return preserved;
        }
        // A new reference definition in the tail can invalidate every page.
        let parts = split(index, source);
        let stable = items[prefix..]
            .iter()
            .zip(&parts)
            .take_while(|(a, b)| a == b && matches!(a, Item::Page(_, page) if page.end < old.len()))
            .count();
        items.truncate(prefix);
        items.extend(parts);
        return prefix + stable;
    }
    items.truncate(prefix);
    items.extend(split(index, source));
    prefix
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streamed_pages_match_full_parse_at_each_character() {
        let prefix = "[手册][ref]\n\n## 标题\n\n段落 **内容** 🦀\n\n- a\n- b\n\n".repeat(10);
        let suffix = "段落\n\na|b\n---|---\n甲|乙\n\n~~~rs\n\n~~~\n\n- one\n- two\n\n## 标题\n\n继续\n\n[ref]: https://example.com";
        for newline in ["\n", "\r\n"] {
            let mut body = prefix.replace('\n', newline);
            let mut items = vec![Item::Row(0)];
            items.extend(split(1, &body));
            assert!(items.len() > 4);
            for ch in suffix.replace('\n', newline).chars() {
                let old = body.clone();
                body.push(ch);
                let mut expected = vec![Item::Row(0)];
                expected.extend(split(1, &body));
                let stable = items
                    .iter()
                    .zip(&expected)
                    .take_while(|(a, b)| {
                        a == b
                            && (*a == &Item::Row(0)
                                || matches!(a, Item::Page(_, page) if page.end < old.len()))
                    })
                    .count();
                items.push(Item::Row(2));
                let kept = update(&mut items, 1, 1, &body, Some(&old));
                assert_eq!(items, expected);
                assert_eq!(kept, stable);
            }
            assert_eq!(items, [Item::Row(0), Item::Row(1)]);
            assert_eq!(update(&mut items, 1, 1, &prefix, Some(&body)), 1);
            assert_eq!(&items[1..], split(1, &prefix));
            assert_eq!(update(&mut items, 1, 1, "短文", Some(&prefix)), 1);
            assert_eq!(items, [Item::Row(0), Item::Row(1)]);
        }
    }

    #[test]
    #[ignore = "manual release benchmark for streaming pagination"]
    fn measure_streaming_pages() {
        use std::{hint::black_box, time::Instant};
        for repetitions in [20, 100, 500] {
            let mut body =
                "## 标题\n\n正文 **重点** 和 `code`\n\n- 第一项\n- 第二项\n\n下一段。\n\n"
                    .repeat(repetitions);
            let start = body.len();
            let mut items = split(0, &body);
            body.push_str(&"继续写。\n\n".repeat(64));
            let previous = body.clone();
            let chunks: Vec<_> = body[start..]
                .char_indices()
                .map(|(i, ch)| {
                    let offset = start + i;
                    (&previous[..offset], &body[..offset + ch.len_utf8()])
                })
                .collect();
            let now = Instant::now();
            for (_, source) in &chunks {
                black_box(split(0, black_box(source)));
            }
            let full = now.elapsed() / chunks.len() as u32;
            let now = Instant::now();
            for (previous, source) in &chunks {
                black_box(update(&mut items, 0, 0, black_box(source), Some(previous)));
            }
            let incremental = now.elapsed() / chunks.len() as u32;
            assert_eq!(items, split(0, &body));
            eprintln!(
                "{start} bytes, mean time per append full {full:?} incremental {incremental:?}"
            );
        }
    }

    fn check_pages(source: &str) {
        let pages = split(42, source);
        assert!(pages.len() > 1);
        let mut end = 0;
        let mut events = vec![];
        for item in pages {
            let Item::Page(42, page) = item else {
                panic!("unexpected row")
            };
            assert_eq!(page.start, end);
            assert!(page.end > end);
            end = page.end;
            events.extend(Parser::new_ext(
                &source[page.start..page.end],
                Options::ENABLE_TABLES,
            ));
        }
        assert_eq!(end, source.len());
        assert_eq!(
            events,
            Parser::new_ext(source, Options::ENABLE_TABLES).collect::<Vec<_>>()
        );
    }

    #[test]
    fn plain_paragraphs_keep_the_same_offsets_as_the_full_parser() {
        let text = "段落 **中文** と `code` 🦀\nsecond line\n\n\n".repeat(40);
        check_pages(&text);
        assert_eq!(prose_boundaries(&text).unwrap(), markdown_boundaries(&text));
        for marker in [
            "    code",
            "# title",
            "~~~",
            "[ref]: url",
            "1. first",
            "---",
            "> quoted",
        ] {
            assert!(prose_boundaries(&format!("{text}{marker}")).is_none());
        }
    }

    #[test]
    fn pages_preserve_markdown_and_utf8_during_streaming() {
        let prefix = "한글 **中文** と `code` 🦀\n\n".repeat(BLOCKS - 1);
        for block in [
            "## 标题",
            "- one\n  - two\n- three",
            "a|b\n---|---\n1|2\n3|4",
            "~~~rust\nfn main() {}\n\n// # end\n~~~",
            "first line\n> nested\n>\n> text",
        ] {
            let source = format!("{prefix}{block}\n\n{prefix}\n\n~~~txt\n未完成");
            check_pages(&source);
            check_pages(&source.replace('\n', "\r\n"));
        }
    }

    #[test]
    fn cross_page_references_and_long_fences_are_not_split() {
        let text = "段落内容\n\n".repeat(100);
        for body in [
            format!("[文档][ref]\n\n{text}[ref]: https://example.com"),
            format!("~~~\n{text}~~~"),
        ] {
            assert_eq!(split(0, &body), [Item::Row(0)]);
        }
    }
}
