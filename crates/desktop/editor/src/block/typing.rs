use super::{Marker, content};
use crate::index::draft_parser;
use crate::{BlockKind, Change, Edit, Format, MarkdownIndex, insert, lines, remove};
use pulldown_cmark::{CodeBlockKind, Event, Tag};
use std::ops::Range;

pub(super) fn in_code(text: &str, at: usize) -> bool {
    draft_parser(text)
        .into_offset_iter()
        .take_while(|(_, r)| r.start <= at)
        .any(|(event, r)| {
            matches!(event, Event::Start(Tag::CodeBlock(_)))
                && (at < r.end || at == text.len() && at == r.end)
        })
}

/// Only a typed space triggers aliases. Paste and IME preedit stay literal.
pub fn space_shortcut(text: &str, at: usize) -> Option<Edit> {
    let line = text[..at].rsplit('\n').next()?;
    let token = content(line, true);
    let replacement = match token {
        "[]" | "[ ]" | "【】" => "- [ ] ".to_owned(),
        "- []" | "- 【】" => "- [ ] ".to_owned(),
        "》" => "> ".to_owned(),
        _ => {
            let digits = token.strip_suffix('。')?;
            if !(1..=9).contains(&digits.len()) || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            format!("{digits}. ")
        }
    };
    let start = at - token.len();
    (!in_code(text, start)).then_some(Edit {
        range: start..at,
        insert: replacement,
    })
}

/// A closing fence or a line inside an existing block must never open a new pair.
pub fn fence_enter(text: &str, at: usize) -> Option<Change> {
    let line = lines(text, at..at);
    if at != line.end {
        return None;
    }
    let head = &text[line.clone()];
    let token = head.trim_start_matches(' ');
    let lang = token.strip_prefix("```")?;
    if lang.chars().any(|c| c.is_whitespace() || c == '`') {
        return None;
    }
    let start = at - token.len();
    let (_, range) = draft_parser(text).into_offset_iter().find(|(event, r)| {
        matches!(
            event,
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_)))
        ) && r.start == start
    })?;
    if text[at..range.end].lines().skip(1).any(|line| {
        let line = line.trim();
        line.len() >= 3 && line.bytes().all(|b| b == b'`')
    }) {
        return None;
    }
    let indent = &text[line.start..start];
    let caret = at + 1 + indent.len();
    Some(Change {
        edits: vec![insert(at, &format!("\n{indent}\n{indent}```"))],
        selection: caret..caret,
    })
}

/// Remove one structural prefix. Leave inline formatting around the first word intact.
pub fn backspace(text: &str, at: usize) -> Option<Edit> {
    let line = lines(text, at..at);
    let raw = &text[line.clone()];
    let body = content(raw, true);
    let start = line.end - body.len();
    let r = if let Some(marker) = Marker::parse(body)
        && at == start + marker.prefix.len()
    {
        start..at
    } else if at == start && body.starts_with('#') {
        let marker = Marker::parse(body)?;
        start..start + marker.prefix.len()
    } else if at == start
        && let Some(quote) = raw[..start - line.start].rfind('>')
    {
        line.start + quote..at
    } else {
        return None;
    };
    (!in_code(text, r.start)).then(|| remove(r))
}

fn ordinal(line: &str) -> Option<u32> {
    let marker = Marker::parse(line.trim_start())?;
    if marker.kind != Format::Ordered {
        return None;
    }
    marker.prefix.split_once(['.', ')'])?.0.parse().ok()
}

fn list_width(text: &str) -> Option<usize> {
    let marker = Marker::parse(text.trim_start())?;
    matches!(marker.kind, Format::Bullet | Format::Ordered)
        .then_some(marker.prefix.len() - if marker.task { 4 } else { 0 })
}

/// Shift a list item with its continuation lines and descendants as one transaction.
pub fn indent_list(text: &str, selection: Range<usize>, outdent: bool) -> Option<Change> {
    let selected = lines(text, selection.clone());
    let index = MarkdownIndex::from_parser(draft_parser(text));
    let first = index
        .blocks
        .iter()
        .find(|b| b.kind == BlockKind::Item && selected.contains(&b.source.start))?;
    let list = index.blocks.iter().rev().find(|b| {
        b.kind == BlockKind::List
            && b.depth + 1 == first.depth
            && b.source.contains(&first.source.start)
    })?;
    let peers = || {
        index.blocks.iter().filter(|b| {
            b.kind == BlockKind::Item
                && b.depth == first.depth
                && list.source.contains(&b.source.start)
        })
    };
    let mut siblings = peers()
        .filter(|b| selected.contains(&b.source.start))
        .peekable();
    let end = siblings.clone().next_back()?.source.end;
    let begin = text[..first.source.start].rfind('\n').map_or(0, |i| i + 1);
    let previous =
        if outdent {
            index.blocks.iter().rev().find(|b| {
                b.kind == BlockKind::Item && b.source.start < begin && b.source.end > begin
            })
        } else {
            peers().rev().find(|b| b.source.start < begin)
        };
    let width = previous
        .and_then(|b| list_width(&text[b.source.clone()]))
        .unwrap_or(2);
    // CommonMark requires 1 to interrupt a paragraph with a nested ordered list.
    // On outdent continue the containing item's numbering.
    let mut number = if outdent {
        previous
            .and_then(|b| ordinal(&text[b.source.clone()]))
            .map(|n| n + 1)
    } else {
        previous.map(|_| 1)
    };
    let mut edits = Vec::new();
    let mut pos = begin;
    for line in text[begin..end].split_inclusive('\n') {
        let line_start = pos;
        pos += line.len();
        if line.trim().is_empty() {
            continue;
        }
        let prefix = line.len() - content(line, true).len();
        let outer = line[..prefix].rfind("> ").map_or(0, |i| i + 2);
        let at = line_start + outer;
        // Consume Tab at a list boundary without inserting a literal tab
        // or turning a parentless item into an indented code block.
        if line_start == begin
            && (if outdent {
                prefix == outer
            } else {
                previous.is_none() && prefix > outer
            })
        {
            return Some(Change {
                edits: Vec::new(),
                selection,
            });
        }
        if outdent {
            let n = if line[outer..].starts_with('\t') {
                1
            } else {
                (prefix - outer).min(width)
            };
            if n > 0 {
                edits.push(remove(at..at + n));
            }
        } else {
            edits.push(insert(at, &" ".repeat(width)));
        }
        if siblings.next_if(|b| b.source.start < pos).is_some()
            && let Some(n) = &mut number
            && let Some(original) = ordinal(&line[prefix..])
        {
            let digits = line[prefix..]
                .bytes()
                .take_while(u8::is_ascii_digit)
                .count();
            if original != *n {
                let start = line_start + prefix;
                edits.push(Edit {
                    range: start..start + digits,
                    insert: format!("{n:0digits$}"),
                });
            }
            *n += 1;
        }
    }
    edits.reverse();
    Some(Change::rebase(edits, selection))
}
