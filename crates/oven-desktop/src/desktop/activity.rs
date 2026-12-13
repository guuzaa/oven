//! Desktop transcript layout and status for one published frame.
use crate::{
    i18n::{Caption, Key, Locale},
    model::{Frame, Row, RowKind},
};
use gpui::{ListOffset, ListState, px};
use std::{borrow::Cow, collections::HashSet, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Item {
    Row(usize),
    Summary {
        first: usize,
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
            let has_answer = matches!(
                turn.last().unwrap().kind,
                RowKind::Assistant | RowKind::Stopped
            );
            let end = turn.len() - usize::from(has_answer);
            if first == 1 {
                self.items.push(Item::Row(start));
            }
            if first < end {
                let mut thoughts = 0;
                let mut tools = 0;
                let mut failed = 0;
                for row in &turn[first..end] {
                    match row.kind {
                        RowKind::Thinking(_) => thoughts += 1,
                        RowKind::Tool(_) => tools += 1,
                        _ => {}
                    }
                    failed += usize::from(row.failed);
                }
                let open = self.open.contains(&(start + first));
                self.items.push(Item::Summary {
                    first: start + first,
                    thoughts,
                    tools,
                    messages: end - first - thoughts - tools,
                    failed,
                    open,
                });
                if open {
                    self.items
                        .extend((start + first..start + end).map(Item::Row));
                }
            }
            if has_answer {
                self.items.push(Item::Row(start + end));
            }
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
        self.items.len() + f.live.len() + usize::from(f.pending.as_ref().is_some_and(|p| p.free))
    }
    pub fn item(&self, f: &Frame, position: usize) -> Item {
        self.items
            .get(position)
            .copied()
            .unwrap_or_else(|| Item::Row(f.history.rows.len() + (position - self.items.len())))
    }

    pub fn row(f: &Frame, index: usize, lang: Locale) -> Option<Cow<'_, Row>> {
        if let Some(row) = f
            .history
            .rows
            .get(index)
            .or_else(|| f.live.get(index - f.history.rows.len()))
        {
            return Some(Cow::Borrowed(row));
        }
        let p = f
            .pending
            .as_ref()
            .filter(|p| p.free && index == f.history.rows.len() + f.live.len())?;
        Some(Cow::Owned(Row::new(
            RowKind::Question(vec![]),
            p.text.render(lang),
        )))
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

    pub fn status(f: &Frame, lang: Locale) -> String {
        if matches!(f.levels.phase, oven_app::AppPhase::Cancelling { .. }) {
            return lang.get(Key::Stopping).into();
        }
        if f.pending.is_some() {
            return lang.get(Key::Waiting).into();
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

    pub fn update_list(
        &mut self,
        f: &Frame,
        list: &ListState,
        previous: &Frame,
        new_question: bool,
    ) {
        let prefix = if Arc::ptr_eq(&previous.history, &f.history) {
            self.items.len() + shared_prefix(&previous.live, &f.live)
        } else {
            let shared = shared_prefix(&previous.history.rows, &f.history.rows);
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
        if new_question && list.is_following_tail() {
            list.scroll_to(ListOffset {
                item_ix: len - 1,
                offset_in_item: px(0.),
            });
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
