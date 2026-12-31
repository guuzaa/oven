//! Keep actionable notices across coalesced snapshots. One-line status
//! updates can replace each other, but must not erase unread instructions.
use super::{Frame, watch};
use oven_app::{PermissionReceipt, PermissionSettings};
use std::{collections::VecDeque, sync::Arc, time::Instant};

const MAX_PENDING: usize = 4;
const MAX_BYTES: usize = 64 * 1024;

type Queue = VecDeque<(Arc<str>, Instant)>;

#[derive(Clone, Default)]
pub(crate) struct Backlog(Option<Arc<Queue>>);

impl Backlog {
    pub(crate) fn next(&self, after: Option<Instant>) -> Option<(&str, Instant)> {
        self.0
            .as_ref()?
            .iter()
            .find(|(_, at)| after.is_none_or(|last| *at > last))
            .map(|(text, at)| (text.as_ref(), *at))
    }
}

pub(crate) fn summary(text: &str) -> Option<&str> {
    if PermissionSettings::notice_duration(text).is_some() {
        return Some(text);
    }
    text.lines().map(str::trim).find(|line| !line.is_empty())
}

pub(crate) fn has_details(text: &str) -> bool {
    summary(text).is_some_and(|line| text.trim() != line || line.chars().nth(60).is_some())
        && PermissionSettings::notice_duration(text).is_none()
        && PermissionReceipt::from_notice(text).is_none()
}

impl Frame {
    pub(crate) fn push_notice(&mut self, text: String) {
        let now = Instant::now();
        let Some((previous, at)) = self.notice.replace((text, now)) else {
            return;
        };
        if previous.len() > MAX_BYTES
            || !has_details(&previous)
            || watch::manual_result(&previous, self.levels.last_manual_watch)
        {
            return;
        }
        // Snapshots share the queue until the next receipt. Do not retain
        // arbitrary logs or replay permission actions from an older state.
        let queue = Arc::make_mut(self.earlier_notices.0.get_or_insert_with(Default::default));
        if queue.len() == MAX_PENDING {
            queue.pop_front();
        }
        queue.push_back((previous.into(), at));
    }
}
