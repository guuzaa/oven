mod mapping;
mod math;
use crate::index::{MarkdownIndex, draft_parser};
pub use mapping::Mapping;
use mapping::{Fold, Mark};
use pulldown_cmark::{CodeBlockKind, Event, Tag, TagEnd};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Style {
    Bold,
    Italic,
    Heading(u8),
    Strike,
    InlineCode,
    Code,
    Syntax(String),
    Task(bool),
    Quote,
    Link,
    Marker,
}

#[derive(Default, Debug)]
pub struct Presentation {
    pub index: MarkdownIndex,
    pub text: String,
    pub styles: Vec<(Range<usize>, Style)>,
    pub mapping: Mapping,
}

pub fn formula(source: &str) -> String {
    let mut marks = Vec::new();
    math::symbols(source, 0, &mut marks);
    let mut output = String::with_capacity(source.len());
    let mut last = 0;
    for (r, symbol) in marks {
        output.push_str(&source[last..r.start]);
        output.push_str(symbol.symbol());
        last = r.end;
    }
    output.push_str(&source[last..]);
    output
}

impl Presentation {
    /// Rendering depends only on the source. Reflow during pointer selection
    /// would change the text underneath the next hit test.
    pub fn new(source: String) -> Self {
        Self::with_objects(source, true, [], "")
    }

    pub fn source(source: String) -> Self {
        Self::with_objects(source, false, [], "")
    }

    fn fenced_code(
        &mut self,
        block: &Range<usize>,
        info: &str,
        mut lines: impl Iterator<Item = Range<usize>>,
    ) {
        let Some(first) = lines.next() else {
            self.styles.push((block.clone(), Style::Marker));
            return;
        };
        let end = lines.last().map_or(first.end, |last| last.end);
        self.styles.push((block.start..first.start, Style::Marker));
        if end < block.end {
            self.styles.push((end..block.end, Style::Marker));
        }
        if let Some(language) = info.split_whitespace().next() {
            self.styles
                .push((first.start..end, Style::Syntax(language.into())));
        }
    }

    pub fn with_objects(
        source: String,
        fold: bool,
        objects: impl IntoIterator<Item = Range<usize>>,
        slot: &'static str,
    ) -> Self {
        let mut result = Self::default();
        let mut marks = Vec::new();
        let mut bullet = None;
        let mut quote_depth = 0;
        let mut index = MarkdownIndex::default();
        let mut events = index.track(draft_parser(&source));
        while let Some((event, r)) = events.next() {
            let value = &source[r.clone()];
            let (style, width) = match event {
                Event::Start(Tag::Strong) => (Style::Bold, 2),
                Event::Start(Tag::Emphasis) => (Style::Italic, 1),
                Event::Start(Tag::Strikethrough) => {
                    (Style::Strike, if value.starts_with("~~") { 2 } else { 1 })
                }
                Event::Code(_) => (
                    Style::InlineCode,
                    value.bytes().take_while(|&b| b == b'`').count(),
                ),
                Event::Start(Tag::Heading { level, .. }) => {
                    heading_marks(&mut marks, value, r.start);
                    (Style::Heading(level as u8), 0)
                }
                Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
                    let body = events
                        .by_ref()
                        .take_while(|(e, _)| *e != Event::End(TagEnd::CodeBlock));
                    result.fenced_code(&r, &info, body.map(|(_, range)| range));
                    (Style::Code, 0)
                }
                Event::Start(Tag::CodeBlock(_)) => (Style::Code, 0),
                Event::Start(Tag::Item) => {
                    let body = value.trim_start();
                    let start = r.end - body.len();
                    let end = start + body.find(char::is_whitespace).unwrap_or(body.len());
                    bullet = None;
                    if fold && matches!(&source[start..end], "-" | "*" | "+") {
                        bullet = Some(marks.len());
                        marks.push((start..end, Mark::Bullet));
                    } else {
                        result.styles.push((start..end, Style::Marker));
                    }
                    continue;
                }
                Event::TaskListMarker(checked) if fold => {
                    // Loose lists can emit Start(Paragraph) between the item and its task.
                    if let Some(index) = bullet.take() {
                        marks[index].0.end = r.end;
                        marks[index].1 = Mark::Task(checked);
                    } else {
                        marks.push((r, Mark::Task(checked)));
                    }
                    continue;
                }
                Event::Rule if fold => {
                    let start = r.end - value.trim_start().len();
                    marks.push((start..start + value.trim().len(), Mark::Rule));
                    continue;
                }
                Event::Rule => (Style::Marker, 0),
                Event::Start(Tag::BlockQuote(_)) => {
                    quote_depth += 1;
                    if fold {
                        quote_marks(&mut marks, &mut result.styles, value, r.start, quote_depth);
                        continue;
                    }
                    (Style::Quote, 0)
                }
                Event::End(TagEnd::BlockQuote(_)) => {
                    quote_depth -= 1;
                    continue;
                }
                Event::Start(Tag::Link { .. }) => (Style::Link, 0),
                Event::TaskListMarker(checked) => (Style::Task(checked), 0),
                _ => continue,
            };
            if width > 0
                && value.len() > width * 2
                && value.get(..width) == value.get(value.len() - width..)
            {
                marks.push((r.start..r.start + width, Mark::Open(r.end - width)));
                marks.push((r.end - width..r.end, Mark::Close(r.start + width)));
            }
            result.styles.push((r, style));
        }
        drop(events);
        result.index = index;
        if !fold {
            result
                .styles
                .extend(marks.drain(..).map(|(r, ..)| (r, Style::Marker)));
        }
        marks.extend(objects.into_iter().map(|range| (range, Mark::Object(slot))));
        result.project(source, marks)
    }

    fn project(mut self, source: String, mut marks: Vec<(Range<usize>, Mark)>) -> Self {
        marks.sort_unstable_by_key(|(r, ..)| r.start);
        let mut last = 0;
        for (range, kind) in marks {
            if range.start < last {
                continue;
            }
            self.text.push_str(&source[last..range.start]);
            last = range.end;
            let visible = self.text.len();
            self.text.push_str(kind.symbol());
            if let Some(style) = kind.style() {
                self.styles.push((range.clone(), style));
            }
            self.mapping.0.push(Fold {
                range,
                visible,
                kind,
            });
        }
        if last == 0 {
            self.text = source;
        } else {
            self.text.push_str(&source[last..]);
            for (r, _) in &mut self.styles {
                *r = self.mapping.visible(r.start)..self.mapping.visible(r.end);
            }
        }
        self
    }
}

fn heading_marks(marks: &mut Vec<(Range<usize>, Mark)>, value: &str, start: usize) {
    let line = value.trim_end_matches(['\n', '\r']);
    let n = line.bytes().take_while(|&b| b == b'#').count();
    if n == 0 || !line[n..].starts_with([' ', '\t']) {
        return;
    }
    let content = n + 1;
    if line[content..].trim().is_empty() {
        marks.push((start..start + content, Mark::Open(start + content)));
        return;
    }
    let line = line.trim_end();
    let without_hashes = line.trim_end_matches('#');
    let end = if without_hashes.ends_with([' ', '\t']) {
        without_hashes.trim_end().len()
    } else {
        line.len()
    };
    if end > content {
        marks.push((start..start + content, Mark::Open(start + end)));
        if end < line.len() {
            marks.push((
                start + end..start + line.len(),
                Mark::Close(start + content),
            ));
        }
    }
}

// A nested quote starts at its own '>' on the first line. Continuation
// lines include all ancestor prefixes, and lazy continuations may omit them.
fn quote_marks(
    marks: &mut Vec<(Range<usize>, Mark)>,
    styles: &mut Vec<(Range<usize>, Style)>,
    value: &str,
    mut start: usize,
    depth: usize,
) {
    for (i, line) in value.split_inclusive('\n').enumerate() {
        let mut body = line.trim_start();
        for _ in 1..if i == 0 { 1 } else { depth } {
            let Some(rest) = body.strip_prefix('>') else {
                break;
            };
            body = rest.trim_start();
        }
        if body.starts_with('>') {
            let at = start + line.len() - body.len();
            marks.push((at..at + 1, Mark::Quote));
            // A literal line break leaves the quote in the rich editor, even
            // when CommonMark treats the unmarked line as a lazy continuation.
            styles.push((
                at..start + line.trim_end_matches(['\r', '\n']).len(),
                Style::Quote,
            ));
        }
        start += line.len();
    }
}
