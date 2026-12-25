//! Split and rejoin simple inline runs without replacing their contents.
use crate::{Change, index::draft_parser, insert, remove};
use pulldown_cmark::{Event, Tag};
use std::ops::Range;

pub(super) fn adjust(text: &str, r: &Range<usize>, mark: &str) -> Option<Change> {
    if r.is_empty()
        || !matches!(mark, "**" | "*" | "~~")
        || text[r.clone()].contains('\n')
        || !text.contains(mark)
    {
        return None;
    }
    let n = mark.len();
    let mut events = draft_parser(text).into_offset_iter().peekable();
    while let Some((event, span)) = events.next() {
        if span.start > r.end {
            break;
        }
        if !matches!(
            (event, mark),
            (Event::Start(Tag::Strong), "**")
                | (Event::Start(Tag::Emphasis), "*")
                | (Event::Start(Tag::Strikethrough), "~~")
        ) || !text[span.clone()].starts_with(mark)
            || !text[span.clone()].ends_with(mark)
        {
            continue;
        }
        // Splitting across a nested style could strand its delimiters.
        let Some((Event::Text(_), body)) = events.peek() else {
            continue;
        };
        if body.start != span.start + n || body.end + n != span.end {
            continue;
        }
        // Home and End can include an entire invisible delimiter.
        if (r.start == span.start || r.start >= body.start)
            && (r.end == span.end || r.end <= body.end)
            && r.start < body.end
            && r.end > body.start
        {
            let r = r.start.max(body.start)..r.end.min(body.end);
            let (left, start) = if r.start == body.start {
                (remove(span.start..body.start), span.start)
            } else {
                (insert(text[..r.start].trim_end().len(), mark), r.start + n)
            };
            let right = if r.end == body.end {
                remove(body.end..span.end)
            } else {
                insert(text.len() - text[r.end..].trim_start().len(), mark)
            };
            return Some(Change {
                edits: vec![right, left],
                selection: start..start + r.len(),
            });
        }
        // Applying the style again next to a formatted run extends that run.
        if span.end == r.start {
            return Some(Change {
                edits: vec![insert(r.end, mark), remove(body.end..span.end)],
                selection: r.start - n..r.end - n,
            });
        }
        if span.start == r.end {
            return Some(Change {
                edits: vec![remove(span.start..body.start), insert(r.start, mark)],
                selection: r.start + n..r.end + n,
            });
        }
    }
    None
}
