//! Let GPUI's variable-height list lay out only the visible parts of long
//! replies. Each render slice refers to a byte range in one source block.
use super::{Block, BlockKind, Item};
use oven_editor::BlockKind as MarkdownKind;
use pulldown_cmark::{Options, Parser};
use std::borrow::Cow;

const BLOCKS: usize = 8;
// Keep stripes continuous when a slice starts on a new body row.
const TABLE_ROWS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) struct TableSlice {
    pub start: usize,
    body: usize,
    pub last: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) struct RenderSlice {
    pub start: usize,
    pub end: usize,
    pub table: Option<TableSlice>,
    pub continues_list: bool,
}

impl RenderSlice {
    pub fn whole(row: &Block) -> Self {
        Self::plain(0, row.body.len())
    }

    fn plain(start: usize, end: usize) -> Self {
        Self {
            start,
            end,
            table: None,
            continues_list: false,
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

pub(super) fn candidate(row: &Block) -> bool {
    matches!(row.kind, BlockKind::Assistant | BlockKind::Stopped)
        && row.body.len() >= 1024
        && row.body.match_indices('\n').nth(BLOCKS).is_some()
}

// Paragraphs separated by blank lines cannot share inline formatting.
// Restrict this fast path to alphabetic line starts. Indentation, markup,
// reference definitions and list markers all go through the full parser.
fn prose_boundaries(source: &str, mut offset: usize) -> Option<Vec<RenderSlice>> {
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
                    ends.push(RenderSlice::plain(start, offset));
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

fn markdown_boundaries(source: &str, offset: usize) -> Vec<RenderSlice> {
    let parser = Parser::new_ext(source, Options::ENABLE_TABLES);
    // A link definition can change the interpretation of earlier paragraphs.
    if parser.reference_definitions().iter().next().is_some() {
        return Vec::new();
    }
    let mut ends = Vec::new();
    let mut start = offset;
    let document = oven_editor::MarkdownIndex::from_parser(parser);
    let mut blocks = 0;
    for (i, block) in document.blocks.iter().enumerate() {
        if block.depth != 0 {
            continue;
        }
        let range = &block.source;
        if block.kind == MarkdownKind::List {
            // A list is one Markdown block, but can fill hundreds of rows.
            // Only restart at a top-level item with the same marker the
            // parser would render. Repeated "1." markers must not renumber.
            let number = |at: usize| {
                source[at..]
                    .trim_start()
                    .split_once(|c: char| !c.is_ascii_digit())?
                    .0
                    .parse::<u64>()
                    .ok()
            };
            let first = number(range.start);
            let mut continued = false;
            for (n, item) in document.blocks[i + 1..]
                .iter()
                .take_while(|b| b.depth > 0)
                .filter(|b| b.depth == 1 && b.kind == MarkdownKind::Item)
                .enumerate()
                .skip(BLOCKS)
                .step_by(BLOCKS)
            {
                if first.is_some_and(|base| number(item.source.start) != Some(base + n as u64)) {
                    continue;
                }
                let end = offset + source[..item.source.start].rfind('\n').map_or(0, |i| i + 1);
                if end > start {
                    ends.push(RenderSlice {
                        continues_list: continued,
                        ..RenderSlice::plain(start, end)
                    });
                    start = end;
                    continued = true;
                }
            }
            if continued {
                let end = offset + range.end;
                ends.push(RenderSlice {
                    continues_list: true,
                    ..RenderSlice::plain(start, end)
                });
                start = end;
                blocks = 0;
                continue;
            }
        }
        if block.kind == MarkdownKind::Table {
            let mut rows = document.blocks[i + 1..]
                .iter()
                .take_while(|b| b.depth > 0)
                .filter(|b| b.kind == MarkdownKind::TableRow)
                .peekable();
            let body = rows.peek().map_or(0, |b| offset + b.source.start);
            let mut cuts = Vec::new();
            let mut count: usize = 0;
            for row in rows {
                count += 1;
                if count.is_multiple_of(TABLE_ROWS) {
                    cuts.push(offset + row.source.end);
                }
            }
            if count > TABLE_ROWS {
                let header = offset + range.start;
                if !source[start - offset..range.start].trim().is_empty() {
                    ends.push(RenderSlice::plain(start, header));
                    start = header;
                }
                let end = offset + range.end;
                for cut in cuts.into_iter().filter(|&cut| cut < end).chain([end]) {
                    ends.push(RenderSlice {
                        start,
                        end: cut,
                        continues_list: false,
                        table: Some(TableSlice {
                            start: header,
                            body,
                            last: cut == end,
                        }),
                    });
                    start = cut;
                }
                blocks = 0;
                continue;
            }
        }
        if !matches!(
            block.kind,
            MarkdownKind::Paragraph
                | MarkdownKind::Heading(_)
                | MarkdownKind::Code
                | MarkdownKind::List
                | MarkdownKind::Table
        ) {
            continue;
        }
        blocks += 1;
        if blocks == BLOCKS {
            // Keep indentation on the next line, even before a code block.
            let tail = &source[range.end..];
            let next = tail.trim_start_matches(['\n', '\r']);
            if !next.trim_start().is_empty() {
                let end = offset + source.len() - next.len();
                ends.push(RenderSlice::plain(start, end));
                start = end;
            }
            blocks = 0;
        }
    }
    ends
}

pub(super) fn split(index: usize, source: &str) -> Vec<Item> {
    split_from(index, source, RenderSlice::plain(0, source.len()))
        .unwrap_or_else(|| vec![Item::Block(index)])
}

fn split_from(index: usize, source: &str, slice: RenderSlice) -> Option<Vec<Item>> {
    let tail = slice.source(source);
    let offset = source.len() - tail.len();
    let mut slices =
        prose_boundaries(&tail, offset).unwrap_or_else(|| markdown_boundaries(&tail, offset));
    if slice.continuation() {
        // The synthetic header precedes the restart point. Restore the
        // original header offsets only for slices of this particular table.
        let table = slice.table?;
        let first = slices.first_mut()?;
        if first.table?.start != offset {
            return None;
        }
        first.start = slice.start;
        for part in &mut slices {
            let Some(header) = part.table.as_mut().filter(|t| t.start == offset) else {
                break;
            };
            header.start = table.start;
            header.body = table.body;
        }
    }
    if slice.continues_list {
        slices.first_mut()?.continues_list = true;
    }
    let last = slices.last_mut()?;
    if source[last.end..].trim().is_empty() {
        last.end = source.len();
    } else {
        let start = last.end;
        slices.push(RenderSlice::plain(start, source.len()));
    }
    Some(
        slices
            .into_iter()
            .map(|slice| Item::Slice(index, slice))
            .collect(),
    )
}

// Replace the changed row and discard any later rows. Return the number of
// list items that can keep their measurements, excluding the old last slice
// because its action buttons may move.
pub(super) fn update(
    items: &mut Vec<Item>,
    prefix: usize,
    index: usize,
    source: &str,
    previous: Option<&str>,
) -> usize {
    if let Some(old) = previous.filter(|old| source.starts_with(old)) {
        let count = items[prefix..]
            .partition_point(|item| matches!(item, Item::Slice(i, _) if *i == index));
        // Reparse one complete slice before the unfinished one. If the
        // table just ended, include a full chunk before its last rows.
        let mut restart = prefix + count.saturating_sub(2);
        if count >= 3
            && let Item::Slice(_, slice) = items[restart]
            && slice.continuation()
            && slice.table.is_some_and(|t| t.last)
        {
            restart -= 1;
        }
        let (prefix, parts) = if restart > prefix
            && let Item::Slice(_, slice) = items[restart]
            && (slice.continuation()
                || slice.continues_list
                || old[..slice.start].ends_with("\n\n")
                || old[..slice.start].ends_with("\r\n\r\n"))
            && let Some(parts) = split_from(
                index,
                source,
                RenderSlice {
                    end: source.len(),
                    ..slice
                },
            ) {
            (restart, parts)
        } else {
            // A new reference definition can invalidate every slice.
            (prefix, split(index, source))
        };
        let stable = items[prefix..]
            .iter()
            .zip(&parts)
            .take_while(|(a, b)| {
                a == b && matches!(a, Item::Slice(_, slice) if slice.end < old.len())
            })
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
    use pulldown_cmark::{Event, TagEnd};

    #[test]
    fn streamed_slices_match_full_parse_at_each_character() {
        let prefix = "[手册][ref]\n\n## 标题\n\n段落 **内容** 🦀\n\n- a\n- b\n\n".repeat(10);
        let suffix = "段落\n\na|b\n---|---\n甲|乙\n\n~~~rs\n\n~~~\n\n- one\n- two\n\n## 标题\n\n继续\n\n[ref]: https://example.com";
        for newline in ["\n", "\r\n"] {
            let mut body = prefix.replace('\n', newline);
            let mut items = vec![Item::Block(0)];
            items.extend(split(1, &body));
            assert!(items.len() > 4);
            for ch in suffix.replace('\n', newline).chars() {
                let old = body.clone();
                body.push(ch);
                let mut expected = vec![Item::Block(0)];
                expected.extend(split(1, &body));
                let stable = items
                    .iter()
                    .zip(&expected)
                    .take_while(|(a, b)| {
                        a == b
                            && (*a == &Item::Block(0)
                                || matches!(a, Item::Slice(_, slice) if slice.end < old.len()))
                    })
                    .count();
                items.push(Item::Block(2));
                let kept = update(&mut items, 1, 1, &body, Some(&old));
                assert_eq!(items, expected);
                assert_eq!(kept, stable);
            }
            assert_eq!(items, [Item::Block(0), Item::Block(1)]);
            assert_eq!(update(&mut items, 1, 1, &prefix, Some(&body)), 1);
            assert_eq!(&items[1..], split(1, &prefix));
            assert_eq!(update(&mut items, 1, 1, "短文", Some(&prefix)), 1);
            assert_eq!(items, [Item::Block(0), Item::Block(1)]);
        }
    }

    #[test]
    #[ignore = "manual release benchmark for streaming pagination"]
    fn measure_streaming_slices() {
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

    fn check_slices(source: &str) {
        let slices = split(42, source);
        assert!(slices.len() > 1);
        let mut end = 0;
        let mut events = vec![];
        for item in slices {
            let Item::Slice(42, slice) = item else {
                panic!("unexpected row")
            };
            assert_eq!(slice.start, end);
            assert!(slice.end > end);
            end = slice.end;
            let text = slice.source(source);
            let mut parsed = Parser::new_ext(&text, Options::ENABLE_TABLES);
            if slice.continues_list {
                let Some(Event::Start(pulldown_cmark::Tag::List(number))) = parsed.next() else {
                    panic!("missing list marker")
                };
                assert_eq!(
                    events.pop(),
                    Some(Event::End(TagEnd::List(number.is_some())))
                );
            }
            if slice.continuation() {
                assert!(parsed.any(|event| event == Event::End(TagEnd::TableHead)));
            }
            events.extend(parsed.map(Event::into_static));
            if slice.table.is_some_and(|table| !table.last) {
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
    fn long_lists_restart_at_whole_items_and_keep_numbering() {
        let numbered: String = (7..48).map(|n| format!("{n}. **第 {n} 项**\n")).collect();
        let bullets = "- 甲\n  - 嵌套\n- 乙\n".repeat(20);
        for list in [numbered, bullets] {
            let text = format!("之前\n\n{list}\n## 之后\n");
            check_slices(&text);
            check_slices(&text.replace('\n', "\r\n"));
            let mut body = list;
            let mut items = split(0, &body);
            for ch in "\n# 标题\n\n[ref]: /url\n".chars() {
                let old = body.clone();
                body.push(ch);
                update(&mut items, 0, 0, &body, Some(&old));
                assert_eq!(items, split(0, &body));
            }
        }
        assert_eq!(split(0, &"1. repeated\n".repeat(40)), [Item::Block(0)]);
    }

    #[test]
    fn streaming_table_slices_match_full_parse_through_partial_rows_and_following_text() {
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
            assert_eq!(items, [Item::Block(0)]);
        }
    }

    #[test]
    fn table_chunks_preserve_rows_styles_and_surrounding_blocks() {
        let header = "名称 | 状态 | 值\n:--|:--:|--:\n";
        let rows = "  甲 | **完成** | a\\|b\n乙 | `进行中`\n".repeat(TABLE_ROWS * 2);
        let text = format!("前文\n\n{header}{rows}\n{header}{rows}\n## 后文\n");
        check_slices(&text);
        check_slices(&text.replace('\n', "\r\n"));
        for container in [
            format!("~~~\n{text}~~~"),
            text.lines().map(|l| format!("> {l}\n")).collect(),
        ] {
            assert_eq!(split(0, &container), [Item::Block(0)]);
        }
    }

    #[test]
    fn plain_paragraphs_keep_the_same_offsets_as_the_full_parser() {
        let text = "段落 **中文** と `code` 🦀\nsecond line\n\n\n".repeat(40);
        check_slices(&text);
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
    fn slices_preserve_markdown_and_utf8_during_streaming() {
        let prefix = "한글 **中文** と `code` 🦀\n\n".repeat(BLOCKS - 1);
        for block in [
            "## 标题",
            "- one\n  - two\n- three",
            "a|b\n---|---\n1|2\n3|4",
            "~~~rust\nfn main() {}\n\n// # end\n~~~",
            "first line\n> nested\n>\n> text",
        ] {
            let source = format!("{prefix}{block}\n\n{prefix}\n\n~~~txt\n未完成");
            check_slices(&source);
            check_slices(&source.replace('\n', "\r\n"));
        }
    }

    #[test]
    fn cross_slice_references_and_long_fences_are_not_split() {
        let text = "段落内容\n\n".repeat(100);
        for body in [
            format!("[文档][ref]\n\n{text}[ref]: https://example.com"),
            format!("~~~\n{text}~~~"),
        ] {
            assert_eq!(split(0, &body), [Item::Block(0)]);
        }
    }
}
