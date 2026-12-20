//! Let GPUI's variable-height list lay out only the visible parts of long
//! replies. A page is a byte range in the original row, never another message.
use super::{Item, Row, RowKind};
use pulldown_cmark::{Event, Options, Parser, TagEnd};
use std::borrow::Cow;

const BLOCKS: usize = 8;
// Keep stripes continuous when a page starts on a new body row.
const TABLE_ROWS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) struct TablePage {
    pub start: usize,
    body: usize,
    pub last: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) struct Page {
    pub start: usize,
    pub end: usize,
    pub table: Option<TablePage>,
}

impl Page {
    pub fn whole(row: &Row) -> Self {
        Self::plain(0, row.body.len())
    }

    fn plain(start: usize, end: usize) -> Self {
        Self {
            start,
            end,
            table: None,
        }
    }

    pub fn continuation(self) -> bool {
        self.table.is_some_and(|table| table.start < self.start)
    }

    // Reuse the original header and delimiter so the parser applies the same
    // alignment, escaping and padding rules to every set of body rows.
    pub fn source(self, text: &str) -> Cow<'_, str> {
        let slice = &text[self.start..self.end];
        if let Some(table) = self.table.filter(|t| t.start < self.start) {
            return Cow::Owned([&text[table.start..table.body], slice].concat());
        }
        Cow::Borrowed(slice)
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
fn prose_boundaries(source: &str, mut offset: usize) -> Option<Vec<Page>> {
    if source.contains('\r') {
        return None;
    }
    let mut ends = Vec::new();
    let mut start = offset;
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
                    ends.push(Page::plain(start, offset));
                    start = offset;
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

fn markdown_boundaries(source: &str, offset: usize) -> Vec<Page> {
    let parser = Parser::new_ext(source, Options::ENABLE_TABLES);
    // A link definition can change the interpretation of earlier paragraphs.
    if parser.reference_definitions().iter().next().is_some() {
        return Vec::new();
    }
    let mut ends = Vec::new();
    let mut start = offset;
    let mut rows: usize = 0;
    let mut body = 0;
    let mut cuts = Vec::new();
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
        if depth == 1 && tag == TagEnd::TableRow {
            if rows == 0 {
                body = offset + range.start;
            }
            rows += 1;
            if rows.is_multiple_of(TABLE_ROWS) {
                cuts.push(offset + range.end);
            }
        }
        if depth == 0 && tag == TagEnd::Table {
            if rows > TABLE_ROWS {
                let header = offset + range.start;
                if !source[start - offset..range.start].trim().is_empty() {
                    ends.push(Page::plain(start, header));
                    start = header;
                }
                let end = offset + range.end;
                for cut in cuts.drain(..).filter(|&cut| cut < end).chain([end]) {
                    ends.push(Page {
                        start,
                        end: cut,
                        table: Some(TablePage {
                            start: header,
                            body,
                            last: cut == end,
                        }),
                    });
                    start = cut;
                }
                rows = 0;
                blocks = 0;
                continue;
            }
            cuts.clear();
            rows = 0;
        }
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
                let end = offset + source.len() - next.len();
                ends.push(Page::plain(start, end));
                start = end;
            }
            blocks = 0;
        }
    }
    ends
}

pub(super) fn split(index: usize, source: &str) -> Vec<Item> {
    split_from(index, source, Page::plain(0, source.len()))
        .unwrap_or_else(|| vec![Item::Row(index)])
}

fn split_from(index: usize, source: &str, page: Page) -> Option<Vec<Item>> {
    let tail = page.source(source);
    let offset = source.len() - tail.len();
    let mut pages =
        prose_boundaries(&tail, offset).unwrap_or_else(|| markdown_boundaries(&tail, offset));
    if page.continuation() {
        // The synthetic header precedes the restart point. Restore the
        // original header offsets only for pages of this particular table.
        let table = page.table?;
        let first = pages.first_mut()?;
        if first.table?.start != offset {
            return None;
        }
        first.start = page.start;
        for part in &mut pages {
            let Some(header) = part.table.as_mut().filter(|t| t.start == offset) else {
                break;
            };
            header.start = table.start;
            header.body = table.body;
        }
    }
    let last = pages.last_mut()?;
    if source[last.end..].trim().is_empty() {
        last.end = source.len();
    } else {
        let start = last.end;
        pages.push(Page::plain(start, source.len()));
    }
    Some(
        pages
            .into_iter()
            .map(|page| Item::Page(index, page))
            .collect(),
    )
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
        // Reparse one complete page before the unfinished one. If the
        // table just ended, include a full chunk before its last rows.
        let mut restart = prefix + count.saturating_sub(2);
        if count >= 3
            && let Item::Page(_, page) = items[restart]
            && page.continuation()
            && page.table.is_some_and(|t| t.last)
        {
            restart -= 1;
        }
        let (prefix, parts) = if restart > prefix
            && let Item::Page(_, page) = items[restart]
            && (page.continuation()
                || old[..page.start].ends_with("\n\n")
                || old[..page.start].ends_with("\r\n\r\n"))
            && let Some(parts) = split_from(
                index,
                source,
                Page {
                    end: source.len(),
                    ..page
                },
            ) {
            (restart, parts)
        } else {
            // A new reference definition can invalidate every page.
            (prefix, split(index, source))
        };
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
            let text = page.source(source);
            let mut parsed = Parser::new_ext(&text, Options::ENABLE_TABLES);
            if page.continuation() {
                assert!(parsed.any(|event| event == Event::End(TagEnd::TableHead)));
            }
            events.extend(parsed.map(Event::into_static));
            if page.table.is_some_and(|table| !table.last) {
                assert_eq!(events.pop(), Some(Event::End(TagEnd::Table)));
            }
        }
        assert_eq!(end, source.len());
        assert_eq!(
            events,
            Parser::new_ext(source, Options::ENABLE_TABLES).collect::<Vec<_>>()
        );
    }

    #[test]
    fn streaming_table_pages_match_full_parse_through_partial_rows_and_following_text() {
        let header = "| 文件 | 状态 |\n|:--|--:|\n";
        let line = "| **中文** | a\\|b 🦀 |\n";
        let prefix = format!("前文 [link][id]\n\n{header}{}", line.repeat(TABLE_ROWS * 3));
        let suffix = format!(
            "{}\n后文\n\n{header}{}\n[id]: /url",
            line.repeat(2),
            line.repeat(TABLE_ROWS + 1)
        );
        for newline in ["\n", "\r\n"] {
            let mut text = prefix.replace('\n', newline);
            let mut items = split(0, &text);
            assert_eq!(items.len(), 4);
            for ch in suffix.replace('\n', newline).chars() {
                let old = text.clone();
                text.push(ch);
                let kept = update(&mut items, 0, 0, &text, Some(&old));
                assert_eq!(items, split(0, &text), "{text:?}");
                if items.len() > 1 {
                    assert!(kept >= 3);
                }
            }
            assert_eq!(items, [Item::Row(0)]);
        }
    }

    #[test]
    fn table_chunks_preserve_rows_styles_and_surrounding_blocks() {
        let header = "名称 | 状态 | 值\n:--|:--:|--:\n";
        let rows = "  甲 | **完成** | a\\|b\n乙 | `进行中`\n".repeat(TABLE_ROWS * 2);
        let text = format!("前文\n\n{header}{rows}\n{header}{rows}\n## 后文\n");
        check_pages(&text);
        check_pages(&text.replace('\n', "\r\n"));
        for container in [
            format!("~~~\n{text}~~~"),
            text.lines().map(|l| format!("> {l}\n")).collect(),
        ] {
            assert_eq!(split(0, &container), [Item::Row(0)]);
        }
    }

    #[test]
    fn plain_paragraphs_keep_the_same_offsets_as_the_full_parser() {
        let text = "段落 **中文** と `code` 🦀\nsecond line\n\n\n".repeat(40);
        check_pages(&text);
        assert_eq!(
            prose_boundaries(&text, 0).unwrap(),
            markdown_boundaries(&text, 0)
        );
        for marker in [
            "    code",
            "# title",
            "~~~",
            "[ref]: url",
            "1. first",
            "---",
            "> quoted",
        ] {
            assert!(prose_boundaries(&format!("{text}{marker}"), 0).is_none());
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
