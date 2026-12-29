//! Markdown without transcript selection, links, or media requests.
use super::{RenderBlock, Theme, column, markdown, selection::inline_code, ui};
use gpui::{Div, StyledText, div, prelude::*, px, rgb};

const PREVIEW_SOURCE_BYTES: usize = 16 * 1024;
const PREVIEW_LINE_HEIGHT: f32 = 19.;
const PREVIEW_LINES: usize = 3;
const PREVIEW_COLUMNS: usize = 4;
const PREVIEW_BYTES: usize = 4096;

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
            .flat_map(|text| {
                // Even one unsplit line can be several megabytes.
                markdown(&text[..text.floor_char_boundary(PREVIEW_SOURCE_BYTES)], t)
            })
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
    let blocks = markdown(text, t);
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
