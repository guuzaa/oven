//! Archive reads are local, read-only and independent of the agent event stream.
use super::Ui;
use crate::widgets::transcript::Transcript;
use oven_app::{
    SessionState,
    keybindings::Shortcut,
    session::{ArchiveCursor, Session},
};
use oven_errors::{Code, Report};
use tokio::task::JoinHandle;

type Page = (Transcript, Option<ArchiveCursor>);

pub(super) struct Read {
    cursor: ArchiveCursor,
    newer: bool,
    automatic: bool,
    pub task: JoinHandle<Result<Page, Report>>,
}

#[derive(Default)]
pub(super) struct Archive {
    source: Option<(String, u32)>,
    current: Option<ArchiveCursor>,
    earlier: Option<ArchiveCursor>,
    newer: Vec<ArchiveCursor>,
    pub pending: Option<Read>,
    attempted: bool,
}

impl Archive {
    fn source(session: &SessionState) -> Option<(String, u32)> {
        Some((session.id.clone()?, session.archive.as_ref()?.segments))
    }

    fn sync(&mut self, session: &SessionState) -> bool {
        let source = Self::source(session);
        if source.is_some() && source == self.source {
            return true;
        }
        if let Some(read) = self.pending.take() {
            read.task.abort();
        }
        *self = Self {
            source,
            earlier: session.archive.as_ref().map(ArchiveCursor::latest),
            ..Self::default()
        };
        false
    }
}

impl Ui {
    pub(super) fn restore_history(&mut self, keep_position: bool) {
        let state = self.state_rx.borrow();
        let keep_page = self.archive.sync(&state.levels.session);
        self.transcript.restore_context(
            &state.history,
            self.archive.source.is_some(),
            keep_page,
            &self.bindings,
            keep_position,
        );
        self.rewinding = false;
    }

    pub(super) fn archive_action(&mut self, key: Shortcut, click: Option<u16>) -> bool {
        if self.archive.source.is_none() {
            return false;
        }
        match key {
            Shortcut::Summary => self.transcript.toggle_summary(click),
            Shortcut::Earlier | Shortcut::Newer => self.read_archive(key == Shortcut::Newer, false),
            _ => return false,
        }
        true
    }

    pub(super) fn load_visible_archive(&mut self) {
        if !self.archive.attempted && self.transcript.archive_visible() {
            self.read_archive(false, true);
        }
    }

    fn read_archive(&mut self, newer: bool, automatic: bool) {
        let archive = &mut self.archive;
        if archive.pending.is_some() {
            return;
        }
        let Some((id, _)) = &archive.source else {
            return;
        };
        let cursor = if newer {
            archive.newer.last().copied()
        } else {
            archive.earlier
        };
        let Some(cursor) = cursor else { return };
        archive.attempted = true;
        let id = id.clone();
        let area = self.transcript.area;
        let keys = self.bindings.clone();
        let has_newer = if newer {
            archive.newer.len() > 1
        } else {
            archive.current.is_some()
        };
        let task = tokio::task::spawn_blocking(move || {
            let dir = oven_app::dirs::sessions_dir()
                .ok_or_else(|| Report::new(Code::NoStore, "Missing session directory"))?;
            let page = Session::archive_page(&dir, &id, cursor)
                .map_err(|e| oven_app::errors::report(&e, Code::HistoryFailed))?;
            Ok((
                Transcript::archive_page(&page, has_newer, area, &keys),
                page.earlier,
            ))
        });
        archive.pending = Some(Read {
            cursor,
            newer,
            automatic,
            task,
        });
    }

    pub(super) fn finish_archive(
        &mut self,
        result: Result<Result<Page, Report>, tokio::task::JoinError>,
    ) {
        let Some(read) = self.archive.pending.take() else {
            return;
        };
        if self.archive.source != Archive::source(&self.state_rx.borrow().levels.session) {
            return;
        }
        let (page, earlier) = match result
            .map_err(|e| Report::new(Code::HistoryFailed, e.to_string()))
            .and_then(|page| page)
        {
            Ok(page) => page,
            Err(_) => {
                let action = if read.newer {
                    Shortcut::Newer
                } else {
                    Shortcut::Earlier
                };
                let key = self.bindings.primary(action);
                let retry = if key.is_empty() {
                    "Click the page link"
                } else {
                    &key
                };
                self.status
                    .set_reply(format!("Cannot read archived messages · {retry} to retry"));
                return;
            }
        };
        if read.newer {
            self.archive.newer.pop();
        } else if let Some(previous) = self.archive.current {
            self.archive.newer.push(previous);
        }
        self.archive.current = Some(read.cursor);
        self.archive.earlier = earlier;
        self.transcript.replace_archive(page, read.automatic);
        self.transcript.archive_labels(&self.bindings);
    }
}
