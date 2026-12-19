use super::{Frame, Prompt, Row, RowKind, history::HistoryCache, live};
use crate::i18n::Key;
use oven_app::{
    AgentEvent, AppEventKind, AppState, CommandResult, Input, InputId, QueuedInput, TurnEvent,
};
use std::{sync::Arc, time::Instant};

pub struct Projection {
    frame: Frame,
    turn: live::Turn,
    step_usage: Option<oven_llm::Usage>,
    history: HistoryCache,
    // Interrupted deltas belong to this window only, never to persisted history.
    interrupted: Vec<(usize, Arc<Row>)>,
    submitted: Option<(InputId, Arc<Row>)>,
    plugin_notice: Option<Arc<String>>,
}
impl Projection {
    pub fn new(initial: AppState, startup: Option<&str>) -> Self {
        let pending = pending_prompt(&initial);
        let mut history = HistoryCache::default();

        let frame = Frame {
            modes: initial.modes,
            plugin_status: initial.plugin_status,
            plugins: initial.plugins,
            bundled_commands: initial.bundled_commands,
            plugin_review: initial.plugin_review,
            history: history.project(&initial.history),
            levels: initial.levels,
            pending,
            step: None,
            recovering: false,
            response: None,
            live: Default::default(),
            commands_processed: 0,
            awaiting_turn: false,
            error: startup.map(|s| Arc::new(s.to_owned().into())),
            notice: initial
                .plugin_notice
                .as_ref()
                .map(|s| (s.as_ref().clone(), Instant::now())),
        };

        Self {
            frame,
            turn: Default::default(),
            step_usage: None,
            history,
            interrupted: vec![],
            submitted: None,
            plugin_notice: initial.plugin_notice,
        }
    }
    pub fn snapshot(&self) -> Frame {
        let mut frame = self.frame.clone();
        if frame.awaiting_turn
            && let Some((_, row)) = &self.submitted
        {
            Arc::make_mut(&mut frame.history).rows.push(row.clone());
        }
        frame
    }
    pub fn event(&mut self, kind: &AppEventKind) {
        match kind {
            AppEventKind::InputStarted(QueuedInput {
                id,
                input: Input::Slash { name, args },
                ..
            }) => {
                let text = format!("/{name} {args}");
                self.submitted = Some((*id, Arc::new(Row::new(RowKind::User, text.trim_end()))));
            }
            AppEventKind::ImagesRejected { message, .. } | AppEventKind::Error { message } => {
                self.frame.error = Some(Arc::new(message.clone().into()))
            }
            AppEventKind::Notification { text } => {
                self.frame.notice = Some((text.clone(), Instant::now()))
            }
            AppEventKind::Agent(a) if a.agent_id == self.frame.levels.agent_id => match &a.event {
                // Deltas after a gap are only a suffix. Resume at the next
                // known step boundary or rebuild from the settled history.
                AgentEvent::Stream(_) | AgentEvent::Tool(_) | AgentEvent::Usage { .. }
                    if self.frame.recovering => {}
                AgentEvent::TodosChanged { todos } => self.frame.levels.todos.clone_from(todos),
                AgentEvent::Stream(event) => live::stream(&mut self.frame.live, event),
                AgentEvent::Turn(TurnEvent::StepStarted { index, .. }) => {
                    self.frame.recovering = false;
                    live::finish_stream(&mut self.frame.live, None);
                    self.frame.step = Some(*index);
                    self.step_usage = None;
                }
                AgentEvent::Usage { usage } => {
                    self.step_usage = Some(*usage);
                    self.frame.response = Some(super::ResponseMetrics {
                        usage: *usage,
                        provider_ms: 0,
                    });
                }
                AgentEvent::Turn(TurnEvent::StepFinished {
                    stop: oven_app::StepStop::CandidateDiscarded,
                    ..
                }) => {
                    self.frame.live = Default::default();
                    self.frame.response = None;
                    self.step_usage = None;
                }
                AgentEvent::Turn(TurnEvent::StepFinished { provider_ms, .. }) => {
                    self.frame.response =
                        self.step_usage.take().map(|usage| super::ResponseMetrics {
                            usage,
                            provider_ms: *provider_ms,
                        });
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
        self.frame.recovering = true;
        self.frame.live = Default::default();
        self.turn = Default::default();
        self.frame.step = None;
        self.step_usage = None;
        self.frame.response = None;
    }

    pub fn applied(&mut self, result: Result<CommandResult, String>) {
        self.frame.commands_processed += 1;
        self.frame.error = match result {
            Err(error) => Some(Arc::new(error.into())),
            Ok(CommandResult::Refused) => Some(Arc::new(Key::Expired.into())),
            Ok(CommandResult::Submitted(QueuedInput {
                id,
                input: Input::Chat(text),
                ..
            })) => {
                self.submitted = Some((id, Arc::new(Row::new(RowKind::User, text))));
                None
            }
            Ok(CommandResult::Submitted(QueuedInput {
                id,
                input: Input::Images { text, images },
                ..
            })) => {
                self.submitted = Some((id, Arc::new(Row::with_images(text, images))));
                None
            }
            _ => None,
        };
    }
    pub fn reconcile(&mut self, current: &AppState) {
        let frame = &mut self.frame;
        if let Some(text) = &current.plugin_notice
            && !self
                .plugin_notice
                .as_ref()
                .is_some_and(|old| Arc::ptr_eq(old, text))
        {
            frame.notice = Some((text.as_ref().clone(), Instant::now()));
        }
        self.plugin_notice = current.plugin_notice.clone();
        frame.plugin_status = current.plugin_status.clone();
        frame.modes = current.modes.clone();
        frame.plugins = current.plugins.clone();
        frame.bundled_commands = current.bundled_commands.clone();
        frame.plugin_review = current.plugin_review.clone();
        let queued = self
            .submitted
            .as_ref()
            .is_some_and(|(id, _)| current.queued_inputs.iter().any(|input| input.id == *id));
        if current.levels.phase.is_active()
            && !queued
            && let Some((_, row)) = self.submitted.take()
        {
            Arc::make_mut(&mut frame.history).rows.push(row);
        }
        if current.levels.phase.is_idle() {
            frame.recovering = false;
            self.step_usage = None;
            if frame
                .response
                .is_some_and(|r| r.usage != current.levels.last_turn_usage)
                || (frame.levels.session.id.is_some()
                    && frame.levels.session.id != current.levels.session.id)
                || frame.levels.model != current.levels.model
            {
                frame.response = None;
            }
            if current.levels.session.id != frame.levels.session.id
                && frame.levels.session.id.is_some()
            {
                self.interrupted.clear()
            }
            let old = self.history.snapshot();
            let base = self.history.project(&current.history);
            // The scheduler can dequeue before the turn starts (e.g. image import).
            // A fast turn may also settle between two frames.
            if !queued && (frame.error.is_some() || !Arc::ptr_eq(&base, &old)) {
                self.submitted = None;
            }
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
        // The runtime publishes the settled checklist only at turn end.
        // Preserve the driver's live updates across unrelated watch snapshots.
        let mut levels = current.levels.clone();
        if levels.phase.is_active() && !frame.recovering {
            levels.todos = std::mem::take(&mut frame.levels.todos);
        }
        frame.awaiting_turn = self.submitted.is_some();
        frame.levels = levels;
        frame.pending = pending_prompt(current);
    }
}

fn pending_prompt(state: &AppState) -> Option<Prompt> {
    state
        .pending_request
        .as_ref()
        .and_then(|(_, event)| Prompt::from_event(event.clone()))
}
