//! Desktop transcript layout and status for one published frame.
use crate::{
    i18n::{Caption, Key, Locale},
    model::{Frame, Row, RowKind},
};
use gpui::ListState;
use std::{collections::HashSet, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Item {
    Row(usize),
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

// Only committed turns are grouped. Live rows keep their original order.
#[derive(Default)]
pub(super) struct Activity {
    items: Vec<Item>,
    open: HashSet<usize>,
}

impl Activity {
    pub fn new(frame: &Frame) -> Self {
        let mut activity = Self::default();
        activity.rebuild(&frame.history.rows);
        activity
    }

    fn rebuild(&mut self, rows: &[Arc<Row>]) {
        self.items.clear();
        let mut start = 0;
        for turn in rows.chunk_by(|_, next| next.kind != RowKind::User) {
            let first = usize::from(turn[0].kind == RowKind::User);
            // A final answer can span several text blocks and precede tool or thinking rows.
            let answer = turn
                .iter()
                .rposition(|r| matches!(r.kind, RowKind::Assistant | RowKind::Stopped));
            let visible = |i: usize| {
                answer.is_some_and(|last| {
                    i == last
                        || (turn[i].kind == RowKind::Assistant
                            && turn[i].message_index.is_some()
                            && turn[i].message_index == turn[last].message_index)
                })
            };
            if first == 1 {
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
                open = self.open.contains(&(start + index));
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
            self.items.extend(
                (first..turn.len())
                    .filter(|&i| open || visible(i))
                    .map(|i| Item::Row(start + i)),
            );
            start += turn.len();
        }
    }

    pub fn toggle(&mut self, first: usize, rows: &[Arc<Row>], list: &ListState) {
        if !self.open.remove(&first) {
            self.open.insert(first);
        }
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

    pub fn len(&self, f: &Frame) -> usize {
        self.items.len() + f.live.len()
    }
    pub fn item(&self, f: &Frame, position: usize) -> Item {
        self.items
            .get(position)
            .copied()
            .unwrap_or_else(|| Item::Row(f.history.rows.len() + (position - self.items.len())))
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

    pub fn answering(f: &Frame) -> Option<usize> {
        let rows = &f.history.rows;
        (f.levels.phase.is_active() && f.pending.is_none() && rows.last()?.kind == RowKind::User)
            .then(|| rows.len() - 1)
    }

    pub fn update_list(&mut self, f: &Frame, list: &ListState, previous: &Frame) {
        let answering = Self::answering(f);
        let old_answering = Self::answering(previous);
        let prefix = if Arc::ptr_eq(&previous.history, &f.history) && answering == old_answering {
            self.items.len() + shared_prefix(&previous.live, &f.live)
        } else {
            let mut shared = shared_prefix(&previous.history.rows, &f.history.rows);
            // A shared question row changes height when the animation starts or ends.
            if answering != old_answering
                && let Some(index) = answering.or(old_answering)
            {
                shared = shared.min(index);
            }
            self.open.retain(|&i| i < shared);
            self.rebuild(&f.history.rows);
            self.items
                .iter()
                .take_while(|item| match item {
                    Item::Row(i) => *i < shared,
                    Item::Summary { first, .. } => *first < shared,
                })
                .count()
        };
        let len = self.len(f);
        let old = list.item_count();
        if len != old {
            list.splice(old.min(len)..old, len.saturating_sub(old));
        }
        if len == 0 {
            return;
        }
        list.remeasure_items(prefix.min(old.min(len).saturating_sub(1))..len);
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
        activity.toggle(1, &rows, &list);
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
