pub(crate) mod typing;
use super::{Change, Edit, Format, HeadingLevel, insert, lines, remove};
use std::ops::Range;

fn ordered_digits<'a>(token: &'a str, suffix: &[char]) -> Option<&'a str> {
    let digits = token.strip_suffix(suffix)?;
    ((1..=9).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()))
        .then_some(digits)
}

struct Marker<'a> {
    kind: Format,
    prefix: &'a str,
    task: bool,
}

impl<'a> Marker<'a> {
    fn parse(body: &'a str) -> Option<Self> {
        if body.starts_with('>') {
            return Some(Self {
                kind: Format::Quote,
                prefix: &body[..quote_width(body)],
                task: false,
            });
        }
        let (token, rest) = body.split_once([' ', '\t'])?;
        let kind = match token {
            "-" | "*" | "+" => Format::Bullet,
            _ if token.bytes().all(|b| b == b'#') => {
                Format::Heading(HeadingLevel::try_from(token.len()).ok()?)
            }
            _ => {
                ordered_digits(token, &['.', ')'])?;
                Format::Ordered
            }
        };
        let mut prefix = &body[..token.len() + 1];

        let task = matches!(kind, Format::Bullet | Format::Ordered)
            && matches!(rest.get(..3), Some("[ ]" | "[x]" | "[X]"))
            && matches!(rest.as_bytes().get(3), Some(b' ' | b'\t'));
        if task {
            prefix = &body[..prefix.len() + 4];
        }
        Some(Self { kind, prefix, task })
    }

    fn matches(&self, format: Format) -> bool {
        match format {
            Format::Task => self.task,
            _ => self.kind == format && !self.task,
        }
    }

    fn next(&self) -> String {
        let mut next = if self.kind == Format::Ordered {
            let (digits, suffix) = self.prefix.split_at(self.prefix.find(['.', ')']).unwrap());
            let number = digits.parse::<u32>().unwrap() + 1;
            format!("{number:0width$}{}", &suffix[..2], width = digits.len())
        } else {
            self.prefix[..2].to_owned()
        };
        if self.task {
            next.push_str("[ ] ");
        }
        next
    }
}

fn quote_width(marker: &str) -> usize {
    if marker.starts_with("> ") || marker.starts_with(">\t") {
        2
    } else {
        1
    }
}

fn content(line: &str, skip_quotes: bool) -> &str {
    let mut body = line.trim_start_matches([' ', '\t']);
    if skip_quotes {
        while let Some(rest) = body.strip_prefix('>') {
            body = rest.trim_start_matches([' ', '\t']);
        }
    }
    body
}

pub fn heading_at(text: &str, caret: usize) -> Option<HeadingLevel> {
    let line = &text[lines(text, caret..caret)];
    match Marker::parse(content(line, true))?.kind {
        Format::Heading(level) => Some(level),
        _ => None,
    }
}

pub(super) fn inline_body(line: &str) -> &str {
    let mut body = content(line, true);
    while let Some(marker) = Marker::parse(body) {
        body = body[marker.prefix.len()..].trim_start();
    }
    body.trim_start()
}

pub(super) fn toggle(format: Format, text: &str, selection: Range<usize>) -> Change {
    let block = lines(text, selection.clone());
    let value = &text[block.clone()];
    let multiline = value.contains('\n');
    let mut at = block.start;
    let mut targets = Vec::new();
    for line in value.split('\n') {
        let body = content(line, format != Format::Quote);
        if !body.is_empty() || !multiline || format == Format::Quote {
            let marker = Marker::parse(body).filter(|m| match format {
                Format::Heading(_) | Format::Paragraph => matches!(m.kind, Format::Heading(_)),
                Format::Quote => m.kind == format,
                _ => matches!(m.kind, Format::Bullet | Format::Ordered),
            });
            targets.push((at + line.len() - body.len(), marker));
        }
        at += line.len() + 1;
    }
    let unmark = targets
        .iter()
        .all(|(_, m)| m.as_ref().is_some_and(|m| m.matches(format)));
    let mut edits = Vec::new();
    for (i, (start, marker)) in targets.into_iter().enumerate().rev() {
        let old = marker.as_ref().map_or("", |m| m.prefix);
        let range = start..start + old.len();
        if unmark || format == Format::Paragraph {
            if !range.is_empty() {
                edits.push(remove(range));
            }
        } else if !marker.is_some_and(|m| m.matches(format)) {
            let insert = match format {
                Format::Heading(level) => format!("{} ", "#".repeat(level as usize)),
                Format::Quote => "> ".into(),
                Format::Bullet => "- ".into(),
                Format::Task => "- [ ] ".into(),
                Format::Ordered => format!("{}. ", i + 1),
                _ => unreachable!(),
            };
            edits.push(Edit { range, insert });
        }
    }
    Change::rebase(edits, selection)
}

impl Change {
    fn rebase(edits: Vec<Edit>, selection: Range<usize>) -> Self {
        let shift = |mut pos: usize| {
            for edit in &edits {
                if pos >= edit.range.start {
                    pos = pos.max(edit.range.end) - edit.range.len() + edit.insert.len();
                }
            }
            pos
        };
        Change {
            selection: shift(selection.start)..shift(selection.end),
            edits,
        }
    }
}

/// Enter inherits the enclosing quotes and indentation. An empty item exits
/// just its own level, leaving any outer quote in place.
pub fn newline(text: &str, r: Range<usize>) -> Edit {
    let literal = || Edit {
        range: r.clone(),
        insert: "\n".into(),
    };
    if !r.is_empty() {
        return literal();
    }
    let line = lines(text, r.clone());
    let head = &text[line.start..r.start];
    let body = content(head, true);
    let outer = &head[..head.len() - body.len()];
    let marker = Marker::parse(body);
    if r.end == line.end
        && marker
            .as_ref()
            .is_some_and(|m| matches!(m.kind, Format::Heading(_)) && body == m.prefix)
        && !typing::in_code(text, r.start)
    {
        return remove(line.start + outer.len()..line.end);
    }
    let marker = marker.filter(|m| matches!(m.kind, Format::Bullet | Format::Ordered));
    if (marker.is_none() && !outer.contains('>')) || typing::in_code(text, r.start) {
        return literal();
    }
    if r.end == line.end
        && body[marker.as_ref().map_or(0, |m| m.prefix.len())..]
            .trim()
            .is_empty()
    {
        let keep = if marker.is_some() {
            outer.len()
        } else {
            outer.rfind('>').unwrap()
        };
        let keep = outer[..keep]
            .rfind('>')
            .map_or(0, |i| i + quote_width(&outer[i..keep]));
        return remove(line.start + keep..line.end);
    }
    let next = marker.map_or_else(String::new, |m| m.next());
    insert(r.start, format!("\n{outer}{next}"))
}
