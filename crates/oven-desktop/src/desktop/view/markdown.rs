//! Keep byte ranges local to each selectable block, even during streaming.
use super::Theme;
use gpui::{FontStyle, FontWeight, HighlightStyle, rgb};
use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag, TagEnd};
use std::{fmt::Write, ops::Range};

pub(super) type Styles = Vec<(Range<usize>, HighlightStyle)>;

#[derive(Default)]
pub(super) struct Block {
    pub text: String,
    pub styles: Styles,
    pub language: Option<String>,
}

pub(super) fn markdown(source: &str, t: Theme) -> Vec<Block> {
    let mut blocks = vec![];
    let mut block = Block::default();
    let mut bold = 0;
    let mut italic = 0;
    let mut lists = Vec::new();
    for event in Parser::new(source) {
        match event {
            Event::Start(Tag::Strong | Tag::Heading { .. }) => bold += 1,
            Event::End(TagEnd::Strong) => bold -= 1,
            Event::End(TagEnd::Heading(_)) => {
                bold -= 1;
                block.text.push('\n')
            }
            Event::Start(Tag::Emphasis) => italic += 1,
            Event::End(TagEnd::Emphasis) => italic -= 1,
            Event::Start(Tag::CodeBlock(kind)) => {
                if !block.text.is_empty() {
                    blocks.push(std::mem::take(&mut block))
                }
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => info
                        .split_whitespace()
                        .next()
                        .unwrap_or_default()
                        .to_owned(),
                    CodeBlockKind::Indented => String::new(),
                };
                block.language = Some(lang);
            }
            Event::End(TagEnd::CodeBlock) => blocks.push(std::mem::take(&mut block)),
            Event::Start(Tag::List(start)) => lists.push(start),
            Event::End(TagEnd::List(_)) => {
                lists.pop();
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
            Event::End(TagEnd::Paragraph | TagEnd::Item) => {
                if !block.text.ends_with('\n') {
                    block.text.push('\n')
                }
            }
            Event::HardBreak | Event::SoftBreak => block.text.push('\n'),
            Event::Start(Tag::Link { dest_url, .. }) => {
                block.text.push_str(&dest_url);
                block.text.push(' ')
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
                if block.language.is_none() && (bold > 0 || italic > 0 || inline) {
                    block.styles.push((
                        start..block.text.len(),
                        HighlightStyle {
                            font_weight: (bold > 0).then_some(FontWeight::BOLD),
                            font_style: (italic > 0).then_some(FontStyle::Italic),
                            background_color: inline.then(|| rgb(t.faint).into()),
                            color: inline.then(|| rgb(t.accent).into()),
                            ..Default::default()
                        },
                    ));
                }
            }
            _ => {}
        }
    }
    if !block.text.is_empty() {
        blocks.push(block)
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn code_keeps_whitespace_and_ranges_restart_after_fence() {
        let t = Theme::new(gpui::WindowAppearance::Light);
        let blocks = markdown(
            "3. **开始**\n4. 第二项\n\n```rust ignore\n  let x = 1;\n```\n**结束**\n\n```\n还在生成",
            t,
        );
        assert_eq!(blocks.len(), 4);
        assert!(blocks[0].text.starts_with("3.  开始\n4.  第二项"));
        assert_eq!(blocks[1].text, "  let x = 1;\n");
        assert_eq!(blocks[1].language.as_deref(), Some("rust"));
        assert_eq!(&blocks[2].text[blocks[2].styles[0].0.clone()], "结束");
        assert_eq!(blocks[3].text, "还在生成");
    }
}
