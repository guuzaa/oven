//! Local text history. Never serialize drafts or intermediate IME candidates.
use super::inline::{Inline, Item, Quote};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const MAX_STEPS: usize = 100;
const MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Default)]
pub(super) struct History {
    undo: VecDeque<Snapshot>,
    redo: VecDeque<Snapshot>,
    composition: Option<Snapshot>,
    typing: Option<Instant>,
}

struct Snapshot {
    items: Vec<Inline>,
    text: String,
    anchor: usize,
    cursor: usize,
}

impl History {
    pub fn can_restore(&self, redo: bool) -> bool {
        !(if redo { &self.redo } else { &self.undo }).is_empty()
    }
    pub fn boundary(&mut self) {
        self.typing = None;
    }

    pub fn begin_composition(
        &mut self,
        text: &str,
        anchor: usize,
        cursor: usize,
        items: &[Inline],
    ) {
        self.boundary();
        if self.composition.is_none() {
            self.composition = Some(Snapshot {
                items: items.to_vec(),
                text: text.to_owned(),
                anchor,
                cursor,
            });
        }
    }

    pub fn finish_composition(&mut self, text: &str, items: &[Inline]) {
        if let Some(before) = self.composition.take()
            && (before.text != text || before.items != items)
        {
            self.push(before);
        }
    }

    pub fn cancel_composition(&mut self) -> Option<(String, usize, usize, Vec<Inline>)> {
        let before = self.composition.take()?;
        Some((before.text, before.anchor, before.cursor, before.items))
    }

    pub fn record(
        &mut self,
        text: &str,
        anchor: usize,
        cursor: usize,
        typing: bool,
        items: &[Inline],
    ) {
        let now = Instant::now();
        let previous = self.typing.take();
        if typing {
            self.typing = Some(now);
            if previous.is_some_and(|t| now.duration_since(t) < Duration::from_secs(1)) {
                return;
            }
        }
        self.push(Snapshot {
            items: items.to_vec(),
            text: text.to_owned(),
            anchor,
            cursor,
        });
    }

    fn push(&mut self, before: Snapshot) {
        self.redo.clear();
        self.undo.push_back(before);
        trim(&mut self.undo);
    }

    pub fn restore(
        &mut self,
        redo: bool,
        text: &mut String,
        anchor: &mut usize,
        cursor: &mut usize,
        items: &mut Vec<Inline>,
    ) -> bool {
        self.boundary();
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Some(mut state) = from.pop_back() else {
            return false;
        };
        std::mem::swap(&mut state.text, text);
        std::mem::swap(&mut state.items, items);
        std::mem::swap(&mut state.anchor, anchor);
        std::mem::swap(&mut state.cursor, cursor);
        to.push_back(state);
        trim(to);
        true
    }
}

fn trim(stack: &mut VecDeque<Snapshot>) {
    let mut bytes = 0;
    let mut media = 0;
    let mut text_items = std::collections::HashSet::new();
    let mut seen = std::collections::HashSet::new();
    let keep = stack
        .iter()
        .rev()
        .take(MAX_STEPS)
        .take_while(|s| {
            bytes += s.text.capacity() + std::mem::size_of_val(&s.items[..]);
            for entry in &s.items {
                match &entry.item {
                    Item::Image(image) if seen.insert(&image.id) => media += image.bytes,
                    Item::Quote(Quote { text: q, .. }) | Item::Paste { text: q, .. }
                        if text_items.insert(q.as_ptr()) =>
                    {
                        media += q.len()
                    }
                    Item::File { path, .. } => bytes += path.as_os_str().len(),
                    _ => {}
                }
            }
            bytes <= MAX_BYTES && media <= 64 * 1024 * 1024
        })
        .count();
    stack.drain(..stack.len() - keep);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_group_and_selection_survive_undo_and_redo() {
        let mut h = History::default();
        h.record("", 0, 0, true, &[]);
        h.record("a", 1, 1, true, &[]);
        h.boundary();
        h.record("ab", 2, 0, false, &[]);
        let (mut text, mut a, mut c) = ("中文".to_owned(), 6, 6);
        assert!(h.restore(false, &mut text, &mut a, &mut c, &mut vec![]));
        assert_eq!((text.as_str(), a, c), ("ab", 2, 0));
        assert!(h.restore(false, &mut text, &mut a, &mut c, &mut vec![]));
        assert_eq!(text, "");
        assert!(h.restore(true, &mut text, &mut a, &mut c, &mut vec![]));
        assert_eq!((text.as_str(), a, c), ("ab", 2, 0));
        h.record(&text, a, c, false, &[]);
        assert!(!h.restore(true, &mut text, &mut a, &mut c, &mut vec![]));
    }

    #[test]
    fn cancelled_composition_preserves_redo() {
        let mut h = History::default();
        let (mut text, mut a, mut c) = ("文".to_owned(), 3, 3);
        h.record("", 0, 0, false, &[]);
        assert!(h.restore(false, &mut text, &mut a, &mut c, &mut vec![]));
        h.begin_composition("", 0, 0, &[]);
        h.begin_composition("zh", 2, 2, &[]);
        h.finish_composition("", &[]);
        assert!(h.restore(true, &mut text, &mut a, &mut c, &mut vec![]));
        assert_eq!(text, "文");
    }

    #[test]
    fn history_has_size_and_count_limits() {
        let mut h = History::default();
        for _ in 0..=MAX_STEPS {
            h.record("a", 1, 1, false, &[]);
        }
        assert_eq!(h.undo.len(), MAX_STEPS);
        h.record(&"x".repeat(MAX_BYTES + 1), 0, 0, false, &[]);
        assert!(h.undo.is_empty());
    }
}
