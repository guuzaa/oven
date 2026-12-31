//! Desktop transcript layout and status for one published frame.
mod slices;
use crate::{
    i18n::{Key, Locale},
    model::{Block, BlockKind, Frame, Page},
};
use gpui::ListState;
use oven_app::AppPhase;
pub(in crate::desktop) use slices::RenderSlice;
use std::{collections::HashSet, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::desktop) enum Item {
    Block(usize),
    Slice(usize, RenderSlice),
    Decision(usize),
    Compacting,
    Waiting,
    Summary {
        first: usize,
        duration_ms: Option<u64>,
        thoughts: usize,
        tools: usize,
        messages: usize,
        failed: usize,
        open: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum Branch {
    Middle,
    Last,
}

#[derive(Clone, Copy)]
pub(in crate::desktop) struct Turn {
    pub item: usize,
    pub user: usize,
    pub reply: Option<usize>,
    // None when a later reply owns the same execution's file results.
    pub files_from: Option<usize>,
}

#[derive(Default)]
pub(in crate::desktop) struct Activity {
    pub revision: u64,
    items: Vec<Item>,
    live: Vec<Item>,
    waiting: usize,
    // Indexed by source block so all slices of a message share the same parent.
    children: Vec<Option<Branch>>,
    live_children: Vec<Option<Branch>>,
    live_toggled: HashSet<usize>,
    // Retain byte ranges only, never copies of history text.
    slices: std::collections::HashMap<usize, Vec<Item>>,
    pub turns: Vec<Turn>,
    toggled: HashSet<usize>,
    expand_steps: bool,
    all_replies: bool,
}

fn is_step(row: &Block) -> bool {
    matches!(row.kind, BlockKind::Thinking(_) | BlockKind::Tool(_)) && !standalone(row)
}

fn standalone(row: &Block) -> bool {
    row.task().is_some() || (!row.images.is_empty() && matches!(row.kind, BlockKind::Tool(_)))
}

fn task_links_changed(frame: &Frame, previous: &Frame) -> bool {
    let nodes = &frame.levels.subagents;
    let old = &previous.levels.subagents;
    let key =
        |n: &oven_app::NodeInfo| (n.id, n.parent, n.dialog.spawn_call, n.dialog.spawn_position);
    !Arc::ptr_eq(nodes, old) && nodes.iter().map(key).ne(old.iter().map(key))
}

fn summary<'a>(
    first: usize,
    rows: impl Iterator<Item = &'a Arc<Block>>,
    duration_ms: Option<u64>,
    open: bool,
) -> Item {
    let (mut thoughts, mut tools, mut messages, mut failed) = (0, 0, 0, 0);
    for row in rows {
        match row.kind {
            BlockKind::Thinking(_) => thoughts += 1,
            BlockKind::Tool(_) => tools += 1,
            _ => messages += 1,
        }
        failed += usize::from(row.failed && row.tool_status.is_none());
    }
    Item::Summary {
        first,
        duration_ms,
        thoughts,
        tools,
        messages,
        failed,
        open,
    }
}

fn turn_duration_ms(turn: &[Arc<Block>]) -> Option<u64> {
    let begin = turn[0].timestamp_ms?;
    turn[1..]
        .iter()
        .filter_map(|r| r.timestamp_ms)
        .max()?
        .checked_sub(begin)
}

impl Activity {
    pub fn new(frame: &Frame, general: &crate::runtime::preferences::General) -> Self {
        let mut activity = Self {
            expand_steps: general.expand_steps,
            all_replies: general.all_replies,
            waiting: frame.outbox.waiting.len(),
            ..Default::default()
        };
        activity.rebuild(&frame.history.blocks);
        activity.update_live(frame, 0, None);
        activity
    }

    fn rebuild(&mut self, rows: &[Arc<Block>]) {
        self.revision += 1;
        self.items.clear();
        self.children.clear();
        self.children.resize(rows.len(), None);
        self.turns.clear();
        for page in Page::sequence(rows, &[]) {
            let start = page.start;
            if rows[start].summary {
                self.items.push(Item::Block(start));
                continue;
            }
            if page.is_input() {
                self.turns.push(Turn {
                    item: self.items.len(),
                    user: start,
                    reply: None,
                    files_from: Some(start + page.len()),
                });
                self.items
                    .extend((start..start + page.len()).map(Item::Block));
                continue;
            }
            let answer = page.last_reply();
            let end = start + page.len();
            let duration = self.turns.last_mut().and_then(|turn| {
                turn.reply = answer.map(|i| start + i);
                if self.all_replies {
                    None
                } else {
                    turn_duration_ms(&rows[turn.user..end])
                }
            });
            self.push_response(start, &rows[start..end], answer, duration);
        }
        self.group_turn_files(rows);
    }

    // Inputs and subagent notices can split one execution into several pages.
    // Leave navigation and non-file results attached to their original pages.
    fn group_turn_files(&mut self, rows: &[Arc<Block>]) {
        for i in 1..self.turns.len() {
            let (earlier, rest) = self.turns.split_at_mut(i);
            let current = &mut rest[0];
            let Some(reply) = current.reply.map(|r| &rows[r]) else {
                continue;
            };
            let Some(start) = reply
                .workspace
                .as_ref()
                .and_then(|w| w.summary.first_message(reply.message_index?))
            else {
                continue;
            };
            for page in earlier.iter_mut().rev() {
                if rows[page.user]
                    .message_index
                    .is_none_or(|index| index < start)
                    || page.reply.is_some_and(|r| rows[r].workspace.is_some())
                {
                    break;
                }
                current.files_from = page.files_from.take();
            }
        }
    }

    fn push_response(
        &mut self,
        start: usize,
        turn: &[Arc<Block>],
        answer: Option<usize>,
        duration: Option<u64>,
    ) {
        let in_answer =
            |i: usize| answer.is_some_and(|last| turn[i].in_answer(&turn[last], i == last));
        let all_replies = self.all_replies;
        let visible =
            |i: usize| (all_replies && turn[i].kind == BlockKind::Assistant) || in_answer(i);
        // Older completions can store the final thought after the text. Keep it
        // with the preceding steps even when earlier replies are shown inline.
        let trailing_thoughts = answer.is_some_and(|last| {
            last + 1 < turn.len()
                && turn[last + 1..]
                    .iter()
                    .all(|row| matches!(row.kind, BlockKind::Thinking(_)))
        });
        let inline = |i| visible(i) && !(trailing_thoughts && in_answer(i));
        let mut begin = 0;
        while begin < turn.len() {
            if standalone(&turn[begin]) {
                self.push_block(start + begin, &turn[begin]);
                begin += 1;
                continue;
            }
            let shown = inline(begin);
            let end = (begin + 1..turn.len())
                .find(|&i| standalone(&turn[i]) || all_replies && inline(i) != shown)
                .unwrap_or(turn.len());
            self.push_steps(start, turn, (begin..end).filter(|&i| !visible(i)), duration);
            for i in (begin..end).filter(|&i| visible(i)) {
                self.push_block(start + i, &turn[i]);
            }
            begin = end;
        }
    }

    fn push_steps(
        &mut self,
        start: usize,
        turn: &[Arc<Block>],
        steps: impl Iterator<Item = usize> + Clone,
        duration: Option<u64>,
    ) {
        let mut steps = steps.peekable();
        let Some(&index) = steps.peek() else {
            return;
        };
        let first = start + index;
        let open = self.expand_steps ^ self.toggled.contains(&first);
        self.items.push(summary(
            first,
            steps.clone().map(|i| &turn[i]),
            duration,
            open,
        ));
        if !open {
            // Decisions stay visible even when the surrounding steps are folded.
            self.items.extend(steps.filter_map(|i| {
                matches!(turn[i].kind, BlockKind::Reply | BlockKind::Skipped)
                    .then_some(Item::Decision(start + i))
            }));
            return;
        }
        // Branches follow display order, even if the source blocks
        // are separated by one or more parts of the final answer.
        while let Some(i) = steps.next() {
            self.children[start + i] = Some(if steps.peek().is_some() {
                Branch::Middle
            } else {
                Branch::Last
            });
            self.push_block(start + i, &turn[i]);
        }
    }

    fn push_block(&mut self, index: usize, row: &Block) {
        if slices::candidate(row) {
            let parts = self
                .slices
                .entry(index)
                .or_insert_with(|| slices::split(index, &row.body));
            self.items.extend_from_slice(parts);
        } else {
            self.items.push(Item::Block(index));
        }
    }

    pub fn toggle(&mut self, first: usize, rows: &[Arc<Block>], list: &ListState) {
        if !self.toggled.remove(&first) {
            self.toggled.insert(first);
        }
        self.refresh(rows, list);
    }

    pub fn display(
        &mut self,
        general: &crate::runtime::preferences::General,
        rows: &[Arc<Block>],
        list: &ListState,
    ) {
        if self.expand_steps == general.expand_steps && self.all_replies == general.all_replies {
            return;
        }
        self.expand_steps = general.expand_steps;
        self.all_replies = general.all_replies;
        self.toggled.clear();
        self.refresh(rows, list);
    }

    fn refresh(&mut self, rows: &[Arc<Block>], list: &ListState) {
        let old = std::mem::take(&mut self.items);
        self.rebuild(rows);
        Self::splice_changed(list, 0, &old, &self.items);
    }

    fn splice_changed<T: PartialEq>(list: &ListState, base: usize, old: &[T], new: &[T]) {
        let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        let suffix = old[prefix..]
            .iter()
            .rev()
            .zip(new[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        list.splice(
            base + prefix..base + old.len() - suffix,
            new.len() - prefix - suffix,
        );
    }

    pub fn len(&self) -> usize {
        self.response_len() + self.waiting
    }

    pub fn response_len(&self) -> usize {
        self.items.len() + self.live.len()
    }

    pub(super) fn items_before(&self, raw: usize) -> usize {
        // Expanded history is ordered by group, not by source index.
        self.items.iter().filter(|item| item.raw() < raw).count()
    }

    pub fn item(&self, position: usize) -> Item {
        if position < self.items.len() {
            self.items[position]
        } else if position < self.response_len() {
            self.live[position - self.items.len()]
        } else {
            let raw = self.children.len() + self.live_children.len();
            Item::Block(raw + (position - self.response_len()))
        }
    }

    pub fn reveal_slice(
        &mut self,
        raw: usize,
        offset: usize,
        rows: &[Arc<Block>],
        list: &ListState,
    ) -> Option<usize> {
        let find = |s: &Self| {
            (0..s.len()).find(|&i| match s.item(i) {
                Item::Block(r) => r == raw && offset == 0,
                Item::Slice(r, p) => r == raw && p.start == offset,
                _ => false,
            })
        };
        if let Some(i) = find(self) {
            return Some(i);
        }
        if raw < rows.len() {
            let first = self.items.iter().rev().find_map(|item| match *item {
                Item::Summary {
                    first, open: false, ..
                } if first <= raw => Some(first),
                _ => None,
            })?;
            self.toggle(first, rows, list);
        }
        find(self)
    }

    /// Only rows actually revealed by an open summary get a branch.
    pub fn branch(&self, raw: usize) -> Option<Branch> {
        self.children
            .get(raw)
            .or_else(|| self.live_children.get(raw - self.children.len()))
            .copied()
            .flatten()
    }

    pub fn is_final_reply(&self, index: usize) -> bool {
        self.reply_turn(index).is_some()
    }

    pub fn reply_turn(&self, index: usize) -> Option<&Turn> {
        let end = self.turns.partition_point(|turn| turn.user < index);
        self.turns[..end]
            .last()
            .filter(|turn| turn.reply == Some(index))
    }

    pub fn saved_slices(index: usize, row: &Block) -> impl Iterator<Item = RenderSlice> {
        let items = if slices::candidate(row) {
            slices::split(index, &row.body)
        } else {
            Vec::new()
        };
        let whole = RenderSlice::whole(row);
        items
            .is_empty()
            .then_some(whole)
            .into_iter()
            .chain(items.into_iter().map(move |item| match item {
                Item::Slice(_, slice) => slice,
                _ => whole,
            }))
    }

    pub fn render_slices(&self, index: usize, row: &Block) -> impl Iterator<Item = RenderSlice> {
        let slices = self.slices.get(&index).map_or_else(
            || {
                let start = self.live.partition_point(|item| item.raw() < index);
                let end = self.live.partition_point(|item| item.raw() <= index);
                &self.live[start..end]
            },
            Vec::as_slice,
        );
        let whole = RenderSlice::whole(row);
        slices
            .is_empty()
            .then_some(whole)
            .into_iter()
            .chain(slices.iter().filter_map(move |item| match item {
                Item::Slice(_, slice) => Some(*slice),
                Item::Block(_) => Some(whole),
                Item::Summary { .. } | Item::Decision(_) | Item::Compacting | Item::Waiting => None,
            }))
    }

    pub fn refresh_live(&mut self, f: &Frame, list: &ListState, toggle: Option<usize>) {
        if let Some(first) = toggle {
            if !self.live_toggled.remove(&first) {
                self.live_toggled.insert(first);
            }
        } else {
            self.live_toggled.clear();
        }
        let old = std::mem::take(&mut self.live);
        self.update_live(f, 0, None);
        Self::splice_changed(list, self.items.len(), &old, &self.live);
        self.revision += 1;
    }

    fn status(f: &Frame) -> Option<Item> {
        if matches!(f.levels.phase, AppPhase::Compacting { .. }) {
            return Some(Item::Compacting);
        }
        let waiting = match f.levels.phase {
            AppPhase::Idle => f.awaiting_turn,
            AppPhase::Preparing | AppPhase::Running { .. } => true,
            _ => false,
        };
        (waiting
            && f.pending.is_none()
            && f.live
                .last()
                .or_else(|| f.history.blocks.last())
                .is_some_and(|row| row.kind == BlockKind::User))
        .then_some(Item::Waiting)
    }

    fn update_live(&mut self, f: &Frame, shared: usize, previous: Option<&Block>) -> usize {
        let base = f.history.blocks.len();
        // Rebuild only the affected run. A text or prompt boundary seals it.
        let mut start = shared;
        if f.live.get(shared).is_some_and(|r| is_step(r)) || previous.is_some_and(is_step) {
            while start > 0 && is_step(&f.live[start - 1]) {
                start -= 1;
            }
        }
        self.live_children.truncate(start);
        self.live_children.resize(f.live.len(), None);
        let prefix = self.live.partition_point(|item| item.raw() < base + start);
        let mut preserved = prefix;
        if let Some(row) = f.live.get(start).filter(|r| slices::candidate(r)) {
            preserved = slices::update(
                &mut self.live,
                prefix,
                base + start,
                &row.body,
                previous
                    .filter(|old| old.kind == row.kind)
                    .map(|old| old.body.as_str()),
            );
            start += 1;
        } else {
            self.live.truncate(prefix);
        }
        for run in f.live[start..].chunk_by(|a, b| is_step(a) && is_step(b)) {
            let first = base + start;
            start += run.len();
            if is_step(&run[0])
                && !(run.len() == 1
                    && run[0].running
                    && matches!(run[0].kind, BlockKind::Thinking(_)))
            {
                let open = self.expand_steps ^ self.live_toggled.contains(&first);
                self.live.push(summary(first, run.iter(), None, open));
                if !open {
                    continue;
                }
                self.live_children[first - base..start].fill(Some(Branch::Middle));
                self.live_children[start - 1] = Some(Branch::Last);
            }
            for (i, row) in run.iter().enumerate() {
                if slices::candidate(row) {
                    self.live.extend(slices::split(first + i, &row.body));
                } else {
                    self.live.push(Item::Block(first + i));
                }
            }
        }
        self.live.extend(Self::status(f));
        preserved
    }

    pub fn block(f: &Frame, index: usize) -> Option<&Block> {
        f.history
            .blocks
            .get(index)
            .or_else(|| f.live.get(index - f.history.blocks.len()))
            .map(Arc::as_ref)
            .or_else(|| f.waiting_at(index).map(|m| m.block.as_ref()))
    }
    // GPUI truncates long lines but preserves explicit line breaks.
    pub fn tool_label(summary: &str, lang: Locale) -> String {
        let summary = summary.trim();
        if summary.is_empty() {
            return lang.get(Key::Tool).to_owned();
        }
        match summary.split_once(['\r', '\n']) {
            Some((first, _)) => format!("{} …", first.trim_end()),
            None => summary.to_owned(),
        }
    }

    pub fn title(duration_ms: Option<u64>, lang: Locale) -> String {
        let Some(ms) = duration_ms else {
            return lang.get(Key::Activity).into();
        };
        let seconds = ms / 1000;
        let time = match seconds {
            0..60 if lang == Locale::Zh && ms / 100 % 10 != 0 => {
                format!("{seconds}.{} 秒", ms / 100 % 10)
            }
            0..60 if lang == Locale::Zh => format!("{seconds} 秒"),
            _ if lang == Locale::Zh => format!("{} 分钟 {} 秒", seconds / 60, seconds % 60),
            0..60 if ms / 100 % 10 != 0 => format!("{seconds}.{}s", ms / 100 % 10),
            0..60 => format!("{seconds}s"),
            _ => format!("{}m {}s", seconds / 60, seconds % 60),
        };
        format!("{} {time}", lang.get(Key::WorkedFor))
    }

    fn anchor_index(&self, old: Item) -> Option<usize> {
        let mut first = None;
        for (index, &item) in self.items.iter().chain(&self.live).enumerate() {
            if item.raw() != old.raw() {
                continue;
            }
            // A streamed slice may grow at the end while its start stays put.
            if item == old
                || matches!((item, old), (Item::Slice(_, a), Item::Slice(_, b)) if a.start == b.start)
            {
                return Some(index);
            }
            first.get_or_insert(index);
        }
        first
    }

    // Return the first changed list item and the start of the changed live suffix.
    pub fn update_list(
        &mut self,
        f: &Frame,
        list: &ListState,
        previous: &Frame,
    ) -> Option<(usize, usize)> {
        let changed = self.update_response(f, list, previous);
        let waiting = &f.outbox.waiting;
        if (self.waiting > 0 || !waiting.is_empty())
            && (!Arc::ptr_eq(waiting, &previous.outbox.waiting)
                || previous.levels.phase != f.levels.phase
                || previous.levels.session.read_only != f.levels.session.read_only)
        {
            let start = self.response_len();
            Self::splice_changed(list, start, &previous.outbox.waiting, waiting);
            self.waiting = waiting.len();
            self.revision += 1;
            return changed.or(Some((start, f.live.len())));
        }
        changed
    }

    fn update_response(
        &mut self,
        f: &Frame,
        list: &ListState,
        previous: &Frame,
    ) -> Option<(usize, usize)> {
        let old_len = self.response_len();
        let old = &previous.history;
        let next = &f.history;
        let relink = task_links_changed(f, previous);
        if relink {
            self.revision += 1;
        }
        // A page can arrive in the same frame as a committed reply. Appending
        // advances the generation but preserves the previous tail in place.
        let paging = !Arc::ptr_eq(&old.deferred, &next.deferred)
            && (old.same_generation(next)
                || next.blocks.len() > old.blocks.len()
                    && old
                        .blocks
                        .last()
                        .is_some_and(|tail| Arc::ptr_eq(tail, &next.blocks[old.blocks.len() - 1])));
        let anchor = if paging && !list.is_following_tail() {
            let top = list.logical_scroll_top();
            (top.item_ix < old_len).then(|| (self.item(top.item_ix), top))
        } else {
            None
        };
        let (prefix, live_from) = if Arc::ptr_eq(&previous.history, &f.history) {
            let shared = shared_prefix(&previous.live, &f.live);
            let phase_changed = Self::status(f) != Self::status(previous);
            if !phase_changed && shared == f.live.len() && shared == previous.live.len() {
                return relink.then_some((0, shared));
            }
            let base = f.history.blocks.len();
            self.live_toggled
                .retain(|&i| f.live.get(i - base).is_some_and(|r| is_step(r)));
            // A hidden step's streaming body cannot affect layout or counts.
            if !phase_changed
                && shared + 1 == f.live.len()
                && f.live.len() == previous.live.len()
                && is_step(&f.live[shared])
                && is_step(&previous.live[shared])
                && f.live[shared].failed == previous.live[shared].failed
                && f.live[shared].kind == previous.live[shared].kind
                && f.live[shared].running == previous.live[shared].running
                && f.live[shared].tool_status == previous.live[shared].tool_status
                && matches!(self.live.last(), Some(Item::Summary { open: false, .. }))
            {
                return relink.then_some((0, shared));
            }
            let prefix = self.items.len()
                + self.update_live(f, shared, previous.live.get(shared).map(Arc::as_ref));
            (prefix, shared)
        } else {
            let shared = shared_prefix(&previous.history.blocks, &f.history.blocks);
            if paging {
                self.slices.retain(|&i, _| {
                    previous
                        .history
                        .blocks
                        .get(i)
                        .zip(f.history.blocks.get(i))
                        .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
                });
            } else {
                self.toggled.retain(|&i| i < shared);
                self.slices.retain(|&i, _| i < shared);
            }
            self.rebuild(&f.history.blocks);
            self.live.clear();
            self.live_toggled.clear();
            self.update_live(f, 0, None);
            let prefix = self
                .items
                .iter()
                .take_while(|item| item.raw() < shared)
                .count();
            (prefix, 0)
        };
        let len = self.response_len();
        let old = old_len;
        if len != old {
            list.splice(old.min(len)..old, len.saturating_sub(old));
        }
        let changed = prefix.min(old.min(len).saturating_sub(1));
        if len > 0 {
            list.remeasure_items(changed..len);
        }
        if let Some((old, mut top)) = anchor
            && let Some(i) = self.anchor_index(old)
            && i != top.item_ix
        {
            top.item_ix = i;
            list.scroll_to(top);
        }
        Some((if relink { 0 } else { changed }, live_from))
    }
}

impl Item {
    fn raw(&self) -> usize {
        match *self {
            Self::Block(i)
            | Self::Slice(i, _)
            | Self::Decision(i)
            | Self::Summary { first: i, .. } => i,
            // Transient status follows every real row and belongs to no message.
            Self::Compacting | Self::Waiting => usize::MAX,
        }
    }
}

fn shared_prefix(a: &[Arc<Block>], b: &[Arc<Block>]) -> usize {
    a.iter()
        .zip(b)
        .take_while(|(a, b)| Arc::ptr_eq(a, b))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_reply_slices_preserve_raw_message_and_outline_indices() {
        let rows = [
            Arc::new(Block::new(BlockKind::User, "question")),
            Arc::new(Block::new(
                BlockKind::Assistant,
                "A long response with **formatting**.\n\n".repeat(64),
            )),
            Arc::new(Block::new(BlockKind::User, "follow up")),
        ];
        let mut activity = Activity::default();
        activity.rebuild(&rows);
        assert_eq!(activity.turns[0].reply, Some(1));
        assert_eq!(activity.turns[1].user, 2);
        let next = activity.turns[1].item;
        assert!(next > 2);
        assert!(
            activity.items[1..next]
                .iter()
                .all(|item| matches!(item, Item::Slice(1, _)))
        );
        assert_eq!(activity.item(next), Item::Block(2));
    }

    #[test]
    fn step_preferences_rebuild_existing_turns_and_keep_live_tail() {
        use crate::runtime::preferences::General;
        use BlockKind::*;
        let rows = [User, Assistant, Tool("read".into()), Assistant]
            .map(|kind| Arc::new(Block::new(kind, "text")));
        let mut activity = Activity::default();
        activity.rebuild(&rows);
        let list = ListState::new(
            activity.items.len() + 1,
            gpui::ListAlignment::Top,
            gpui::px(100.),
        );
        let mut settings = General {
            all_replies: true,
            ..Default::default()
        };
        activity.display(&settings, &rows, &list);
        assert!(activity.items.contains(&Item::Block(1)));
        assert!(!activity.items.contains(&Item::Block(2)));
        settings.expand_steps = true;
        activity.display(&settings, &rows, &list);
        assert!(activity.items.contains(&Item::Block(2)));
        assert_eq!(activity.branch(1), None);
        assert_eq!(activity.branch(2), Some(Branch::Last));
        assert_eq!(activity.branch(3), None);
        activity.toggle(2, &rows, &list);
        assert_eq!(activity.branch(2), None);
        assert!(!activity.items.contains(&Item::Block(2)));
        assert_eq!(list.item_count(), activity.items.len() + 1);
    }

    #[test]
    fn archived_trailing_thought_expands_above_the_answer() {
        use oven_llm::{ContentBlock, Message};
        let history = crate::model::History::archived(&oven_app::session::ArchivedPage {
            messages: [
                Message::user_text("question"),
                Message::assistant(vec![
                    ContentBlock::text("answer"),
                    ContentBlock::thinking("plan"),
                ]),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, message)| oven_app::HistoryEntry {
                message: Arc::new(message),
                model: None,
                timestamp: i as u64 * 5400,
                thinking_ms: (i == 1).then_some(1400),
            })
            .collect(),
            earlier: None,
            starts_with_summary: false,
            turn_changes: Default::default(),
            change_source: None,
        });
        let rows = &history.blocks;
        for all_replies in [false, true] {
            let mut activity = Activity {
                all_replies,
                ..Default::default()
            };
            activity.rebuild(rows);
            let closed = activity.items.clone();
            assert!(matches!(
                closed.as_slice(),
                [
                    Item::Block(0),
                    Item::Summary {
                        first: 2,
                        thoughts: 1,
                        open: false,
                        ..
                    },
                    Item::Block(1)
                ]
            ));
            let list = ListState::new(closed.len(), gpui::ListAlignment::Top, gpui::px(100.));
            activity.toggle(2, rows, &list);
            assert_eq!(&activity.items[2..], &[Item::Block(2), Item::Block(1)]);
            assert_eq!(activity.branch(2), Some(Branch::Last));
            assert_eq!(activity.branch(1), None);
            assert_eq!(Page::answer_source(rows, 1), "answer");
            assert_eq!(activity.reveal_slice(1, 0, rows, &list), Some(3));
            activity.toggle(2, rows, &list);
            assert_eq!(activity.items, closed);
            assert_eq!(list.item_count(), closed.len());
        }
    }

    #[test]
    fn keeps_all_final_text_blocks_visible_with_trailing_activity() {
        use BlockKind::*;
        let mut rows = [
            User,
            Assistant,
            Tool("read".into()),
            Assistant,
            Assistant,
            Thinking(None),
        ]
        .map(|kind| Arc::new(Block::new(kind, "text")));
        for (i, row) in rows.iter_mut().enumerate() {
            let row = Arc::make_mut(row);
            row.message_index = Some(i.min(3));
            row.timestamp_ms = Some(1000 + if i >= 3 { 181_000 } else { 0 });
        }
        let mut activity = Activity::default();
        activity.rebuild(&rows);
        assert!(!activity.is_final_reply(1));
        assert!(!activity.is_final_reply(3));
        assert!(activity.is_final_reply(4));
        assert!(matches!(
            activity.items.as_slice(),
            [
                Item::Block(0),
                Item::Summary {
                    first: 1,
                    duration_ms: Some(181_000),
                    messages: 1,
                    ..
                },
                Item::Block(3),
                Item::Block(4)
            ]
        ));
        let list = ListState::new(4, gpui::ListAlignment::Top, gpui::px(100.));
        activity.toggle(1, &rows, &list);
        assert_eq!(activity.branch(1), Some(Branch::Middle));
        assert_eq!(activity.branch(2), Some(Branch::Middle));
        assert_eq!(activity.branch(3), None);
        assert_eq!(activity.branch(4), None);
        assert_eq!(activity.branch(5), Some(Branch::Last));
        assert_eq!(
            &activity.items[2..],
            &[
                Item::Block(1),
                Item::Block(2),
                Item::Block(5),
                Item::Block(3),
                Item::Block(4),
            ]
        );
    }

    #[test]
    fn activity_title_uses_turn_time() {
        assert_eq!(
            Activity::title(Some(181_000), Locale::En),
            "Worked for 3m 1s"
        );
        assert_eq!(Activity::title(Some(1500), Locale::Zh), "用时 1.5 秒");
        assert_eq!(
            Activity::title(Some(500_000), Locale::Zh),
            "用时 8 分钟 20 秒"
        );
        assert_eq!(Activity::title(None, Locale::En), "Activity");
    }

    #[test]
    fn tool_labels_stay_on_one_line() {
        let label = |s: &str| Activity::tool_label(s, Locale::Zh);
        assert_eq!(label("读取 文件"), "读取 文件");
        assert_eq!(
            label("Ran python3 - <<'PY'\nprint(1)\nPY"),
            "Ran python3 - <<'PY' …"
        );
        assert_eq!(label("运行\r\n第二行"), "运行 …");
        assert_eq!(label("运行\r第二行"), "运行 …");
        assert_eq!(label("运行\n"), "运行");
        assert_eq!(label("  \n"), Locale::Zh.get(Key::Tool));
    }

    #[test]
    fn groups_all_intermediate_rows_by_turn_and_keeps_live_tail() {
        use BlockKind::*;
        let mut rows: Vec<_> = [
            User,
            Thinking(Some(20)),
            Tool("read".into()),
            Assistant,
            Question(vec![]),
            Reply,
            Thinking(None),
            Assistant,
            User,
            Tool("edit".into()),
            Assistant,
        ]
        .into_iter()
        .map(|kind| Arc::new(Block::new(kind, "")))
        .collect();
        Arc::make_mut(&mut rows[2]).failed = true;
        let mut activity = Activity::default();
        activity.rebuild(&rows);
        let collapsed = activity.items.clone();
        assert_eq!(
            collapsed,
            [
                Item::Block(0),
                Item::Summary {
                    first: 1,
                    duration_ms: None,
                    thoughts: 2,
                    tools: 1,
                    messages: 3,
                    failed: 1,
                    open: false
                },
                Item::Decision(5),
                Item::Block(7),
                Item::Block(8),
                Item::Summary {
                    first: 9,
                    duration_ms: None,
                    thoughts: 0,
                    tools: 1,
                    messages: 0,
                    failed: 0,
                    open: false
                },
                Item::Block(10)
            ]
        );
        let list = ListState::new(
            collapsed.len() + 2,
            gpui::ListAlignment::Top,
            gpui::px(100.),
        );
        assert_eq!(activity.turns[1].item, 4);
        assert_eq!(activity.turns[1].user, 8);
        assert_eq!(activity.turns[1].reply, Some(10));
        activity.toggle(1, &rows, &list);
        assert_eq!(activity.turns[1].item, 9);
        assert_eq!(list.item_count(), collapsed.len() + 2 + 5);
        assert_eq!(
            &activity.items[2..9],
            &[
                Item::Block(1),
                Item::Block(2),
                Item::Block(3),
                Item::Block(4),
                Item::Block(5),
                Item::Block(6),
                Item::Block(7)
            ]
        );
        assert_eq!(activity.items[10], collapsed[5]);
        activity.toggle(1, &rows, &list);
        assert_eq!(activity.items, collapsed);
        assert_eq!(list.item_count(), collapsed.len() + 2);
    }

    #[test]
    fn folds_earlier_text_but_keeps_direct_answers_and_interrupted_output() {
        use BlockKind::*;
        let rows = [
            User,
            Assistant,
            Assistant,
            User,
            Assistant,
            User,
            Assistant,
            Tool("read".into()),
            Stopped,
            User,
        ]
        .map(|kind| Arc::new(Block::new(kind, "")));
        let mut activity = Activity::default();
        activity.rebuild(&rows);
        assert_eq!(
            activity.items,
            [
                Item::Block(0),
                Item::Summary {
                    first: 1,
                    duration_ms: None,
                    thoughts: 0,
                    tools: 0,
                    messages: 1,
                    failed: 0,
                    open: false
                },
                Item::Block(2),
                Item::Block(3),
                Item::Block(4),
                Item::Block(5),
                Item::Summary {
                    first: 6,
                    duration_ms: None,
                    thoughts: 0,
                    tools: 1,
                    messages: 1,
                    failed: 0,
                    open: false
                },
                Item::Block(8),
                Item::Block(9),
            ]
        );
    }
}
