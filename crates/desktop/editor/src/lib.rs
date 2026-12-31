//! The host owns text, inline objects, IME and undo. All offsets are UTF-8 bytes.
//! Formatting only inserts or removes Markdown punctuation, never the payload.
mod block;
mod emphasis;
mod index;
mod presentation;
pub use block::typing::{backspace, fence_enter, indent_list, space_shortcut};
pub use block::{heading_at, newline};
pub use index::{BlockKind, MarkdownIndex, SourceBlock};
pub use presentation::{Mapping, Presentation, Style, formula};
pub use pulldown_cmark::HeadingLevel;

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Bold,
    Italic,
    Strike,
    Code,
    Heading(HeadingLevel),
    Paragraph,
    Bullet,
    Ordered,
    Task,
    Quote,
    CodeBlock,
}

#[derive(Debug)]
pub struct Edit {
    pub range: Range<usize>,
    pub insert: String,
}

#[derive(Debug)]
pub struct Change {
    /// Replacements in descending source order, for one undo transaction.
    pub edits: Vec<Edit>,
    pub selection: Range<usize>,
}

fn insert(at: usize, value: impl Into<String>) -> Edit {
    Edit {
        range: at..at,
        insert: value.into(),
    }
}

fn remove(range: Range<usize>) -> Edit {
    Edit {
        range,
        insert: String::new(),
    }
}

fn lines(text: &str, selection: Range<usize>) -> Range<usize> {
    let start = text[..selection.start].rfind('\n').map_or(0, |p| p + 1);
    let end = if text[selection.clone()].ends_with('\n') {
        selection.end - 1
    } else {
        text[selection.end..]
            .find('\n')
            .map_or(text.len(), |i| selection.end + i)
    };
    start..end
}

impl Format {
    pub fn toggle(self, text: &str, selection: Range<usize>) -> Change {
        match self {
            Self::Bold | Self::Italic => {
                let mark = emphasis_marker(self, text, selection.clone());
                inline(text, selection, mark)
            }
            Self::Strike => inline(text, selection, "~~"),
            Self::Code => inline_code(text, selection),
            Self::CodeBlock => fence(text, lines(text, selection)),
            Self::Heading(_)
            | Self::Paragraph
            | Self::Bullet
            | Self::Ordered
            | Self::Task
            | Self::Quote => block::toggle(self, text, selection),
        }
    }
}

// Underscores cannot open or close emphasis inside a word (including
// adjacent CJK characters). Keep accepting either spelling when unwrapping.
fn emphasis_marker(format: Format, text: &str, r: Range<usize>) -> &'static str {
    let before = &text[..r.start];
    let after = &text[r.end..];
    let value = &text[r];
    let paired = |mark: &str| {
        (before.ends_with(mark) && after.starts_with(mark))
            || (value.len() >= 2 * mark.len() && value.starts_with(mark) && value.ends_with(mark))
    };
    if format == Format::Bold {
        if paired("__") { "__" } else { "**" }
    } else if (paired("_") && !paired("__")) || (paired("**") && !paired("***")) {
        "_"
    } else {
        "*"
    }
}

fn backticks(value: &str, minimum: usize) -> String {
    let longest = value.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    "`".repeat(minimum.max(longest + 1))
}

fn inline_code(text: &str, selection: Range<usize>) -> Change {
    let value = &text[selection.clone()];
    // Select a delimiter longer than any literal backticks inside a snippet.
    let before = &text[..selection.start];
    let after = &text[selection.end..];
    let outside = before.len() - before.trim_end_matches('`').len();
    let leading = value.len() - value.trim_start_matches('`').len();
    let mark = if outside > 0 && after.starts_with(&before[before.len() - outside..]) {
        &after[..outside]
    } else if leading > 0 && value.len() > 2 * leading && value.ends_with(&value[..leading]) {
        &value[..leading]
    } else {
        &backticks(value, 1)
    };
    inline(text, selection, mark)
}

// Keep a selected word selected after formatting, including when the user
// toggles the format off again. An empty selection leaves a typing position.
fn inline(text: &str, mut r: Range<usize>, mark: &str) -> Change {
    let raw = &text[r.clone()];
    if !raw.trim().is_empty() {
        r.start += raw.len() - raw.trim_start().len();
        r.end -= raw.len() - raw.trim_end().len();
    }
    // Include delimiters just outside the selection. For a multiline
    // toggle the inner lines already contain both of their delimiters.
    let n = mark.len();
    let wrapped = text[..r.start].ends_with(mark) && text[r.end..].starts_with(mark);
    if !wrapped && let Some(change) = emphasis::adjust(text, &r, mark) {
        return change;
    }
    let all = if wrapped {
        r.start - n..r.end + n
    } else {
        r.clone()
    };
    let mut ranges = Vec::new();
    let mut start = all.start;
    let mut line_start = text[..start]
        .rsplit('\n')
        .next()
        .is_none_or(|head| head.trim().is_empty());
    for line in text[all].split('\n') {
        let body = if line_start {
            block::inline_body(line)
        } else {
            line.trim_start()
        };
        line_start = true;
        let trimmed = body.trim_end();
        if !trimmed.is_empty() || r.is_empty() {
            let left = start + line.len() - body.len();
            ranges.push(left..left + trimmed.len());
        }
        start += line.len() + 1;
    }
    if ranges.is_empty() {
        return Change {
            edits: vec![],
            selection: r,
        };
    }
    let marked = |line: &Range<usize>| {
        let raw = &text[line.clone()];
        raw.len() >= 2 * n && raw.starts_with(mark) && raw.ends_with(mark)
    };
    let unmark = ranges.iter().all(marked);
    let mut edits = Vec::new();
    let first = ranges[0].start;
    let last = ranges.last().unwrap().end;
    for line in ranges.into_iter().rev() {
        if unmark {
            edits.push(remove(line.end - n..line.end));
            edits.push(remove(line.start..line.start + n));
        } else if !marked(&line) {
            edits.push(insert(line.end, mark));
            edits.push(insert(line.start, mark));
        }
    }
    let added = edits.len() * n;
    let selection = if unmark {
        first..last - added
    } else {
        first + n..last + added - n
    };
    Change { edits, selection }
}

fn fence(text: &str, r: Range<usize>) -> Change {
    let value = &text[r.clone()];
    let before = &text[..r.start];
    let after = &text[r.end..];
    if let Some(prev) = before.strip_suffix('\n') {
        let open = prev.rsplit('\n').next().unwrap_or_default();
        if open.len() >= 3
            && open.bytes().all(|b| b == b'`')
            && after.strip_prefix('\n').and_then(|s| s.split('\n').next()) == Some(open)
        {
            let n = open.len() + 1;
            return Change {
                edits: vec![remove(r.end..r.end + n), remove(r.start - n..r.start)],
                selection: r.start - n..r.end - n,
            };
        }
    }
    let marker = backticks(value, 3);
    let n = marker.len();
    Change {
        edits: vec![
            insert(r.end, format!("\n{marker}")),
            insert(r.start, format!("{marker}\n")),
        ],
        selection: r.start + n + 1..r.end + n + 1,
    }
}

#[cfg(test)]
mod tests;
