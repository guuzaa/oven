//! The session owner and all other clients keep the full conversation.
//! Only this connection replaces old text with turn-outline excerpts.
use super::HistorySync;
use oven_llm::{ContentBlock, Message, Role};
use oven_proto::{HistoryEntry, local::Update};
use std::{ops::Range, sync::Arc};

const PAGE: usize = 128;
const PAGE_BYTES: usize = 2 * 1024 * 1024;
const PREVIEW: usize = 220;

#[derive(Default)]
pub struct HistoryWindow {
    full: HistorySync,
    visible: Arc<[HistoryEntry]>,
    deferred: Arc<[usize]>,
    tail: usize,
    summary: bool,
    reading: Range<usize>,
}

impl HistoryWindow {
    pub fn project(&mut self, update: &mut Update) {
        let (Update::Ready { state, .. }
        | Update::State {
            state,
            same_history: false,
        }) = update
        else {
            return;
        };
        let len = state.history.len();
        let append = !self.full.rows.is_empty() && self.full.is_prefix(state);
        self.full = HistorySync::from_state(state);
        // Advance in batches so ordinary turns still use the append codec.
        if !append
            || len - self.tail >= 2 * PAGE
            || weight(&state.history[self.tail..]) >= 2 * PAGE_BYTES
        {
            if !append {
                self.reading = 0..0;
            }
            self.tail = window(&state.history, len.saturating_sub(1)).start;
            self.visible = state.history.clone();
            // A folded summary has no editable message index or reveal action.
            self.summary = state.levels.session.archive.is_some();
            self.refresh(usize::from(self.summary)..self.tail);
        } else if self.deferred.is_empty() {
            self.visible = state.history.clone();
        } else {
            self.visible = self
                .visible
                .iter()
                .chain(&state.history[self.visible.len()..])
                .cloned()
                .collect();
        }
        state.history = self.visible.clone();
        state.deferred_history = self.deferred.clone();
    }

    pub fn reveal(&mut self, index: usize) -> Option<Update> {
        if self.deferred.binary_search(&index).is_err() {
            return None;
        }
        let mut next = window(&self.full.rows[..self.tail], index);
        // A large message can fill a page on its own. Keep adjacent pages
        // already requested by the same viewport from evicting each other.
        let adjacent = self.reading.start <= next.end && next.start <= self.reading.end;
        let combined = self.reading.start.min(next.start)..self.reading.end.max(next.end);
        if adjacent && combined.len() <= 8 {
            next = combined;
        }
        let old = std::mem::replace(&mut self.reading, next.clone());
        let before = self.visible.clone();
        let rows = Arc::make_mut(&mut self.visible);
        for i in old {
            if !(self.summary && i == 0)
                && !next.contains(&i)
                && let Some(message) = preview(&self.full.rows[i].message)
            {
                rows[i].message = Arc::new(message);
            }
        }
        rows[next.clone()].clone_from_slice(&self.full.rows[next]);
        let indices: Vec<_> = rows
            .iter()
            .zip(before.iter())
            .enumerate()
            .filter_map(|(i, (a, b))| (!Arc::ptr_eq(&a.message, &b.message)).then_some(i))
            .collect();
        self.update_deferred();
        Some(Update::HistoryPage {
            history: indices.iter().map(|&i| self.visible[i].clone()).collect(),
            indices,
            deferred: self.deferred.clone(),
        })
    }

    fn refresh(&mut self, range: Range<usize>) {
        for i in range {
            if !self.reading.contains(&i)
                && let Some(message) = preview(&self.full.rows[i].message)
            {
                Arc::make_mut(&mut self.visible)[i].message = Arc::new(message);
            }
        }
        self.update_deferred();
    }

    fn update_deferred(&mut self) {
        self.deferred = self
            .full
            .rows
            .iter()
            .zip(self.visible.iter())
            .enumerate()
            .filter_map(|(i, (a, b))| (!Arc::ptr_eq(&a.message, &b.message)).then_some(i))
            .collect();
    }
}

fn weight(rows: &[HistoryEntry]) -> usize {
    rows.iter()
        .flat_map(|r| &r.message.content)
        .map(|block| match block {
            ContentBlock::Text { text } => text.len(),
            ContentBlock::Thinking { thinking } => thinking.len(),
            _ => 0,
        })
        .sum()
}

// Prefer a centered window for random jumps. A single oversized message
// remains readable in full. Never split UTF-8 or Markdown for transport.
fn window(rows: &[HistoryEntry], index: usize) -> Range<usize> {
    if rows.is_empty() {
        return 0..0;
    }
    let mut range = index..index + 1;
    let mut bytes = weight(&rows[range.clone()]);
    while range.len() < PAGE && range.len() < rows.len() {
        let left =
            range.end == rows.len() || (range.start > 0 && index - range.start < range.end - index);
        let i = if left { range.start - 1 } else { range.end };
        bytes += weight(&rows[i..=i]);
        if bytes > PAGE_BYTES {
            break;
        }
        if left {
            range.start -= 1
        } else {
            range.end += 1
        }
    }
    range
}

// Keep tool calls, results and images intact for file diffs and question pairing.
// Only replace text when doing so preserves the exact projected row structure.
fn preview(message: &Message) -> Option<Message> {
    if !matches!(message.role, Role::User | Role::Assistant)
        || !message
            .content
            .iter()
            .all(|b| matches!(b, ContentBlock::Text { .. } | ContentBlock::Thinking { .. }))
    {
        return None;
    }
    fn excerpt(text: &str) -> Option<&str> {
        if text.len() <= PREVIEW {
            return None;
        }
        let trimmed = text.trim();
        trimmed
            .char_indices()
            .nth(PREVIEW)
            .map(|(end, _)| &trimmed[..end])
    }
    let mut content = None;
    for (i, block) in message.content.iter().enumerate() {
        let short = match block {
            ContentBlock::Text { text } => {
                excerpt(text).map(|s| ContentBlock::Text { text: s.to_owned() })
            }
            ContentBlock::Thinking { thinking } => {
                excerpt(thinking).map(|s| ContentBlock::Thinking {
                    thinking: s.to_owned(),
                })
            }
            _ => unreachable!(),
        };
        if let Some(short) = short {
            content
                .get_or_insert_with(|| message.content[..i].to_vec())
                .push(short);
        } else if let Some(content) = &mut content {
            content.push(block.clone());
        }
    }
    Some(Message {
        role: message.role,
        content: content?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combined_reasoning_and_answer_preserve_block_order_and_utf8() {
        let message = Message::assistant(vec![
            ContentBlock::Thinking {
                thinking: "推理".repeat(300),
            },
            ContentBlock::Text { text: "  ".into() },
            ContentBlock::Text {
                text: "答🦀".repeat(300),
            },
        ]);
        let excerpt = preview(&message).unwrap();
        let [
            ContentBlock::Thinking { thinking },
            ContentBlock::Text { text: separator },
            ContentBlock::Text { text },
        ] = excerpt.content.as_slice()
        else {
            panic!()
        };
        assert_eq!(thinking, &"推理".repeat(110));
        assert_eq!(separator, "  ");
        assert_eq!(text, &"答🦀".repeat(110));
        assert!(preview(&excerpt).is_none());
    }
}
