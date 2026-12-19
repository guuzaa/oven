//! Local text history. Never serialize drafts or intermediate IME candidates.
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

    pub fn begin_composition(&mut self, text: &str, anchor: usize, cursor: usize) {
        self.boundary();
        if self.composition.is_none() {
            self.composition = Some(Snapshot {
                text: text.to_owned(),
                anchor,
                cursor,
            });
        }
    }

    pub fn finish_composition(&mut self, text: &str) {
        if let Some(before) = self.composition.take()
            && before.text != text
        {
            self.push(before);
        }
    }

    pub fn record(&mut self, text: &str, anchor: usize, cursor: usize, typing: bool) {
        let now = Instant::now();
        let previous = self.typing.take();
        if typing {
            self.typing = Some(now);
            if previous.is_some_and(|t| now.duration_since(t) < Duration::from_secs(1)) {
                return;
            }
        }
        self.push(Snapshot {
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
        std::mem::swap(&mut state.anchor, anchor);
        std::mem::swap(&mut state.cursor, cursor);
        to.push_back(state);
        trim(to);
        true
    }
}

fn trim(stack: &mut VecDeque<Snapshot>) {
    let mut bytes: usize = stack.iter().map(|s| s.text.capacity()).sum();
    while stack.len() > MAX_STEPS || bytes > MAX_BYTES {
        bytes -= stack.pop_front().unwrap().text.capacity();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_group_and_selection_survive_undo_and_redo() {
        let mut h = History::default();
        h.record("", 0, 0, true);
        h.record("a", 1, 1, true);
        h.boundary();
        h.record("ab", 2, 0, false);
        let (mut text, mut a, mut c) = ("中文".to_owned(), 6, 6);
        assert!(h.restore(false, &mut text, &mut a, &mut c));
        assert_eq!((text.as_str(), a, c), ("ab", 2, 0));
        assert!(h.restore(false, &mut text, &mut a, &mut c));
        assert_eq!(text, "");
        assert!(h.restore(true, &mut text, &mut a, &mut c));
        assert_eq!((text.as_str(), a, c), ("ab", 2, 0));
        h.record(&text, a, c, false);
        assert!(!h.restore(true, &mut text, &mut a, &mut c));
    }

    #[test]
    fn cancelled_composition_preserves_redo() {
        let mut h = History::default();
        let (mut text, mut a, mut c) = ("文".to_owned(), 3, 3);
        h.record("", 0, 0, false);
        assert!(h.restore(false, &mut text, &mut a, &mut c));
        h.begin_composition("", 0, 0);
        h.begin_composition("zh", 2, 2);
        h.finish_composition("");
        assert!(h.restore(true, &mut text, &mut a, &mut c));
        assert_eq!(text, "文");
    }

    #[test]
    fn history_has_size_and_count_limits() {
        let mut h = History::default();
        for _ in 0..=MAX_STEPS {
            h.record("a", 1, 1, false);
        }
        assert_eq!(h.undo.len(), MAX_STEPS);
        h.record(&"x".repeat(MAX_BYTES + 1), 0, 0, false);
        assert!(h.undo.is_empty());
    }
}
