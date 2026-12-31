//! Keep byte ranges local to each selectable block, even during streaming.
use super::Theme;
use gpui::{
    Div, FontStyle, FontWeight, HighlightStyle, StrikethroughStyle, div, prelude::*, px, rgb,
};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::{
    collections::BTreeMap,
    fmt::Write,
    ops::Range,
    path::{Component, Path, PathBuf},
};

pub(super) type Styles = Vec<(Range<usize>, HighlightStyle)>;

#[derive(Clone, Default)]
pub(super) struct RichText {
    pub streaming: bool,
    pub text: String,
    pub inline: Vec<Range<usize>>,
    pub prefix: usize,
    pub styles: Styles,
    pub files: Vec<(Range<usize>, PathBuf)>,
}

#[derive(Clone)]
pub(super) enum RenderBlock {
    Text(RichText),
    Heading(HeadingLevel, RichText),
    Code(String, RichText),
    Image(String, RichText),
    Table(Table),
}

#[derive(Clone, Default)]
pub(super) struct Table {
    pub columns: Vec<Alignment>,
    // The first row is the header. Every cell has its own selection offsets.
    pub rows: Vec<Vec<RichText>>,
    // Keep ordinary cells as small as prose. Row keys include the header.
    pub images: BTreeMap<usize, Vec<CellImage>>,
}

#[derive(Clone)]
pub(super) struct CellImage {
    pub column: usize,
    pub source: String,
    pub alt: Range<usize>,
}

impl Table {
    fn push_image(&mut self, column: usize, source: String, alt: Range<usize>) {
        self.images
            .entry(self.rows.len())
            .or_default()
            .push(CellImage {
                column,
                source,
                alt,
            });
    }
}

// Nested images contribute their descriptions to the outer image.
fn image_alt<'a>(events: &mut impl Iterator<Item = Event<'a>>) -> RichText {
    let mut depth = 0;
    let mut alt = RichText::default();
    for event in events {
        match event {
            Event::Start(Tag::Image { .. }) => depth += 1,
            Event::End(TagEnd::Image) if depth > 0 => depth -= 1,
            Event::End(TagEnd::Image) => break,
            Event::Text(value) | Event::Code(value) => alt.text.push_str(&value),
            Event::HardBreak | Event::SoftBreak => alt.text.push(' '),
            _ => {}
        }
    }
    alt
}

fn image_link(target: &str) -> bool {
    target.starts_with("asset:")
        || target.split(['?', '#']).next().is_some_and(|path| {
            Path::new(path)
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    ["png", "jpg", "jpeg"]
                        .iter()
                        .any(|format| ext.eq_ignore_ascii_case(format))
                })
        })
}

pub(super) fn local_path(dest: &str) -> Option<PathBuf> {
    let dest = dest.split(['#', '?']).next()?;
    let path = if dest.starts_with("file:") {
        let url = url::Url::parse(dest).ok()?;
        if url.host().is_some() {
            return None;
        }
        url.to_file_path().ok()?
    } else {
        let plain = percent_encoding::percent_decode_str(dest)
            .decode_utf8()
            .ok()?;
        let name = plain
            .rsplit_once(':')
            .filter(|(_, line)| !line.is_empty() && line.bytes().all(|b| b.is_ascii_digit()))
            .map_or(plain.as_ref(), |(file, _)| file);
        if name.starts_with("//")
            || name.starts_with("\\\\")
            || name.contains('\0')
            || (name.contains(':') && !Path::new(name).is_absolute())
        {
            return None;
        }
        PathBuf::from(name)
    };
    if path.file_name().is_none() || path.components().any(|p| p == Component::ParentDir) {
        return None;
    }
    Some(path.strip_prefix(".").unwrap_or(&path).to_owned())
}

#[derive(Default)]
struct Attributes {
    bold: usize,
    italic: usize,
    strike: usize,
    quote: usize,
}

impl RichText {
    fn list_item(&mut self, quote: usize, lists: &mut [Option<u64>]) {
        if !self.text.is_empty() && !self.text.ends_with('\n') {
            self.text.push('\n')
        }
        for _ in 0..quote {
            self.text.push_str("│ ");
        }
        for _ in 1..lists.len() {
            self.text.push_str("    ")
        }
        if let Some(Some(n)) = lists.last_mut() {
            write!(self.text, "{n}.  ").unwrap();
            *n += 1;
        } else {
            self.text.push_str("•  ")
        }
        self.prefix = self.text.len();
    }

    fn task(&mut self, checked: bool, t: Theme) {
        if let Some(before) = self.text.strip_suffix("•  ") {
            self.text.truncate(before.len());
        }
        let start = self.text.len();
        self.text.push(if checked { '☑' } else { '☐' });
        self.styles.push((
            start..self.text.len(),
            HighlightStyle {
                color: Some(rgb(if checked { t.good } else { t.muted }).into()),
                ..Default::default()
            },
        ));
        self.text.push_str("  ");
        self.prefix = self.text.len();
    }

    fn finish_link(&mut self, start: usize, url: &str) {
        if let Some(path) = local_path(url) {
            if start == self.text.len() {
                self.text.push_str(url);
            }
            self.files.push((start..self.text.len(), path));
            return;
        }
        let label = &self.text[start..];
        if label.is_empty() {
            self.text.push_str(url);
        } else if !url.is_empty() && label != url {
            write!(self.text, " ({url})").unwrap();
        }
    }

    fn append(&mut self, value: &str, t: Theme, attrs: &Attributes, inline: bool, code: bool) {
        let Attributes {
            bold,
            italic,
            strike,
            quote,
        } = *attrs;
        let quoted = quote > 0 && !code;
        if quoted && (self.text.is_empty() || self.text.ends_with('\n')) {
            for _ in 0..quote {
                self.text.push_str("│ ");
            }
        }
        let start = self.text.len();
        self.text.push_str(value);
        if inline && !value.is_empty() {
            self.inline.push(start..self.text.len());
        }
        if !code && (bold > 0 || italic > 0 || strike > 0 || quoted || inline) {
            self.styles.push((
                start..self.text.len(),
                HighlightStyle {
                    font_weight: if inline {
                        Some(FontWeight::NORMAL)
                    } else {
                        (bold > 0).then_some(FontWeight::SEMIBOLD)
                    },
                    font_style: (italic > 0 || quoted).then_some(FontStyle::Italic),
                    strikethrough: (strike > 0).then(|| StrikethroughStyle {
                        thickness: px(1.),
                        ..Default::default()
                    }),

                    color: quoted.then(|| rgb(t.muted).into()),
                    ..Default::default()
                },
            ));
        }
    }

    // Keep markers in the plain-text passage, but give them a separate column
    // when shaping list items so wrapped lines align with the first word.
    pub fn take_marker(&mut self) -> Option<String> {
        let n = std::mem::take(&mut self.prefix);
        if n == 0 {
            return None;
        }
        let marker = self.text.drain(..n).collect();
        self.styles.retain(|(r, _)| r.start >= n);
        for r in self
            .styles
            .iter_mut()
            .map(|(r, _)| r)
            .chain(self.files.iter_mut().map(|(r, _)| r))
            .chain(self.inline.iter_mut())
        {
            r.start -= n;
            r.end -= n;
        }
        Some(marker)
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

// RenderBlock spacing belongs to the layout. Only remove the list separator we added.
fn flush_text(block: &mut RichText, blocks: &mut Vec<RenderBlock>) {
    if block.text.ends_with('\n') {
        block.text.pop();
    }
    if !block.text.is_empty() {
        blocks.push(RenderBlock::Text(std::mem::take(block)));
    }
}

pub(super) fn markdown(source: &str, t: Theme) -> Vec<RenderBlock> {
    let mut blocks = vec![];
    let mut block = RichText::default();
    let mut language = None;
    let mut table = Table::default();
    let mut row = Vec::new();
    let mut attributes = Attributes::default();
    let mut link = None;
    let mut lists = Vec::new();
    let options = Options::ENABLE_MATH
        | Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH;
    let mut events = Parser::new_ext(source, options);
    while let Some(event) = events.next() {
        match event {
            Event::Start(Tag::Image { dest_url, .. }) => {
                link = None;
                let alt = image_alt(&mut events);
                if table.columns.is_empty() {
                    flush_text(&mut block, &mut blocks);
                    blocks.push(RenderBlock::Image(dest_url.into_string(), alt));
                } else {
                    let start = block.text.len();
                    block.append(&alt.text, t, &attributes, false, false);
                    table.push_image(row.len(), dest_url.into_string(), start..block.text.len());
                }
            }
            Event::Start(Tag::Strong) => attributes.bold += 1,
            Event::End(TagEnd::Strong) => attributes.bold -= 1,
            Event::Start(Tag::Heading { .. }) => flush_text(&mut block, &mut blocks),
            Event::End(TagEnd::Heading(level)) => {
                blocks.push(RenderBlock::Heading(level, std::mem::take(&mut block)));
            }
            Event::Start(Tag::Emphasis) => attributes.italic += 1,
            Event::End(TagEnd::Emphasis) => attributes.italic -= 1,
            Event::Start(Tag::Strikethrough) => attributes.strike += 1,
            Event::End(TagEnd::Strikethrough) => attributes.strike -= 1,
            Event::Start(Tag::BlockQuote(_)) => attributes.quote += 1,
            Event::End(TagEnd::BlockQuote(_)) => attributes.quote -= 1,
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
            Event::End(TagEnd::CodeBlock) => blocks.push(RenderBlock::Code(
                language.take().unwrap_or_default(),
                std::mem::take(&mut block),
            )),
            Event::End(TagEnd::TableCell) => row.push(std::mem::take(&mut block)),
            Event::End(TagEnd::TableHead | TagEnd::TableRow) => {
                table.rows.push(std::mem::take(&mut row));
            }
            Event::End(TagEnd::Table) => {
                blocks.push(RenderBlock::Table(std::mem::take(&mut table)))
            }
            Event::Start(Tag::List(start)) => lists.push(start),
            Event::End(TagEnd::List(_)) => {
                lists.pop();
                if lists.is_empty() {
                    flush_text(&mut block, &mut blocks);
                }
            }
            Event::Start(Tag::Item) => {
                flush_text(&mut block, &mut blocks);
                block.list_item(attributes.quote, &mut lists)
            }
            Event::TaskListMarker(checked) => block.task(checked, t),
            Event::End(TagEnd::Paragraph) if lists.is_empty() => {
                flush_text(&mut block, &mut blocks)
            }
            Event::End(TagEnd::Paragraph | TagEnd::Item) => {
                if !block.text.is_empty() && !block.text.ends_with('\n') {
                    block.text.push('\n')
                }
            }
            Event::InlineHtml(tag)
                if ["<br>", "<br/>", "<br />"]
                    .iter()
                    .any(|form| tag.eq_ignore_ascii_case(form)) =>
            {
                block.text.push('\n')
            }
            Event::HardBreak | Event::SoftBreak => block.text.push('\n'),
            Event::Start(Tag::Link { dest_url, .. }) => {
                link = Some((block.text.len(), dest_url));
            }
            Event::End(TagEnd::Link) => {
                if let Some((start, url)) = link.take() {
                    if !table.columns.is_empty() && image_link(&url) {
                        table.push_image(row.len(), url.into_string(), start..block.text.len());
                    } else {
                        block.finish_link(start, &url);
                    }
                }
            }
            Event::InlineMath(value) | Event::DisplayMath(value) => {
                let start = block.text.len();
                block.text.push_str(&oven_editor::formula(&value));
                block.styles.push((
                    start..block.text.len(),
                    HighlightStyle {
                        font_style: Some(FontStyle::Italic),
                        background_color: Some(rgb(t.faint).into()),
                        ..Default::default()
                    },
                ));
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
                block.append(&value, t, &attributes, inline, language.is_some());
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
    fn inline_breaks_wrap_quotes_and_cells_but_leave_code_literal() {
        let blocks = markdown(
            "> 甲<br>乙\n\n|状态|\n|---|\n|一<BR />**二**<br/>`<br>`|",
            Theme::new(gpui::WindowAppearance::Light),
        );
        let [RenderBlock::Text(quote), RenderBlock::Table(table)] = blocks.as_slice() else {
            panic!("expected quote and table")
        };
        assert_eq!(quote.text, "│ 甲\n│ 乙");
        let cell = &table.rows[1][0];
        assert_eq!(cell.text, "一\n二\n<br>");
        assert_eq!(&cell.text[cell.styles[0].0.clone()], "二");
    }

    #[test]
    fn hanging_indent_keeps_code_and_file_link_offsets_local() {
        let mut blocks = markdown(
            "- [x] **中文** [`src/lib.rs`](src/lib.rs)\n- 另一个",
            Theme::new(gpui::WindowAppearance::Light),
        );
        let RenderBlock::Text(first) = &mut blocks[0] else {
            panic!()
        };
        assert_eq!(first.take_marker().as_deref(), Some("☑  "));
        assert_eq!(&first.text[first.styles[0].0.clone()], "中文");
        assert_eq!(&first.text[first.inline[0].clone()], "src/lib.rs");
        assert_eq!(first.files[0].0, first.inline[0]);
    }

    #[test]
    fn numbered_list_resumes_after_code_without_blank_line() {
        let blocks = markdown(
            "1. 运行\n\n   ```sh\n   echo ok\n   ```\n\n2. 查看",
            Theme::new(gpui::WindowAppearance::Light),
        );
        let [_, RenderBlock::Code(_, _), RenderBlock::Text(next)] = blocks.as_slice() else {
            panic!("expected list interrupted by code")
        };
        assert_eq!(next.text, "2.  查看");
    }

    #[test]
    fn file_targets_decode_once_and_ignore_non_workspace_schemes() {
        for url in [
            "../outside",
            "%2e%2e/out",
            "https://example.org",
            "//host/path",
            "mailto:a@b",
            "file://other/dir",
            "#section",
        ] {
            assert!(local_path(url).is_none(), "{url}");
        }
        assert_eq!(
            local_path("./%E4%B8%AD%20a.md#L4").unwrap(),
            Path::new("中 a.md")
        );
        assert_eq!(local_path("lib.rs:17").unwrap(), Path::new("lib.rs"));
        let blocks = markdown(
            "见 [说明](docs/notes.md) 和 `src/main.rs`。$x^2$",
            Theme::new(gpui::WindowAppearance::Light),
        );
        let [RenderBlock::Text(body)] = blocks.as_slice() else {
            panic!()
        };
        assert_eq!(body.text, "见 说明 和 src/main.rs。x²");
        assert_eq!(body.files.len(), 1);
        assert_eq!(&body.text[body.files[0].0.clone()], "说明");
        assert_eq!(&body.text[body.inline[0].clone()], "src/main.rs");
    }

    #[test]
    fn only_explicit_file_links_are_clickable() {
        let blocks = markdown(
            "std.mem src/main.rs `std.mem` `src/main.rs`\n\n```zig\nstd.mem src/main.rs\n```\n\n| 代码 | 文件 |\n|---|---|\n| `std.mem` | [入口](src/main.rs) |",
            Theme::new(gpui::WindowAppearance::Light),
        );
        let [
            RenderBlock::Text(text),
            RenderBlock::Code(_, code),
            RenderBlock::Table(table),
        ] = blocks.as_slice()
        else {
            panic!("expected text, code and table")
        };
        assert_eq!(text.inline.len(), 2);
        assert!(text.files.is_empty() && code.files.is_empty());
        assert!(table.rows[1][0].files.is_empty());
        assert_eq!(
            table.rows[1][1].files,
            [(0.."入口".len(), PathBuf::from("src/main.rs"))]
        );
    }

    #[test]
    fn inline_image_keeps_its_alt_text() {
        let t = Theme::new(gpui::WindowAppearance::Light);
        let blocks = markdown("left![**alt** label](pic.png)right", t);
        assert!(
            matches!(blocks.as_slice(),[RenderBlock::Text(_),RenderBlock::Image(src,alt),RenderBlock::Text(_)] if src=="pic.png" && alt.text=="alt label")
        );
    }
    #[test]
    fn prose_blocks_keep_local_ranges_and_compact_lists() {
        let blocks = markdown(
            "## 見出し\n\n**본문**\n줄 바꿈\n\n- 一\n- 二\n\n[文档](https://example.com)\n\n<https://example.com>",
            Theme::new(gpui::WindowAppearance::Light),
        );
        let [
            RenderBlock::Heading(HeadingLevel::H2, title),
            RenderBlock::Text(body),
            RenderBlock::Text(list),
            RenderBlock::Text(second),
            RenderBlock::Text(link),
            RenderBlock::Text(url),
        ] = blocks.as_slice()
        else {
            panic!("expected heading, paragraph, list and links")
        };
        assert_eq!(title.text, "見出し");
        assert_eq!(body.text, "본문\n줄 바꿈");
        assert_eq!(&body.text[body.styles[0].0.clone()], "본문");
        assert_eq!(list.text, "•  一");
        assert_eq!(second.text, "•  二");
        assert_eq!(link.text, "文档 (https://example.com)");
        assert_eq!(url.text, "https://example.com");
    }

    #[test]
    fn checklist_and_strikethrough_render_in_replies_with_local_ranges() {
        let text = "- [ ] 未完成\n- [x] ~~已完成~~\n- 普通\n\n1. [X] 编号\n\n> 引用\n> 下一行\n\n```\n- [x] raw\n```";
        let blocks = markdown(text, Theme::new(gpui::WindowAppearance::Light));
        let [
            RenderBlock::Text(first),
            RenderBlock::Text(tasks),
            RenderBlock::Text(last),
            RenderBlock::Text(ordered),
            RenderBlock::Text(quote),
            RenderBlock::Code(_, code),
        ] = blocks.as_slice()
        else {
            panic!("expected checklist, ordered task, quote and literal code")
        };
        assert_eq!(first.text, "☐  未完成");
        assert_eq!(tasks.text, "☑  已完成");
        assert_eq!(last.text, "•  普通");
        assert!(
            tasks
                .styles
                .iter()
                .any(|(r, s)| &tasks.text[r.clone()] == "已完成" && s.strikethrough.is_some())
        );
        assert_eq!(ordered.text, "1.  ☑  编号");
        assert_eq!(quote.text, "│ 引用\n│ 下一行");
        assert_eq!(code.text, "- [x] raw\n");
    }

    #[test]
    fn code_keeps_whitespace_and_ranges_restart_after_fence() {
        let t = Theme::new(gpui::WindowAppearance::Light);
        let blocks = markdown(
            "3. **开始**\n4. 第二项\n\n```rust ignore\n  let x = 1;\n```\n**结束**\n\n```\n还在生成",
            t,
        );
        assert_eq!(blocks.len(), 5);
        let [
            RenderBlock::Text(start),
            RenderBlock::Text(second),
            RenderBlock::Code(language, code),
            RenderBlock::Text(end),
            RenderBlock::Code(_, partial),
        ] = blocks.as_slice()
        else {
            panic!("unexpected block sequence")
        };
        assert_eq!(start.text, "3.  开始");
        assert_eq!(second.text, "4.  第二项");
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
        let [
            RenderBlock::Text(before),
            RenderBlock::Table(table),
            RenderBlock::Text(after),
        ] = blocks.as_slice()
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
        assert_eq!(cells[2].styles[0].1.color, None);
        assert_eq!(&cells[2].text[cells[2].inline[0].clone()], "12");
        assert!(table.rows[2][1].text.is_empty());
        assert_eq!(&after.text[after.styles[0].0.clone()], "后文");
    }

    #[test]
    fn table_images_keep_cell_text_file_ranges_and_source_order() {
        let blocks = markdown(
            "|![示例](head.png)|图片|\n|---|---|\n|[源码](app.rs)|前 `字` ![浅](a.png)![](asset:abc) 后 [代码](src.rs)|\n|[查看](pic.JPG)|\t`![说明](skip.png)`|\n\n![外](outside.png)",
            Theme::new(gpui::WindowAppearance::Light),
        );
        let [RenderBlock::Table(table), RenderBlock::Image(url, alt)] = blocks.as_slice() else {
            panic!("expected a table followed by one image");
        };
        assert_eq!(url, "outside.png");
        assert_eq!(alt.text, "外");
        let cell = &table.rows[1][1];
        assert_eq!(cell.text, "前 字 浅 后 代码");
        assert_eq!(&cell.text[cell.files[0].0.clone()], "代码");
        assert_eq!(table.images[&0][0].source, "head.png");
        let images = &table.images[&1];
        assert_eq!(images.len(), 2);
        assert_eq!(images[0].column, 1);
        assert_eq!(images[0].source, "a.png");
        assert_eq!(&cell.text[images[0].alt.clone()], "浅");
        assert_eq!(images[1].source, "asset:abc");
        assert!(images[1].alt.is_empty());
        assert_eq!(table.images[&2].len(), 1);
        assert_eq!(table.images[&2][0].source, "pic.JPG");
        assert_eq!(table.rows[2][1].text, "![说明](skip.png)");
    }

    #[test]
    fn streaming_table_pads_missing_cells_and_ignores_fenced_pipes() {
        let blocks = markdown(
            "```\nx|y\n---|---\n```\n\nx|y\n---|---\n|生成中",
            Theme::new(gpui::WindowAppearance::Dark),
        );
        let [RenderBlock::Code(_, code), RenderBlock::Table(table)] = blocks.as_slice() else {
            panic!("expected code then a table")
        };
        assert_eq!(code.text, "x|y\n---|---\n");
        assert_eq!(table.rows[1].len(), 2);
        assert_eq!(table.rows[1][0].text, "生成中");
        assert!(table.rows[1][1].text.is_empty());
    }
}
