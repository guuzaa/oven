//! Desktop transcript layout and status for one published frame.
mod pages;
use crate::{
    i18n::{Key, Locale},
    model::{Frame, Row, RowKind},
};
use gpui::ListState;
pub(in crate::desktop) use pages::Page;
use std::{collections::HashSet, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::desktop) enum Item {
    Row(usize),
    Page(usize, Page),
    Compacting,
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

#[derive(Clone, Copy)]
pub(in crate::desktop) struct Turn {
    pub item: usize,
    pub user: usize,
    pub reply: Option<usize>,
}

#[derive(Default)]
pub(in crate::desktop) struct Activity {
    pub revision: u64,
    items: Vec<Item>,
    live: Vec<Item>,
    live_toggled: HashSet<usize>,
    // Retain byte ranges only, never copies of history text.
    pages: std::collections::HashMap<usize, Vec<Item>>,
    pub turns: Vec<Turn>,
    toggled: HashSet<usize>,
    collapsed: HashSet<usize>,
    expand_steps: bool,
    all_replies: bool,
}

fn is_step(row: &Row) -> bool {
    matches!(row.kind, RowKind::Thinking(_) | RowKind::Tool(_))
}

fn summary<'a>(
    first: usize,
    rows: impl Iterator<Item = &'a Arc<Row>>,
    duration_ms: Option<u64>,
    open: bool,
) -> Item {
    let (mut thoughts, mut tools, mut messages, mut failed) = (0, 0, 0, 0);
    for row in rows {
        match row.kind {
            RowKind::Thinking(_) => thoughts += 1,
            RowKind::Tool(_) => tools += 1,
            _ => messages += 1,
        }
        failed += usize::from(row.failed);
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

fn turn_duration_ms(turn: &[Arc<Row>]) -> Option<u64> {
    let begin = turn[0].timestamp_ms?;
    turn[1..]
        .iter()
        .filter_map(|r| r.timestamp_ms)
        .max()?
        .checked_sub(begin)
}

fn same_answer(row: &Row, last: &Row, is_last: bool) -> bool {
    is_last
        || (row.kind == RowKind::Assistant
            && row.message_index.is_some()
            && row.message_index == last.message_index)
}

/// Work from the original rows: virtual pages can duplicate table headers.
pub(in crate::desktop) fn answer_parts(
    rows: &[Arc<Row>],
    last: usize,
) -> impl Iterator<Item = &str> {
    answer_rows(rows, last).map(|(_, row)| row.body.as_str())
}

pub(in crate::desktop) fn answer_rows(
    rows: &[Arc<Row>],
    last: usize,
) -> impl Iterator<Item = (usize, &Row)> {
    let start = rows[..last]
        .iter()
        .rposition(|r| r.kind == RowKind::User)
        .map_or(0, |i| i + 1);
    rows[start..=last]
        .iter()
        .enumerate()
        .filter(move |(i, row)| same_answer(row, &rows[last], start + i == last))
        .map(move |(i, row)| (start + i, row.as_ref()))
}

impl Activity {
    pub fn collapsed(&self, index: usize) -> bool {
        self.collapsed.contains(&index)
    }

    pub fn toggle_answer(&mut self, index: usize, rows: &[Arc<Row>], list: &ListState) {
        if !self.is_final_reply(index) {
            return;
        }
        if !self.collapsed.remove(&index) {
            self.collapsed.insert(index);
        }
        let top = list.logical_scroll_top();
        self.refresh(rows, list);
        let start = rows[..index]
            .iter()
            .rposition(|row| row.kind == RowKind::User)
            .unwrap_or_default();
        let first = self
            .items
            .iter()
            .position(|item| {
                let i = item.raw();
                (start..=index).contains(&i)
                    && same_answer(&rows[i], &rows[index], i == index)
                    && matches!(item, Item::Row(_) | Item::Page(..))
            })
            .unwrap();
        let end = self
            .items
            .iter()
            .rposition(|item| item.raw() == index)
            .unwrap()
            + 1;
        list.remeasure_items(first..end);
        if top.item_ix >= first || list.is_following_tail() {
            list.scroll_to(gpui::ListOffset {
                item_ix: first,
                offset_in_item: -gpui::px(crate::ui::HEADER),
            });
        }
    }

    pub fn new(frame: &Frame, general: &crate::runtime::preferences::General) -> Self {
        let mut activity = Self {
            expand_steps: general.expand_steps,
            all_replies: general.all_replies,
            ..Default::default()
        };
        activity.rebuild(&frame.history.rows);
        activity.update_live(frame, 0, None);
        activity
    }

    fn rebuild(&mut self, rows: &[Arc<Row>]) {
        self.revision += 1;
        self.items.clear();
        self.turns.clear();
        let mut start = 0;
        for turn in rows.chunk_by(|_, next| next.kind != RowKind::User) {
            self.push_turn(start, turn);
            start += turn.len();
        }
    }

    fn push_turn(&mut self, start: usize, turn: &[Arc<Row>]) {
        let first = usize::from(turn[0].kind == RowKind::User);
        // A final answer can span several text blocks and precede tool or thinking rows.
        let answer = turn
            .iter()
            .rposition(|r| matches!(r.kind, RowKind::Assistant | RowKind::Stopped));
        let visible = |i: usize| {
            (self.all_replies && turn[i].kind == RowKind::Assistant)
                || answer.is_some_and(|last| {
                    i == last
                        || (turn[i].kind == RowKind::Assistant
                            && turn[i].message_index.is_some()
                            && turn[i].message_index == turn[last].message_index)
                })
        };
        if first == 1 {
            self.turns.push(Turn {
                item: self.items.len(),
                user: start,
                reply: answer.map(|i| start + i),
            });
            self.items.push(Item::Row(start));
        }
        let mut begin = first;
        while begin < turn.len() {
            let end = if self.all_replies {
                let shown = visible(begin);
                (begin + 1..turn.len())
                    .find(|&i| visible(i) != shown)
                    .unwrap_or(turn.len())
            } else {
                turn.len()
            };
            let mut folded = (begin..end).filter(|&i| !visible(i)).peekable();
            let mut open = false;
            if let Some(&index) = folded.peek() {
                let duration = (first == 1 && !self.all_replies)
                    .then(|| turn_duration_ms(turn))
                    .flatten();
                open = self.expand_steps ^ self.toggled.contains(&(start + index));
                self.items.push(summary(
                    start + index,
                    folded.map(|i| &turn[i]),
                    duration,
                    open,
                ));
            }
            for i in (begin..end).filter(|&i| open || visible(i)) {
                let index = start + i;
                if let Some(last) = answer
                    && self.collapsed.contains(&(start + last))
                    && same_answer(&turn[i], &turn[last], i == last)
                {
                    self.items.extend((i == last).then_some(Item::Row(index)));
                    continue;
                }
                if pages::candidate(&turn[i]) {
                    let parts = self
                        .pages
                        .entry(index)
                        .or_insert_with(|| pages::split(index, &turn[i].body));
                    self.items.extend_from_slice(parts);
                } else {
                    self.items.push(Item::Row(index));
                }
            }
            begin = end;
        }
    }

    pub fn toggle(&mut self, first: usize, rows: &[Arc<Row>], list: &ListState) {
        if !self.toggled.remove(&first) {
            self.toggled.insert(first);
        }
        self.refresh(rows, list);
    }

    pub fn display(
        &mut self,
        general: &crate::runtime::preferences::General,
        rows: &[Arc<Row>],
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

    fn refresh(&mut self, rows: &[Arc<Row>], list: &ListState) {
        let old = std::mem::take(&mut self.items);
        self.rebuild(rows);
        Self::splice_changed(list, 0, &old, &self.items);
    }

    fn splice_changed(list: &ListState, base: usize, old: &[Item], new: &[Item]) {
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
        self.items.len() + self.live.len()
    }

    pub fn item(&self, position: usize) -> Item {
        self.items
            .get(position)
            .copied()
            .unwrap_or_else(|| self.live[position - self.items.len()])
    }

    pub fn reveal_page(
        &mut self,
        raw: usize,
        offset: usize,
        rows: &[Arc<Row>],
        list: &ListState,
    ) -> Option<usize> {
        let turn = self.turns.iter().rev().find(|t| t.user < raw);
        if let Some(last) = turn.and_then(|t| t.reply)
            && raw <= last
            && self.collapsed(last)
            && same_answer(&rows[raw], &rows[last], raw == last)
        {
            self.toggle_answer(last, rows, list);
        }
        let find = |s: &Self| {
            (0..s.len()).find(|&i| match s.item(i) {
                Item::Row(r) => r == raw && offset == 0,
                Item::Page(r, p) => r == raw && p.start == offset,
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

    pub fn is_final_reply(&self, index: usize) -> bool {
        let end = self.turns.partition_point(|turn| turn.user < index);
        self.turns[..end]
            .last()
            .is_some_and(|turn| turn.reply == Some(index))
    }

    pub fn message_pages(&self, index: usize, row: &Row) -> impl Iterator<Item = Page> {
        let pages = self.pages.get(&index).map_or_else(
            || {
                let start = self.live.partition_point(|item| item.raw() < index);
                let end = self.live.partition_point(|item| item.raw() <= index);
                &self.live[start..end]
            },
            Vec::as_slice,
        );
        let whole = Page::whole(row);
        pages
            .is_empty()
            .then_some(whole)
            .into_iter()
            .chain(pages.iter().filter_map(move |item| match item {
                Item::Page(_, page) => Some(*page),
                Item::Row(_) => Some(whole),
                Item::Summary { .. } | Item::Compacting => None,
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

    fn update_live(&mut self, f: &Frame, shared: usize, previous: Option<&Row>) -> usize {
        let base = f.history.rows.len();
        // Rebuild only the affected run. A text or prompt boundary seals it.
        let mut start = shared;
        if f.live.get(shared).is_some_and(|r| is_step(r)) || previous.is_some_and(is_step) {
            while start > 0 && is_step(&f.live[start - 1]) {
                start -= 1;
            }
        }
        let prefix = self.live.partition_point(|item| item.raw() < base + start);
        let mut preserved = prefix;
        if let Some(row) = f.live.get(start).filter(|r| pages::candidate(r)) {
            preserved = pages::update(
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
                    && matches!(run[0].kind, RowKind::Thinking(_)))
            {
                let open = self.expand_steps ^ self.live_toggled.contains(&first);
                self.live.push(summary(first, run.iter(), None, open));
                if !open {
                    continue;
                }
            }
            for (i, row) in run.iter().enumerate() {
                if pages::candidate(row) {
                    self.live.extend(pages::split(first + i, &row.body));
                } else {
                    self.live.push(Item::Row(first + i));
                }
            }
        }
        if matches!(f.levels.phase, oven_app::AppPhase::Compacting { .. }) {
            self.live.push(Item::Compacting);
        }
        preserved
    }

    pub fn row(f: &Frame, index: usize) -> Option<&Row> {
        f.history
            .rows
            .get(index)
            .or_else(|| f.live.get(index - f.history.rows.len()))
            .map(Arc::as_ref)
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
                format!("{seconds}.{}秒", ms / 100 % 10)
            }
            0..60 if lang == Locale::Zh => format!("{seconds}秒"),
            _ if lang == Locale::Zh => format!("{}分钟{}秒", seconds / 60, seconds % 60),
            0..60 if ms / 100 % 10 != 0 => format!("{seconds}.{}s", ms / 100 % 10),
            0..60 => format!("{seconds}s"),
            _ => format!("{}m {}s", seconds / 60, seconds % 60),
        };
        format!("{} {time}", lang.get(Key::WorkedFor))
    }

    // Return the first list item whose contents or measurement may have changed.
    pub fn update_list(&mut self, f: &Frame, list: &ListState, previous: &Frame) -> Option<usize> {
        let paging = !Arc::ptr_eq(&previous.history, &f.history)
            && previous.history.same_generation(&f.history)
            && !Arc::ptr_eq(&previous.history.deferred, &f.history.deferred);
        // A newly visible Markdown reply can expand into many list items.
        // Anchor by raw row and page, not by the old list index.
        let anchor = if paging && !list.is_following_tail() {
            let top = list.logical_scroll_top();
            self.items.get(top.item_ix).map(|item| (*item, top))
        } else {
            None
        };
        let prefix = if Arc::ptr_eq(&previous.history, &f.history) {
            let shared = shared_prefix(&previous.live, &f.live);
            // Compaction can start and finish without changing any message.
            let phase_changed = matches!(f.levels.phase, oven_app::AppPhase::Compacting { .. })
                != matches!(previous.levels.phase, oven_app::AppPhase::Compacting { .. });
            if !phase_changed && shared == f.live.len() && shared == previous.live.len() {
                return None;
            }
            let base = f.history.rows.len();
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
                && matches!(self.live.last(), Some(Item::Summary { open: false, .. }))
            {
                return None;
            }
            self.items.len()
                + self.update_live(f, shared, previous.live.get(shared).map(Arc::as_ref))
        } else {
            let shared = shared_prefix(&previous.history.rows, &f.history.rows);
            if paging {
                self.pages.retain(|&i, _| {
                    previous
                        .history
                        .rows
                        .get(i)
                        .zip(f.history.rows.get(i))
                        .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
                });
            } else {
                self.toggled.retain(|&i| i < shared);
                self.collapsed.retain(|&i| i < shared);
                self.pages.retain(|&i, _| i < shared);
            }
            self.rebuild(&f.history.rows);
            self.live.clear();
            self.live_toggled.clear();
            self.update_live(f, 0, None);
            self.items
                .iter()
                .take_while(|item| item.raw() < shared)
                .count()
        };
        let len = self.len();
        let old = list.item_count();
        if len != old {
            list.splice(old.min(len)..old, len.saturating_sub(old));
        }
        let changed = prefix.min(old.min(len).saturating_sub(1));
        if len > 0 {
            list.remeasure_items(changed..len);
        }
        if let Some((old, mut top)) = anchor
            && let Some(i) = self
                .items
                .iter()
                .position(|item| *item == old)
                .or_else(|| self.items.iter().position(|item| item.raw() == old.raw()))
            && i != top.item_ix
        {
            top.item_ix = i;
            list.scroll_to(top);
        }
        Some(changed)
    }
}

impl Item {
    fn raw(&self) -> usize {
        match *self {
            Self::Row(i) | Self::Page(i, _) | Self::Summary { first: i, .. } => i,
            // Transient status follows every real row and belongs to no message.
            Self::Compacting => usize::MAX,
        }
    }
}

fn shared_prefix(a: &[Arc<Row>], b: &[Arc<Row>]) -> usize {
    a.iter()
        .zip(b)
        .take_while(|(a, b)| Arc::ptr_eq(a, b))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_reply_pages_preserve_raw_message_and_outline_indices() {
        let rows = [
            Arc::new(Row::new(RowKind::User, "question")),
            Arc::new(Row::new(
                RowKind::Assistant,
                "A long response with **formatting**.\n\n".repeat(64),
            )),
            Arc::new(Row::new(RowKind::User, "follow up")),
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
                .all(|item| matches!(item, Item::Page(1, _)))
        );
        assert_eq!(activity.item(next), Item::Row(2));
    }

    #[test]
    fn step_preferences_rebuild_existing_turns_and_keep_live_tail() {
        use crate::runtime::preferences::General;
        use RowKind::*;
        let rows = [User, Assistant, Tool("read".into()), Assistant]
            .map(|kind| Arc::new(Row::new(kind, "text")));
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
        assert!(activity.items.contains(&Item::Row(1)));
        assert!(!activity.items.contains(&Item::Row(2)));
        settings.expand_steps = true;
        activity.display(&settings, &rows, &list);
        assert!(activity.items.contains(&Item::Row(2)));
        activity.toggle(2, &rows, &list);
        assert!(!activity.items.contains(&Item::Row(2)));
        assert_eq!(list.item_count(), activity.items.len() + 1);
    }

    #[test]
    fn keeps_all_final_text_blocks_visible_with_trailing_activity() {
        use RowKind::*;
        let mut rows = [
            User,
            Assistant,
            Tool("read".into()),
            Assistant,
            Assistant,
            Thinking(None),
        ]
        .map(|kind| Arc::new(Row::new(kind, "text")));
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
                Item::Row(0),
                Item::Summary {
                    first: 1,
                    duration_ms: Some(181_000),
                    messages: 1,
                    ..
                },
                Item::Row(3),
                Item::Row(4)
            ]
        ));
        let list = ListState::new(4, gpui::ListAlignment::Top, gpui::px(100.));
        activity.toggle(1, &rows, &list);
        assert_eq!(
            &activity.items[2..],
            &[
                Item::Row(1),
                Item::Row(2),
                Item::Row(3),
                Item::Row(4),
                Item::Row(5)
            ]
        );
    }

    #[test]
    fn activity_title_uses_turn_time() {
        assert_eq!(
            Activity::title(Some(181_000), Locale::En),
            "Worked for 3m 1s"
        );
        assert_eq!(Activity::title(Some(1500), Locale::Zh), "用时 1.5秒");
        assert_eq!(Activity::title(Some(500_000), Locale::Zh), "用时 8分钟20秒");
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
        use RowKind::*;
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
        .map(|kind| Arc::new(Row::new(kind, "")))
        .collect();
        Arc::make_mut(&mut rows[2]).failed = true;
        let mut activity = Activity::default();
        activity.rebuild(&rows);
        let collapsed = activity.items.clone();
        assert_eq!(
            collapsed,
            [
                Item::Row(0),
                Item::Summary {
                    first: 1,
                    duration_ms: None,
                    thoughts: 2,
                    tools: 1,
                    messages: 3,
                    failed: 1,
                    open: false
                },
                Item::Row(7),
                Item::Row(8),
                Item::Summary {
                    first: 9,
                    duration_ms: None,
                    thoughts: 0,
                    tools: 1,
                    messages: 0,
                    failed: 0,
                    open: false
                },
                Item::Row(10)
            ]
        );
        let list = ListState::new(
            collapsed.len() + 2,
            gpui::ListAlignment::Top,
            gpui::px(100.),
        );
        assert_eq!(activity.turns[1].item, 3);
        assert_eq!(activity.turns[1].user, 8);
        assert_eq!(activity.turns[1].reply, Some(10));
        activity.toggle(1, &rows, &list);
        assert_eq!(activity.turns[1].item, 9);
        assert_eq!(list.item_count(), collapsed.len() + 2 + 6);
        assert_eq!(
            &activity.items[2..9],
            &[
                Item::Row(1),
                Item::Row(2),
                Item::Row(3),
                Item::Row(4),
                Item::Row(5),
                Item::Row(6),
                Item::Row(7)
            ]
        );
        assert_eq!(activity.items[10], collapsed[4]);
        activity.toggle(1, &rows, &list);
        assert_eq!(activity.items, collapsed);
        assert_eq!(list.item_count(), collapsed.len() + 2);
    }

    #[test]
    fn folds_earlier_text_but_keeps_direct_answers_and_interrupted_output() {
        use RowKind::*;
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
        .map(|kind| Arc::new(Row::new(kind, "")));
        let mut activity = Activity::default();
        activity.rebuild(&rows);
        assert_eq!(
            activity.items,
            [
                Item::Row(0),
                Item::Summary {
                    first: 1,
                    duration_ms: None,
                    thoughts: 0,
                    tools: 0,
                    messages: 1,
                    failed: 0,
                    open: false
                },
                Item::Row(2),
                Item::Row(3),
                Item::Row(4),
                Item::Row(5),
                Item::Summary {
                    first: 6,
                    duration_ms: None,
                    thoughts: 0,
                    tools: 1,
                    messages: 1,
                    failed: 0,
                    open: false
                },
                Item::Row(8),
                Item::Row(9),
            ]
        );
    }
}
