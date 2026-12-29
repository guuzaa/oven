//! Markdown without transcript selection, links, or media requests.
use super::{RenderBlock, Theme, column, markdown, selection::inline_code, ui};
use gpui::{Div, StyledText, div, prelude::*, px, rgb};
use pulldown_cmark::{Event, Parser, Tag};
use std::{iter, ops::Range};

const PREVIEW_SOURCE_BYTES: usize = 16 * 1024;
const PREVIEW_PADDING_CELLS: usize = 16 * 1024;
const PREVIEW_LINE_HEIGHT: f32 = 19.;
const PREVIEW_LINES: usize = 3;
const PREVIEW_COLUMNS: usize = 4;
const PREVIEW_BYTES: usize = 4096;
const AGENT_TABLE_CELLS: usize = 512;

fn preview_source(text: &str) -> &str {
    table_prefix(&text[..text.floor_char_boundary(PREVIEW_SOURCE_BYTES)])
}

fn table_prefix(source: &str) -> &str {
    if !source.contains('|') {
        return source;
    }
    let prefix = bound_padding(source, iter::empty());
    if prefix.len() == source.len() {
        return source;
    }
    // Only the over-budget case needs a second look. With tables disabled
    // the parser can locate literal examples without expanding sparse rows.
    let mut code = Parser::new(source)
        .into_offset_iter()
        .filter_map(|(event, span)| {
            matches!(event, Event::Start(Tag::CodeBlock(_))).then_some(span)
        })
        .peekable();
    if code.peek().is_some() {
        bound_padding(source, code)
    } else {
        prefix
    }
}

fn bound_padding(source: &str, mut code: impl Iterator<Item = Range<usize>>) -> &str {
    // GFM pads short rows to the header width before the preview can clip
    // cells. A wide table needs pipes on two consecutive lines and at least
    // one dash per column on the second. Leave Markdown recognition to the parser.
    let mut width = 0usize;
    let mut previous = 0usize;
    let mut padding = 0;
    let mut end = 0;
    let mut block = code.next();
    for line in source.split_inclusive(['\r', '\n']) {
        let start = end;
        end += line.len();
        if let Some(span) = &block
            && span.start < end
        {
            previous = 0;
            width = 0;
            if span.end <= end {
                block = code.next();
            }
        } else if !line.trim().is_empty() {
            let pipes = line.matches('|').count();
            padding += width.saturating_sub(pipes);
            if padding > PREVIEW_PADDING_CELLS {
                return &source[..start];
            }
            width = width.max(previous.min(pipes).min(line.matches('-').count()));
            previous = pipes;
        }
    }
    source
}

fn clip_preview(text: &mut markdown::RichText) {
    // Clip after parsing so emphasis across the cut retains its style.
    let prefix = &text.text[..text.text.floor_char_boundary(PREVIEW_BYTES)];
    let end = prefix
        .match_indices('\n')
        .nth(PREVIEW_LINES - 1)
        .map_or(prefix.len(), |(i, _)| i);
    text.text.truncate(end);
    text.styles.retain_mut(|(range, _)| {
        range.end = range.end.min(end);
        range.start < range.end
    });
    text.inline.retain_mut(|range| {
        range.end = range.end.min(end);
        range.start < range.end
    });
    text.files.clear();
}

pub(in crate::desktop::view) struct Preview(Vec<RenderBlock>);

impl Preview {
    pub(in crate::desktop::view) fn new<'a>(
        sources: impl Iterator<Item = &'a str>,
        t: Theme,
    ) -> Self {
        let blocks = sources
            .take(PREVIEW_LINES)
            .flat_map(|text| markdown(preview_source(text), t))
            .take(PREVIEW_LINES)
            .map(|mut block| {
                match &mut block {
                    RenderBlock::Table(table) => {
                        table.columns.truncate(PREVIEW_COLUMNS);
                        table.rows.truncate(PREVIEW_LINES);
                        for row in &mut table.rows {
                            row.truncate(PREVIEW_COLUMNS);
                            row.iter_mut().for_each(clip_preview);
                        }
                    }
                    RenderBlock::Text(rich)
                    | RenderBlock::Image(_, rich)
                    | RenderBlock::Heading(_, rich)
                    | RenderBlock::Code(_, rich) => clip_preview(rich),
                }
                block
            })
            .collect();
        Self(blocks)
    }

    pub(in crate::desktop::view) fn render(&self, t: Theme) -> Option<Div> {
        (!self.0.is_empty()).then(|| {
            content(self.0.iter().cloned(), t, true)
                .debug_selector(|| "turn-preview-body".into())
                .gap_0()
                .text_color(rgb(t.muted))
                .line_height(px(PREVIEW_LINE_HEIGHT))
                .max_h(px(PREVIEW_LINE_HEIGHT * PREVIEW_LINES as f32))
                .overflow_hidden()
        })
    }
}

pub(in crate::desktop::view) fn body(text: &str, t: Theme) -> Div {
    full_body(text, markdown(text, t), t)
}

// A dialogue renders all retained exchanges together. Check sparse tables
// before parsing and dense tables before building one element per cell.
fn agent_blocks(text: &str, t: Theme) -> Vec<RenderBlock> {
    if table_prefix(text).len() != text.len() {
        return vec![];
    }
    let blocks = markdown(text, t);
    let mut cells = 0;
    for block in &blocks {
        if let RenderBlock::Table(table) = block {
            cells += table.rows.iter().map(Vec::len).sum::<usize>();
            if cells > AGENT_TABLE_CELLS {
                return vec![];
            }
        }
    }
    blocks
}

pub(in crate::desktop::view) fn agent_answer(text: &str, t: Theme) -> Div {
    full_body(text, agent_blocks(text, t), t)
}

fn full_body(text: &str, blocks: Vec<RenderBlock>, t: Theme) -> Div {
    let empty = blocks.is_empty();
    content(blocks, t, false)
        .gap_3()
        .text_size(px(ui::BODY))
        .line_height(px(24.))
        .when(empty, |b| b.child(text.to_owned()))
}

fn styled(block: Div, rich: markdown::RichText, t: Theme) -> Div {
    let (text, block) = inline_code(StyledText::new(rich.text), block, rich.inline, t);
    block.child(text.with_highlights(rich.styles))
}

fn content(blocks: impl IntoIterator<Item = RenderBlock>, t: Theme, compact: bool) -> Div {
    let mut content = column().min_w_0().flex_shrink_0();
    for block in blocks {
        let (style, rich) = match block {
            RenderBlock::Heading(_, rich) => (
                markdown::heading(div(), if compact { ui::BODY } else { 17. })
                    .text_color(rgb(t.ink)),
                rich,
            ),
            RenderBlock::Text(rich) | RenderBlock::Image(_, rich) => (div(), rich),
            RenderBlock::Code(_, rich) => (
                markdown::code_block(div(), t)
                    .font_family(if cfg!(windows) { "Consolas" } else { "Menlo" })
                    .map(|b| if compact { b.p_1() } else { b.p_3() }),
                rich,
            ),
            RenderBlock::Table(table) => {
                for (i, cells) in table.rows.into_iter().enumerate() {
                    content = content.child(
                        markdown::table_row(i).items_start().gap_2().children(
                            cells
                                .into_iter()
                                .map(|cell| styled(markdown::table_cell(), cell, t)),
                        ),
                    );
                }
                continue;
            }
        };
        content = content.child(styled(style.flex_shrink_0(), rich, t));
    }
    content
}

#[cfg(test)]
mod tests {
    use super::{PREVIEW_BYTES, PREVIEW_COLUMNS, PREVIEW_LINES, Preview, RenderBlock, Theme};
    use gpui::{FontWeight, WindowAppearance};

    #[test]
    fn outline_parses_complete_markdown_before_clipping() {
        let detail = "上下文占用的分项统计".repeat(22);
        let source = format!("共 38 个文件，见 `README.md`。**{detail}**");
        let preview = Preview::new(
            ["## 工作区改动总结", &source, "- 测试\n  通过", "隐藏"].into_iter(),
            Theme::new(WindowAppearance::Light),
        );
        let [
            RenderBlock::Heading(_, heading),
            RenderBlock::Text(text),
            RenderBlock::Text(list),
        ] = preview.0.as_slice()
        else {
            panic!("expected heading, paragraph and list item");
        };
        assert_eq!(heading.text, "工作区改动总结");
        assert_eq!(&text.text[text.inline[0].clone()], "README.md");
        assert!(text.styles.iter().any(|(range, style)| {
            style.font_weight == Some(FontWeight::SEMIBOLD) && text.text[range.clone()] == detail
        }));
        assert_eq!(list.text, "•  测试\n通过");
    }

    #[test]
    fn outline_bounds_wide_tables_without_changing_the_source() {
        let t = Theme::new(WindowAppearance::Light);
        let width = 512;
        let source = format!(
            "{}|\n{}|\n{}|",
            "|x".repeat(width),
            "|---".repeat(width),
            "|y".repeat(width)
        );
        let preview = Preview::new([source.as_str()].into_iter(), t);
        let [RenderBlock::Table(table)] = preview.0.as_slice() else {
            panic!("expected table")
        };
        assert_eq!(table.columns.len(), PREVIEW_COLUMNS);
        assert!(table.rows.iter().all(|row| row.len() == PREVIEW_COLUMNS));
        let full = super::markdown(&source, t);
        let [RenderBlock::Table(table)] = full.as_slice() else {
            panic!("expected full table")
        };
        assert_eq!(table.columns.len(), width);
        assert_eq!(table.rows[1].len(), width);
    }

    #[test]
    fn sparse_table_preview_bounds_padding_before_markdown_parsing() {
        let theme = Theme::new(WindowAppearance::Dark);
        for newline in ["\n", "\r\n", "\r"] {
            let source = format!(
                "{}|{newline}{}|{newline}{}{newline}[r]: docs/file.md{newline}",
                "|列".repeat(512),
                "|---".repeat(512),
                format!("|**值**|{newline}").repeat(512),
            );
            let prefix = super::preview_source(&source);
            assert!(prefix.len() < source.len() && prefix.ends_with(newline));
            let preview = Preview::new([source.as_str(), "第二段"].into_iter(), theme);
            let [RenderBlock::Table(table), RenderBlock::Text(second)] = preview.0.as_slice()
            else {
                panic!("expected table and next source")
            };
            assert_eq!(table.rows.len(), PREVIEW_LINES);
            assert_eq!(table.rows[2][0].text, "值");
            assert_eq!(
                table.rows[2][0].styles[0].1.font_weight,
                Some(FontWeight::SEMIBOLD)
            );
            assert_eq!(second.text, "第二段");
        }
    }

    #[test]
    fn preview_preserves_prose_pipes_and_late_reference_definitions() {
        let code = format!(
            "```text\n{}\n{}\n{}```\n\n[入口][r]\n\n[r]: docs/file.md\n",
            "a|".repeat(512),
            "b|".repeat(512),
            "a - b\n".repeat(80)
        );
        assert_eq!(super::preview_source(&code), code);
        let source = format!(
            "{}[入口][r] · **甲 | 乙\n丙\n丁\n戊**\n\n`a | b`{}\n\n{}[r]: docs/file.md\n",
            "\n".repeat(80),
            "|".repeat(5000),
            "\n".repeat(80)
        );
        assert_eq!(super::preview_source(&source), source);
        let preview = Preview::new(
            [source.as_str()].into_iter(),
            Theme::new(WindowAppearance::Light),
        );
        let [RenderBlock::Text(text), RenderBlock::Text(next)] = preview.0.as_slice() else {
            panic!("expected two paragraphs");
        };
        assert_eq!(text.text, "入口 · 甲 | 乙\n丙\n丁");
        assert!(text.styles.iter().any(|(range, style)| {
            style.font_weight == Some(FontWeight::SEMIBOLD) && &text.text[range.clone()] == "丁"
        }));
        assert_eq!(&next.text[next.inline[0].clone()], "a | b");
    }

    #[test]
    fn table_like_code_preserves_late_references_without_bypassing_the_next_table_limit() {
        let t = Theme::new(WindowAppearance::Light);
        let sample = format!(
            "{}|\n{}|\n{}",
            "|b".repeat(256),
            "|-".repeat(256),
            "value\n".repeat(128),
        );
        let indented: String = sample.lines().map(|line| format!("    {line}\n")).collect();
        let table = format!(
            "{}|\n{}|\n{}",
            "|x".repeat(256),
            "|---".repeat(256),
            "|一|\n".repeat(256),
        );
        for code in [format!("```txt\n{sample}```\n"), indented] {
            let source = format!("[入口][r]\n\n{code}\n[r]: docs/file.md\n");
            let preview = Preview::new([source.as_str()].into_iter(), t);
            let [RenderBlock::Text(text), RenderBlock::Code(_, _)] = preview.0.as_slice() else {
                panic!("expected reference and code");
            };
            assert_eq!(text.text, "入口");

            let mixed = format!("{code}\n{table}");
            assert!(mixed.len() < super::PREVIEW_SOURCE_BYTES);
            let prefix = super::preview_source(&mixed);
            assert!(prefix.len() < mixed.len());
            let preview = Preview::new([mixed.as_str()].into_iter(), t);
            let [RenderBlock::Code(_, _), RenderBlock::Table(table)] = preview.0.as_slice() else {
                panic!("expected code followed by a bounded table");
            };
            assert_eq!(table.rows[2][0].text, "一");
            assert_eq!(table.rows[2].len(), PREVIEW_COLUMNS);
        }
    }

    #[test]
    fn agent_dialogue_uses_full_source_for_extreme_tables_and_keeps_regular_markdown() {
        let t = Theme::new(WindowAppearance::Light);
        let header = format!("{}|\n{}|\n", "|h".repeat(512), "|---".repeat(512));
        let sparse = format!("{header}{}最后一行", "|x|\n".repeat(512));
        let dense = format!("{header}{}|\n", "|x".repeat(512));
        assert!(super::agent_blocks(&sparse, t).is_empty());
        assert!(super::agent_blocks(&dense, t).is_empty());
        let ordinary = format!("~~~txt\n{sparse}\n~~~\n\n|甲|乙|\n|---|---|\n|**一**|二|\n");
        let blocks = super::agent_blocks(&ordinary, t);
        let [RenderBlock::Code(_, code), RenderBlock::Table(table)] = blocks.as_slice() else {
            panic!("expected full code and formatted table");
        };
        assert!(code.text.contains("最后一行"));
        assert_eq!(table.rows[1][0].text, "一");
        assert_eq!(
            table.rows[1][0].styles[0].1.font_weight,
            Some(FontWeight::SEMIBOLD)
        );
    }

    #[test]
    fn outline_limits_code_tables_and_unbroken_unicode_text() {
        let t = Theme::new(WindowAppearance::Dark);
        let preview = Preview::new(
            [
                "```rs\none\ntwo\nthree\nfour\n```",
                "|列|\n|---|\n|一|\n|二|\n|三|",
                "![替代文字](image.png)",
            ]
            .into_iter(),
            t,
        );
        let [
            RenderBlock::Code(_, code),
            RenderBlock::Table(table),
            RenderBlock::Image(_, alt),
        ] = preview.0.as_slice()
        else {
            panic!("expected code, table and image alt text");
        };
        assert_eq!(code.text, "one\ntwo\nthree");
        assert_eq!(table.rows.len(), PREVIEW_LINES);
        assert_eq!(alt.text, "替代文字");
        let source = "中文".repeat(PREVIEW_BYTES);
        let preview = Preview::new([source.as_str()].into_iter(), t);
        let [RenderBlock::Text(text)] = preview.0.as_slice() else {
            panic!("expected text");
        };
        assert_eq!(
            text.text,
            &source[..source.floor_char_boundary(PREVIEW_BYTES)]
        );
    }
}
