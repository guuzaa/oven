//! Source coordinates stay valid across projections (including attachment slots).
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Paragraph,
    Heading(HeadingLevel),
    Quote,
    List,
    Item,
    Code,
    Rule,
    Table,
    TableRow,
    Image,
}

#[derive(Debug)]
pub struct SourceBlock {
    pub kind: BlockKind,
    pub source: Range<usize>,
    pub depth: usize,
}

/// Preorder spans, including nested blocks. A parent covers its children.
#[derive(Default, Debug)]
pub struct MarkdownIndex {
    pub blocks: Vec<SourceBlock>,
}

pub(crate) fn draft_parser(text: &str) -> Parser<'_> {
    Parser::new_ext(
        text,
        Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH,
    )
}

impl MarkdownIndex {
    pub fn from_parser(parser: Parser<'_>) -> Self {
        let mut index = Self::default();
        index.track(parser).for_each(drop);
        index
    }

    // Index during the same pass that collects inline styles and folds.
    pub(crate) fn track<'a>(
        &mut self,
        parser: Parser<'a>,
    ) -> impl Iterator<Item = (Event<'a>, Range<usize>)> {
        let mut depth = 0;
        parser.into_offset_iter().inspect(move |(event, range)| {
            let level = depth;
            let kind = match event {
                Event::Start(tag) => {
                    depth += 1;
                    match tag {
                        Tag::Paragraph => BlockKind::Paragraph,
                        Tag::Heading { level, .. } => BlockKind::Heading(*level),
                        Tag::BlockQuote(_) => BlockKind::Quote,
                        Tag::List(_) => BlockKind::List,
                        Tag::Item => BlockKind::Item,
                        Tag::CodeBlock(_) => BlockKind::Code,
                        Tag::Table(_) => BlockKind::Table,
                        Tag::TableRow => BlockKind::TableRow,
                        Tag::Image { .. } => BlockKind::Image,
                        _ => return,
                    }
                }
                Event::End(_) => {
                    depth -= 1;
                    return;
                }
                Event::Rule => BlockKind::Rule,
                _ => return,
            };
            self.blocks.push(SourceBlock {
                kind,
                source: range.clone(),
                depth: level,
            });
        })
    }

    /// Partition into disjoint editable rows. Keep blank lines and indentation
    /// on the source side of the projection, even between two styled sections.
    pub fn sections(&self, text: &str) -> Vec<(Range<usize>, BlockKind)> {
        let mut sections: Vec<(Range<usize>, BlockKind)> = Vec::new();
        let mut start = 0;
        for block in &self.blocks {
            match block.kind {
                BlockKind::Heading(_) | BlockKind::Code | BlockKind::Rule => {}
                BlockKind::Item | BlockKind::Quote | BlockKind::Table => {}
                _ => continue,
            }
            let left = text[..block.source.start].rfind('\n').map_or(0, |p| p + 1);
            let last = match block.kind {
                BlockKind::Item | BlockKind::Quote | BlockKind::Heading(_) => block.source.start,
                _ => block.source.end - usize::from(text[block.source.clone()].ends_with('\n')),
            };
            let right = last + text[last..].find('\n').unwrap_or(text.len() - last);
            if left < start {
                if let Some((range, kind)) = sections.last_mut()
                    && range.start == left
                {
                    *kind = block.kind;
                    range.end = right;
                    start = right + 1;
                }
                continue;
            }
            if start < left {
                sections.push((start..left - 1, BlockKind::Paragraph));
            }
            sections.push((left..right, block.kind));
            start = right + 1;
        }
        if start <= text.len() {
            sections.push((start..text.len(), BlockKind::Paragraph));
        }
        sections
    }
}
