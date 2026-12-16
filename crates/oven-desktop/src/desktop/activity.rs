//! Desktop transcript layout and status for one published frame.
mod pages;
use crate::{
    i18n::{Caption, Key, Locale},
    model::{Frame, Row, RowKind},
};
use gpui::ListState;
pub(super) use pages::Page;
use std::{collections::HashSet, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Item {
    Row(usize),
    Page(usize, Page),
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
pub(super) struct Turn {
    pub item: usize,
    pub user: usize,
    pub reply: Option<usize>,
}

// Only committed turns are grouped. Live rows keep their original order.
#[derive(Default)]
pub(super) struct Activity {
    pub revision: u64,
    items: Vec<Item>,
    live: Vec<Item>,
    // Retain byte ranges only, never copies of history text.
    pages: std::collections::HashMap<usize, Vec<Item>>,
    pub turns: Vec<Turn>,
    toggled: HashSet<usize>,
    expand_steps: bool,
    all_replies: bool,
}

impl Activity {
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
            let mut open = false;
            let mut folded = (first..turn.len()).filter(|&i| !visible(i)).peekable();
            if let Some(&index) = folded.peek() {
                let mut thoughts = 0;
                let mut tools = 0;
                let mut failed = 0;
                let mut messages = 0;
                for i in folded {
                    let row = &turn[i];
                    match row.kind {
                        RowKind::Thinking(_) => thoughts += 1,
                        RowKind::Tool(_) => tools += 1,
                        _ => messages += 1,
                    }
                    failed += usize::from(row.failed);
                }
                let duration_ms = if first == 1 {
                    turn[0].timestamp_ms.and_then(|begin| {
                        turn[1..]
                            .iter()
                            .filter_map(|r| r.timestamp_ms)
                            .max()?
                            .checked_sub(begin)
                    })
                } else {
                    None
                };
                open = self.expand_steps ^ self.toggled.contains(&(start + index));
                self.items.push(Item::Summary {
                    first: start + index,
                    duration_ms,
                    thoughts,
                    tools,
                    messages,
                    failed,
                    open,
                });
            }
            for i in (first..turn.len()).filter(|&i| open || visible(i)) {
                let index = start + i;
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
            start += turn.len();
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
        let prefix = old
            .iter()
            .zip(&self.items)
            .take_while(|(a, b)| a == b)
            .count();
        let suffix = old[prefix..]
            .iter()
            .rev()
            .zip(self.items[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        list.splice(
            prefix..old.len() - suffix,
            self.items.len() - prefix - suffix,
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

    fn update_live(&mut self, f: &Frame, shared: usize, previous: Option<&Row>) -> usize {
        let base = f.history.rows.len();
        let prefix = self.live.partition_point(|item| match item {
            Item::Row(i) | Item::Page(i, _) => *i < base + shared,
            Item::Summary { .. } => unreachable!(),
        });
        let mut preserved = prefix;
        let mut changed = f.live.iter().enumerate().skip(shared).peekable();
        if let Some(&(i, row)) = changed.peek()
            && pages::candidate(row)
        {
            changed.next();
            preserved = pages::update(
                &mut self.live,
                prefix,
                base + i,
                &row.body,
                previous
                    .filter(|old| old.kind == row.kind)
                    .map(|old| old.body.as_str()),
            );
        } else {
            self.live.truncate(prefix);
        }
        for (i, row) in changed {
            if pages::candidate(row) {
                self.live.extend(pages::split(base + i, &row.body));
            } else {
                self.live.push(Item::Row(base + i));
            }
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
            0..60 if ms / 100 % 10 != 0 => format!("{seconds}.{}s", ms / 100 % 10),
            0..60 => format!("{seconds}s"),
            _ => format!("{}m {}s", seconds / 60, seconds % 60),
        };
        format!("{} {time}", lang.get(Key::WorkedFor))
    }

    pub fn status(f: &Frame, lang: Locale) -> String {
        if matches!(f.levels.phase, oven_app::AppPhase::Cancelling { .. }) {
            return lang.get(Key::Stopping).into();
        }
        if f.pending.is_some() {
            return lang.get(Key::Waiting).into();
        }
        if f.recovering {
            return lang.get(Key::Recovering).into();
        }
        let stage = match f.live.iter().rev().find(|r| r.running).map(|r| &r.kind) {
            Some(RowKind::Tool(summary)) => return Self::tool_label(summary, lang),
            Some(RowKind::Thinking(_)) => Key::Thinking,
            Some(RowKind::Assistant) => Key::Generating,
            _ => Key::WaitingModel,
        };
        match f.step {
            Some(n) => Caption::Step(n, stage).render(lang),
            None => lang.get(Key::Running).into(),
        }
    }

    // Return the first list item whose contents or measurement may have changed.
    pub fn update_list(&mut self, f: &Frame, list: &ListState, previous: &Frame) -> Option<usize> {
        let prefix = if Arc::ptr_eq(&previous.history, &f.history) {
            let shared = shared_prefix(&previous.live, &f.live);
            if shared == f.live.len() && shared == previous.live.len() {
                return None;
            }
            self.items.len()
                + self.update_live(f, shared, previous.live.get(shared).map(Arc::as_ref))
        } else {
            let shared = shared_prefix(&previous.history.rows, &f.history.rows);
            self.toggled.retain(|&i| i < shared);
            self.pages.retain(|&i, _| i < shared);
            self.rebuild(&f.history.rows);
            self.live.clear();
            self.update_live(f, 0, None);
            self.items
                .iter()
                .take_while(|item| match item {
                    Item::Row(i) | Item::Page(i, _) => *i < shared,
                    Item::Summary { first, .. } => *first < shared,
                })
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
        Some(changed)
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
        assert_eq!(Activity::title(Some(1500), Locale::Zh), "用时 1.5s");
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
