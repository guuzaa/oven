use super::{Frame, History, Prompt, Row, RowKind, history::HistoryCache};
use crate::i18n::Key;
use oven_app::{AppEventKind, AppState, CommandResult, Input};
use std::sync::Arc;

pub struct Projection {
    frame: Frame,
    history: HistoryCache,
    // Interrupted deltas belong to this window only, never to persisted history.
    interrupted: Vec<(usize, Arc<Row>)>,
    submitted: Option<String>,
}
impl Projection {
    pub fn new(initial: AppState, pending: Option<Prompt>, startup: Option<&str>) -> Self {
        let mut history = HistoryCache::default();

        let frame = Frame {
            history: history.project(&initial.history),
            levels: initial.levels,
            pending,
            cancelled: false,
            live: Default::default(),
            activity: Default::default(),
            progress: Key::Running.into(),
            commands_processed: 0,
            error: startup.map(|s| Arc::new(s.to_owned().into())),
            notice: None,
        };

        Self {
            frame,
            history,
            interrupted: vec![],
            submitted: None,
        }
    }
    pub fn snapshot(&self) -> Frame {
        self.frame.clone()
    }
    pub fn event(&mut self, event: &AppEventKind) {
        self.frame.event(event);
    }
    pub fn lagged(&mut self) {
        self.frame.live = Default::default();
        self.frame.activity = Default::default();
    }

    pub fn applied(&mut self, result: Result<CommandResult, String>) {
        self.frame.commands_processed += 1;
        self.frame.error = match result {
            Err(error) => Some(Arc::new(error.into())),
            Ok(CommandResult::Refused) => Some(Arc::new(Key::Expired.into())),
            Ok(CommandResult::Submitted(Input::Chat(text))) => {
                self.submitted = Some(text);
                None
            }
            _ => None,
        };
    }
    pub fn reconcile(&mut self, current: &AppState, pending: Option<Prompt>) {
        let frame = &mut self.frame;
        if current.levels.phase.is_active()
            && let Some(text) = self.submitted.take()
        {
            let mut rows = frame.history.rows.clone();
            rows.push(Arc::new(Row::new(RowKind::User, text)));
            frame.history = Arc::new(History {
                rows,
                files: frame.history.files.clone(),
            });
        }
        if current.levels.phase.is_idle() {
            self.submitted = None;
            if current.levels.session.id != frame.levels.session.id
                && frame.levels.session.id.is_some()
            {
                self.interrupted.clear()
            }
            let old = self.history.snapshot();
            let base = self.history.project(&current.history);
            let cancelled = frame.cancelled;
            if frame.cancelled && !frame.live.is_empty() {
                let row = Row::new(
                    RowKind::Stopped,
                    Arc::unwrap_or_clone(std::mem::take(&mut frame.live)),
                );
                self.interrupted.push((base.rows.len(), Arc::new(row)));
            }
            frame.cancelled = false;
            if self.interrupted.is_empty() {
                frame.history = base;
            } else if frame.levels.phase.is_active() || cancelled || !Arc::ptr_eq(&old, &base) {
                let mut history = (*base).clone();
                for (at, row) in self.interrupted.iter().rev() {
                    if *at <= history.rows.len() {
                        history.rows.insert(*at, row.clone());
                    }
                }
                frame.history = Arc::new(history);
            }
            frame.live = Default::default();
            frame.activity = Default::default();
            frame.progress = Key::Running.into();
        }
        frame.levels = current.levels.clone();
        frame.pending = pending;
    }
}
