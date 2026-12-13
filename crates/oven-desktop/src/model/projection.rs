use super::{Frame, History, Prompt, Row, RowKind, history::HistoryCache, live};
use crate::i18n::Key;
use oven_app::{AgentEvent, AppEventKind, AppState, CommandResult, Input, TurnEvent};
use std::{sync::Arc, time::Instant};

pub struct Projection {
    frame: Frame,
    turn: live::Turn,
    history: HistoryCache,
    // Interrupted deltas belong to this window only, never to persisted history.
    interrupted: Vec<(usize, Arc<Row>)>,
    submitted: Option<String>,
}
impl Projection {
    pub fn new(initial: AppState, pending: Option<Prompt>, startup: Option<&str>) -> Self {
        let mut history = HistoryCache::default();

        let frame = Frame {
            history: history.project(&initial.history, &initial.history_thinking_ms),
            levels: initial.levels,
            pending,
            step: None,
            live: Default::default(),
            commands_processed: 0,
            error: startup.map(|s| Arc::new(s.to_owned().into())),
            notice: None,
        };

        Self {
            frame,
            turn: Default::default(),
            history,
            interrupted: vec![],
            submitted: None,
        }
    }
    pub fn snapshot(&self) -> Frame {
        self.frame.clone()
    }
    pub fn event(&mut self, kind: &AppEventKind) {
        match kind {
            AppEventKind::Error { message } => {
                self.frame.error = Some(Arc::new(message.clone().into()))
            }
            AppEventKind::Notification { text } => {
                self.frame.notice = Some((text.clone(), Instant::now()))
            }
            AppEventKind::Agent(a) if a.agent_id == self.frame.levels.agent_id => match &a.event {
                AgentEvent::Stream(event) => live::stream(&mut self.frame.live, event),
                AgentEvent::Turn(TurnEvent::StepStarted { index }) => {
                    live::finish_stream(&mut self.frame.live, None);
                    self.frame.step = Some(*index);
                }
                AgentEvent::Turn(TurnEvent::Cancelled { .. }) => self.turn.cancelled = true,
                AgentEvent::Turn(TurnEvent::Failed { error, .. }) => {
                    self.frame.error = Some(Arc::new(error.to_string().into()))
                }
                AgentEvent::Tool(event) => self.turn.tool(&mut self.frame.live, event),
                _ => {}
            },
            _ => {}
        }
    }
    pub fn lagged(&mut self) {
        self.frame.live = Default::default();
        self.turn = Default::default();
        self.frame.step = None;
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
            let base = self
                .history
                .project(&current.history, &current.history_thinking_ms);
            let cancelled = self.turn.cancelled;
            if cancelled
                && let Some(last) = frame.live.last()
                && last.kind == RowKind::Assistant
                && last.running
            {
                self.interrupted.push((
                    base.rows.len(),
                    Arc::new(Row::new(RowKind::Stopped, &last.body)),
                ));
            }
            self.turn = Default::default();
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
            frame.step = None;
        }
        frame.levels = current.levels.clone();
        frame.pending = pending;
    }
}
