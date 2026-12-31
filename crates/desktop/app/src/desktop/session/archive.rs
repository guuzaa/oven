//! The model and command indices refer only to the active context. The
//! visible prefix is one read-only disk page, independently replaceable.
use super::Session;
use crate::desktop::{Desktop, Key, LocalSessionId};
use crate::i18n::error::diagnostic;
use crate::model::{Frame, History};
use gpui::{App, Context, ListOffset, px};
use oven_app::session::{ArchiveCursor, Session as SavedSession};
use std::sync::Arc;

#[derive(Default)]
pub(in crate::desktop) struct ArchiveView {
    active: Option<Arc<History>>,
    page: Option<History>,
    current: Option<ArchiveCursor>,
    earlier: Option<ArchiveCursor>,
    newer: Vec<ArchiveCursor>,
    pub loading: bool,
    pub attempted: bool,
    pub expanded: Option<usize>,
}

impl ArchiveView {
    pub fn attach(&mut self, frame: &mut Frame, old: &Frame) {
        let session = &frame.levels.session;
        if session.id != old.levels.session.id || session.archive != old.levels.session.archive {
            *self = Self::default();
        }
        let Some(page) = &self.page else { return };
        if self
            .active
            .as_ref()
            .is_some_and(|h| Arc::ptr_eq(h, &frame.history))
        {
            frame.history = old.history.clone();
        } else {
            self.active = Some(frame.history.clone());
            frame.history = frame.history.with_archive(page);
        }
    }

    pub fn has_newer(&self) -> bool {
        !self.newer.is_empty()
    }
    pub fn has_earlier(&self) -> bool {
        self.current.is_none() || self.earlier.is_some()
    }

    fn cursor(&self, frame: &Frame, newer: bool) -> Option<ArchiveCursor> {
        if newer {
            return self.newer.last().copied();
        }
        if self.current.is_some() {
            return self.earlier;
        }
        frame
            .levels
            .session
            .archive
            .as_ref()
            .map(ArchiveCursor::latest)
    }
}

impl Session {
    fn install_archive(&mut self, page: History, cx: &mut App) {
        let mut next = self.frame.clone();
        let active = self
            .archive
            .active
            .get_or_insert_with(|| next.history.clone());
        let old_prefix = next.history.blocks.len() - active.blocks.len();
        next.history = active.with_archive(&page);
        if let Some(edit) = self.composer.edit.as_mut()
            && edit.history.same_generation(active)
        {
            edit.index = edit.index - old_prefix + page.blocks.len();
            edit.history = next.history.clone();
        }
        self.archive.page = Some(page);
        self.archive.expanded = None;
        self.reading.clear_selection();
        self.refresh_transcript(&next, cx);
        self.frame = next;
    }

    pub(in crate::desktop) fn toggle_summary(&mut self, raw: usize, item: usize, cx: &mut App) {
        self.archive.expanded = (self.archive.expanded != Some(raw)).then_some(raw);
        self.list.pause_following_tail();
        self.list.remeasure_items(0..self.list.item_count());
        self.activity.revision += 1;
        self.transcript
            .update(cx, |t, cx| t.refresh_from(item, &self.list, cx));
    }
}

impl Desktop {
    pub(in crate::desktop) fn read_archive(
        &mut self,
        id: LocalSessionId,
        newer: bool,
        automatic: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.sessions.get_mut(&id) else {
            return;
        };
        if session.archive.loading || automatic && session.archive.attempted {
            return;
        }
        let Some(cursor) = session.archive.cursor(&session.frame, newer) else {
            return;
        };
        let Some(key) = session.saved_id().map(str::to_owned) else {
            return;
        };
        let Some(dir) = oven_app::dirs::sessions_dir() else {
            return;
        };
        session.archive.loading = true;
        session.archive.attempted = true;
        session.activity.revision += 1;
        let source = key.clone();
        let job = cx.background_executor().spawn(async move {
            let page = SavedSession::archive_page(&dir, &source, cursor)?;
            Ok::<_, oven_app::session::SessionError>((History::archived(&page), page.earlier))
        });
        Self::on_task(job, cx, move |app, result, cx| {
            let Some(session) = app.sessions.get_mut(&id) else {
                return;
            };
            if session.saved_id() != Some(&key)
                || session.archive.cursor(&session.frame, newer) != Some(cursor)
            {
                return;
            }
            session.archive.loading = false;
            session.activity.revision += 1;
            let (page, earlier) = match result {
                Ok(page) => page,
                Err(error) => {
                    if app.active == Some(id) {
                        app.error = Some(diagnostic(Key::ArchiveFailed, error.to_string()).into());
                    }
                    return;
                }
            };
            if newer {
                session.archive.newer.pop();
            } else if let Some(old) = session.archive.current {
                session.archive.newer.push(old);
            }
            session.archive.current = Some(cursor);
            session.archive.earlier = earlier;
            let anchor = (automatic && !session.list.is_following_tail())
                .then(|| session.list.logical_scroll_top());
            let prefix = page.blocks.len();
            session.install_archive(page, cx);
            if let Some(mut top) = anchor {
                top.item_ix += session.activity.items_before(prefix);
                session.list.scroll_to(top);
            } else if !automatic {
                session.list.scroll_to(ListOffset {
                    item_ix: 0,
                    offset_in_item: px(0.),
                });
            }
            app.trim_sessions(cx);
        });
        cx.notify();
    }
}
