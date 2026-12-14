use crate::domain::StreamEvent;
use std::collections::BTreeSet;

#[derive(Debug, Default)]
pub(super) struct OpenBlocks {
    next: usize,
    open: BTreeSet<usize>,
}

impl OpenBlocks {
    pub(super) fn allocate(&mut self) -> usize {
        let index = self.next;
        self.next += 1;
        self.open.insert(index);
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
