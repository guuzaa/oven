use crate::domain::{ContentBlock, StreamEvent};
use std::collections::BTreeSet;

#[derive(Debug, Default)]
pub(super) struct OpenBlocks {
    next: usize,
    open: BTreeSet<usize>,
}

impl OpenBlocks {
    pub(super) fn start(&mut self, block: ContentBlock, events: &mut Vec<StreamEvent>) -> usize {
        let index = self.next;
        self.next += 1;
        self.open.insert(index);
        events.push(StreamEvent::ContentBlockStart { index, block });
        index
    }

    pub(super) fn close(&mut self, index: usize, events: &mut Vec<StreamEvent>) {
        self.open.remove(&index);
        events.push(StreamEvent::ContentBlockStop { index });
    }

    pub(super) fn close_all(&mut self, events: &mut Vec<StreamEvent>) {
        events.extend(
            self.open
                .iter()
                .map(|&index| StreamEvent::ContentBlockStop { index }),
        );
        self.open.clear();
    }
}
