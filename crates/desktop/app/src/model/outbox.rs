use super::{Block, BlockKind, Frame};
use oven_app::{Delivery, Input, InputId, QueuedInputView};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{Arc, Mutex, PoisonError},
};

#[derive(Clone)]
pub(crate) struct WaitingMessage {
    pub id: Option<InputId>,
    pub delivery: Option<Delivery>,
    pub block: Arc<Block>,
}

impl PartialEq for WaitingMessage {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.delivery == other.delivery
            && Arc::ptr_eq(&self.block, &other.block)
    }
}

impl WaitingMessage {
    fn confirmed(id: InputId, block: Arc<Block>) -> Self {
        Self {
            id: Some(id),
            block,
            delivery: None,
        }
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum ReturnedDraft {
    Local(u64),
    Inherited(Input),
}

type Returns = Arc<Mutex<VecDeque<(u64, ReturnedDraft)>>>;

#[derive(Clone, Default)]
pub(crate) struct Outbox {
    pub scheduled: Arc<BTreeMap<InputId, u64>>,
    pub echo: Option<InputId>,
    // Only the desktop window adds optimistic rows. They never enter saved pages.
    pub waiting: Arc<Vec<WaitingMessage>>,
    // Watch snapshots can coalesce, but each confirmed withdrawal must reach
    // the composer once. Don't retain image data after the window takes it.
    returns: Option<Returns>,
}

impl Outbox {
    pub fn withdrawable(&self, queue: &[QueuedInputView]) -> BTreeSet<InputId> {
        // The command receipt can precede the state update on a shared session.
        queue
            .iter()
            .filter(|q| q.deferred)
            .map(|q| q.id)
            .chain(self.scheduled.keys().copied())
            .collect()
    }

    pub fn started(&mut self, id: InputId) -> Option<u64> {
        self.scheduled.get(&id)?;
        Arc::make_mut(&mut self.scheduled).remove(&id)
    }

    pub fn return_draft(&mut self, after: u64, draft: ReturnedDraft) {
        self.returns
            .get_or_insert_default()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back((after, draft));
    }

    pub fn take_returns(&self, processed: u64) -> Vec<ReturnedDraft> {
        let Some(queue) = &self.returns else {
            return Vec::new();
        };
        let mut queue = queue.lock().unwrap_or_else(PoisonError::into_inner);
        let n = queue.partition_point(|(after, _)| *after <= processed);
        queue.drain(..n).map(|(_, draft)| draft).collect()
    }
}

impl Frame {
    pub fn waiting_at(&self, raw: usize) -> Option<&WaitingMessage> {
        let index = raw.checked_sub(self.history.blocks.len() + self.live.len())?;
        self.outbox.waiting.get(index)
    }

    pub fn moved_waiting_message(&self, raw: usize, next: &Self) -> Option<usize> {
        let before = self.waiting_at(raw)?;
        let index = next
            .outbox
            .waiting
            .iter()
            .position(|m| Arc::ptr_eq(&before.block, &m.block))?;
        Some(next.history.blocks.len() + next.live.len() + index)
    }

    pub fn prepare_waiting(&mut self, previous: Option<&Frame>, show_all: bool) {
        // A controller handoff can turn an already echoed submission into
        // a withdrawable row. Show the original bubble in exactly one place.
        let echo = self
            .outbox
            .echo
            .filter(|id| {
                self.queued_inputs
                    .iter()
                    .any(|q| q.id == *id && (q.deferred || show_all))
            })
            .and_then(|id| {
                self.outbox.echo = None;
                Arc::make_mut(&mut self.history)
                    .blocks
                    .pop()
                    .map(|block| (id, block))
            });
        if let Some(old) = previous
            && !show_all
            && self.commands_processed == old.commands_processed
            && Arc::ptr_eq(&self.outbox.scheduled, &old.outbox.scheduled)
            && (Arc::ptr_eq(&self.queued_inputs, &old.queued_inputs)
                || self.queued_inputs == old.queued_inputs)
        {
            self.outbox.waiting = old.outbox.waiting.clone();
            return;
        }
        let old = previous.map_or(&[][..], |f| f.outbox.waiting.as_slice());
        if old.is_empty() && self.queued_inputs.is_empty() {
            return;
        }
        // Input IDs are assigned in order. A local receipt may arrive one
        // snapshot ahead of its queue label, or directly with InputStarted.
        let local: BTreeMap<_, _> = old
            .iter()
            .filter_map(|m| Some((m.block.local_command?.get(), &m.block)))
            .collect();
        let mut rows: BTreeMap<_, _> = self
            .outbox
            .scheduled
            .iter()
            .filter_map(|(&id, n)| Some((id, Arc::clone(local.get(n)?))))
            .chain(echo)
            .map(|(id, block)| (id, WaitingMessage::confirmed(id, block)))
            .collect();
        for input in self.queued_inputs.iter().filter(|q| q.deferred || show_all) {
            let message = rows.entry(input.id).or_insert_with(|| {
                let index = old.partition_point(|m| m.id.is_some_and(|id| id < input.id));
                let block = old
                    .get(index)
                    .filter(|m| m.id == Some(input.id))
                    .map(|m| m.block.clone())
                    .unwrap_or_else(|| Arc::new(Block::new(BlockKind::User, &input.label)));
                WaitingMessage::confirmed(input.id, block)
            });
            message.delivery = input.delivery;
        }
        let sending = old.iter().filter(|m| {
            m.id.is_none()
                && m.block
                    .local_command
                    .is_some_and(|n| n.get() > self.commands_processed)
        });
        self.outbox.waiting = Arc::new(rows.into_values().chain(sending.cloned()).collect());
    }
}
