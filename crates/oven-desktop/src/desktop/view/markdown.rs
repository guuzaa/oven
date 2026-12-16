//! Keep byte ranges local to each selectable block, even during streaming.
use super::Theme;
use gpui::{Div, FontStyle, FontWeight, HighlightStyle, StyledText, div, prelude::*, px, rgb};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::{fmt::Write, ops::Range};

pub(super) type Styles = Vec<(Range<usize>, HighlightStyle)>;

#[derive(Default)]
pub(super) struct RichText {
    pub text: String,
    pub styles: Styles,
}

pub(super) enum Block {
    Text(RichText),
    Heading(HeadingLevel, RichText),
    Code(String, RichText),
    Table(Table),
}

#[derive(Default)]
pub(super) struct Table {
    pub columns: Vec<Alignment>,
    // The first row is the header. Every cell has its own selection offsets.
    pub rows: Vec<Vec<RichText>>,
}

impl RichText {
    pub fn styled(self) -> StyledText {
        StyledText::new(self.text).with_highlights(self.styles)
    }
}

pub(super) fn heading(container: Div, size: f32) -> Div {
    container
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(size))
}

pub(super) fn code_block(container: Div, theme: Theme) -> Div {
    container
        .bg(rgb(theme.faint))
        .rounded(px(crate::ui::RADIUS))
}

pub(super) fn table_row(index: usize) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .when(index == 0, |row| row.font_weight(FontWeight::SEMIBOLD))
}

pub(super) fn table_cell() -> Div {
    div().min_w_0().flex_1()
}

// Block spacing belongs to the layout. Only remove the list separator we added.
fn flush_text(block: &mut RichText, blocks: &mut Vec<Block>) {
    if block.text.ends_with('\n') {
        block.text.pop();
    }
    if !block.text.is_empty() {
        blocks.push(Block::Text(std::mem::take(block)));
    }
}

pub(super) fn markdown(source: &str, t: Theme) -> Vec<Block> {
    let mut blocks = vec![];
    let mut block = RichText::default();
    let mut language = None;
    let mut table = Table::default();
    let mut row = Vec::new();
    let mut bold = 0;
    let mut italic = 0;
    let mut link = None;
    let mut lists = Vec::new();
    for event in Parser::new_ext(source, Options::ENABLE_TABLES) {
        match event {
            Event::Start(Tag::Strong) => bold += 1,
            Event::End(TagEnd::Strong) => bold -= 1,
            Event::Start(Tag::Heading { .. }) => flush_text(&mut block, &mut blocks),
            Event::End(TagEnd::Heading(level)) => {
                blocks.push(Block::Heading(level, std::mem::take(&mut block)));
            }
            Event::Start(Tag::Emphasis) => italic += 1,
            Event::End(TagEnd::Emphasis) => italic -= 1,
            Event::Start(tag @ (Tag::CodeBlock(_) | Tag::Table(_))) => {
                flush_text(&mut block, &mut blocks);
                match tag {
                    Tag::Table(columns) => table.columns = columns,
                    Tag::CodeBlock(CodeBlockKind::Fenced(info)) => {
                        language = Some(
                            info.split_whitespace()
                                .next()
                                .unwrap_or_default()
                                .to_owned(),
                        )
                    }
                    Tag::CodeBlock(CodeBlockKind::Indented) => language = Some(String::new()),
                    _ => unreachable!(),
                }
            }
            Event::End(TagEnd::CodeBlock) => blocks.push(Block::Code(
                language.take().unwrap_or_default(),
                std::mem::take(&mut block),
            )),
            Event::End(TagEnd::TableCell) => row.push(std::mem::take(&mut block)),
            Event::End(TagEnd::TableHead | TagEnd::TableRow) => {
                table.rows.push(std::mem::take(&mut row));
            }
            Event::End(TagEnd::Table) => blocks.push(Block::Table(std::mem::take(&mut table))),
            Event::Start(Tag::List(start)) => lists.push(start),
            Event::End(TagEnd::List(_)) => {
                lists.pop();
                if lists.is_empty() {
                    flush_text(&mut block, &mut blocks);
                }
            }
            Event::Start(Tag::Item) => {
                if !block.text.is_empty() && !block.text.ends_with('\n') {
                    block.text.push('\n')
                }
                for _ in 1..lists.len() {
                    block.text.push_str("    ")
                }
                if let Some(Some(n)) = lists.last_mut() {
                    write!(block.text, "{n}.  ").unwrap();
                    *n += 1;
                } else {
                    block.text.push_str("•  ")
                }
            }
            Event::End(TagEnd::Paragraph) if lists.is_empty() => {
                flush_text(&mut block, &mut blocks)
            }
            Event::End(TagEnd::Paragraph | TagEnd::Item) => {
                if !block.text.ends_with('\n') {
                    block.text.push('\n')
                }
            }
            Event::HardBreak | Event::SoftBreak => block.text.push('\n'),
            Event::Start(Tag::Link { dest_url, .. }) => {
                link = Some((block.text.len(), dest_url));
            }
            Event::End(TagEnd::Link) => {
                if let Some((start, url)) = link.take() {
                    let label = &block.text[start..];
                    if label.is_empty() {
                        block.text.push_str(&url);
                    } else if !url.is_empty() && label != url.as_ref() {
                        write!(block.text, " ({url})").unwrap();
                    }
                }
            }
            Event::Rule => block.text.push_str("────────\n"),
            e @ (Event::Text(_) | Event::Code(_) | Event::Html(_) | Event::InlineHtml(_)) => {
                let inline = matches!(e, Event::Code(_));
                let (Event::Text(value)
                | Event::Code(value)
                | Event::Html(value)
                | Event::InlineHtml(value)) = e
                else {
                    unreachable!()
                };
                let start = block.text.len();
                block.text.push_str(&value);
                if language.is_none() && (bold > 0 || italic > 0 || inline) {
                    block.styles.push((
                        start..block.text.len(),
                        HighlightStyle {
                            font_weight: (bold > 0).then_some(FontWeight::BOLD),
                            font_style: (italic > 0).then_some(FontStyle::Italic),
                            background_color: inline.then(|| rgb(t.faint).into()),
                            color: inline.then(|| rgb(t.brand).into()),
                            ..Default::default()
                        },
                    ));
                }
            }
            _ => {}
        }
    }
    flush_text(&mut block, &mut blocks);
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prose_blocks_keep_local_ranges_and_compact_lists() {
        let blocks = markdown(
            "## 見出し\n\n**본문**\n줄 바꿈\n\n- 一\n- 二\n\n[文档](https://example.com)\n\n<https://example.com>",
            Theme::new(gpui::WindowAppearance::Light),
        );
        let [
            Block::Heading(HeadingLevel::H2, title),
            Block::Text(body),
            Block::Text(list),
            Block::Text(link),
            Block::Text(url),
        ] = blocks.as_slice()
        else {
            panic!("expected heading, paragraph, list and links")
        };
        assert_eq!(title.text, "見出し");
        assert_eq!(body.text, "본문\n줄 바꿈");
        assert_eq!(&body.text[body.styles[0].0.clone()], "본문");
        assert_eq!(list.text, "•  一\n•  二");
        assert_eq!(link.text, "文档 (https://example.com)");
        assert_eq!(url.text, "https://example.com");
    }

    #[test]
    fn code_keeps_whitespace_and_ranges_restart_after_fence() {
        let t = Theme::new(gpui::WindowAppearance::Light);
        let blocks = markdown(
            "3. **开始**\n4. 第二项\n\n```rust ignore\n  let x = 1;\n```\n**结束**\n\n```\n还在生成",
            t,
        );
        assert_eq!(blocks.len(), 4);
        let [
            Block::Text(start),
            Block::Code(language, code),
            Block::Text(end),
            Block::Code(_, partial),
        ] = blocks.as_slice()
        else {
            panic!("unexpected block sequence")
        };
        assert!(start.text.starts_with("3.  开始\n4.  第二项"));
        assert_eq!(code.text, "  let x = 1;\n");
        assert_eq!(language, "rust");
        assert_eq!(&end.text[end.styles[0].0.clone()], "结束");
        assert_eq!(partial.text, "还在生成");
    }

    #[test]
    fn tables_preserve_cell_styles_alignment_and_surrounding_text() {
        let blocks = markdown(
            "前文\n\n|名称|状态|数量|\n|:---|:---:|---:|\n|**中文**|a\\|b|`12`|\n|空||0|\n\n**后文**",
            Theme::new(gpui::WindowAppearance::Light),
        );
        let [Block::Text(before), Block::Table(table), Block::Text(after)] = blocks.as_slice()
        else {
            panic!("expected a table between paragraphs")
        };
        assert_eq!(before.text.trim(), "前文");
        assert_eq!(
            table.columns,
            [Alignment::Left, Alignment::Center, Alignment::Right]
        );
        assert_eq!(table.rows.len(), 3);
        assert_eq!(table.rows[0][0].text, "名称");
        let cells = &table.rows[1];
        assert_eq!(&cells[0].text[cells[0].styles[0].0.clone()], "中文");
        assert_eq!(cells[1].text, "a|b");
        assert!(cells[2].styles[0].1.background_color.is_some());
        assert!(table.rows[2][1].text.is_empty());
        assert_eq!(&after.text[after.styles[0].0.clone()], "后文");
    }

    #[test]
    fn streaming_table_pads_missing_cells_and_ignores_fenced_pipes() {
        let blocks = markdown(
            "```\nx|y\n---|---\n```\n\nx|y\n---|---\n|生成中",
            Theme::new(gpui::WindowAppearance::Dark),
        );
        let [Block::Code(_, code), Block::Table(table)] = blocks.as_slice() else {
            panic!("expected code then a table")
        };
        assert_eq!(code.text, "x|y\n---|---\n");
        assert_eq!(table.rows[1].len(), 2);
        assert_eq!(table.rows[1][0].text, "生成中");
        assert!(table.rows[1][1].text.is_empty());
    }
}
