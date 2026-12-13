//! Desktop transcript layout and status for one published frame.
use crate::{
    i18n::{Caption, Key, Locale},
    model::{Frame, Row, RowKind},
};
use gpui::{ListOffset, ListState, px};
use std::{borrow::Cow, sync::Arc};

pub(super) struct Activity<'a>(pub &'a Frame);

impl<'a> Activity<'a> {
    pub fn len(&self) -> usize {
        let f = self.0;
        f.history.rows.len()
            + f.live.len()
            + usize::from(f.pending.as_ref().is_some_and(|p| p.free))
    }

    pub fn row(&self, index: usize, lang: Locale) -> Option<Cow<'a, Row>> {
        let f = self.0;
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
            .filter(|p| p.free && index + 1 == self.len())?;
        Some(Cow::Owned(Row::new(
            RowKind::Question(vec![]),
            p.text.render(lang),
        )))
    }

    pub fn status(&self, lang: Locale) -> String {
        let f = self.0;
        if matches!(f.levels.phase, oven_app::AppPhase::Cancelling { .. }) {
            return lang.get(Key::Stopping).into();
        }
        if f.pending.is_some() {
            return lang.get(Key::Waiting).into();
        }
        let stage = match f.live.iter().rev().find(|r| r.running).map(|r| &r.kind) {
            Some(RowKind::Tool(summary)) => return summary.clone(),
            Some(RowKind::Thinking(_)) => Key::Thinking,
            Some(RowKind::Assistant) => Key::Generating,
            _ => Key::WaitingModel,
        };
        match f.step {
            Some(n) => Caption::Step(n, stage).render(lang),
            None => lang.get(Key::Running).into(),
        }
    }

    pub fn update_list(&self, list: &ListState, previous: &Frame, new_question: bool) {
        let f = self.0;
        let len = self.len();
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
        // Parallel calls can change above the tail. Skip the shared history on deltas.
        let prefix = if Arc::ptr_eq(&previous.history, &f.history) {
            f.history.rows.len() + shared_prefix(&previous.live, &f.live)
        } else {
            shared_prefix(&previous.history.rows, &f.history.rows)
        };
        list.remeasure_items(prefix.min(old.min(len).saturating_sub(1))..len);
    }
}

fn shared_prefix(a: &[Arc<Row>], b: &[Arc<Row>]) -> usize {
    a.iter()
        .zip(b)
        .take_while(|(a, b)| Arc::ptr_eq(a, b))
        .count()
}
