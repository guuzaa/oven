use super::{
    Block, BlockKind, Frame, History, Outbox, Prompt, ResponseMetrics, ReturnedDraft,
    history::HistoryCache, live,
};
use crate::i18n::{
    Key,
    error::{caption, describe, diagnostic, request},
};
use oven_app::{
    AgentEvent, AppError, AppEventKind, AppState, CommandResult, Input, InputId, QueuedInput,
    TurnEvent,
};
use oven_client::TurnEnd;
use std::{collections::BTreeSet, num::NonZeroU64, sync::Arc, time::Instant};

fn with_interruptions(base: &History, interrupted: &[(usize, Arc<Block>)]) -> Arc<History> {
    let mut history = base.clone();
    for (at, row) in interrupted.iter().rev() {
        if *at <= history.blocks.len() {
            if let Some(last) = at.checked_sub(1).and_then(|i| history.blocks.get_mut(i))
                && last.kind == BlockKind::Stopped
                && last.workspace.is_some()
                && last.body.is_empty()
            {
                Arc::make_mut(last).body = row.body.clone();
            } else {
                history.blocks.insert(*at, row.clone());
            }
        }
    }
    Arc::new(history)
}

// Local partial replies are anchored between saved blocks. An edit or rewind
// replaces the suffix, even when the new turn has exactly the same length.
fn unchanged_prefix(old: &History, new: &History) -> usize {
    old.blocks
        .iter()
        .zip(&new.blocks)
        .take_while(|(a, b)| {
            Arc::ptr_eq(a, b)
                || (a.message_index == b.message_index
                    && a.timestamp_ms == b.timestamp_ms
                    && a.kind == b.kind
                    && a.body == b.body
                    && a.images
                        .iter()
                        .map(|image| &image.id)
                        .eq(b.images.iter().map(|image| &image.id)))
        })
        .count()
}

pub struct Projection {
    frame: Frame,
    turn: live::Turn,
    step_usage: Option<ResponseMetrics>,
    history: HistoryCache,
    // Interrupted deltas belong to this window only, never to persisted history.
    interrupted: Vec<(usize, Arc<Block>)>,
    submitted: Option<(InputId, Arc<Block>)>,
    // Events and command replies can arrive before the queue snapshot catches up.
    retired: BTreeSet<InputId>,
    first_request: Option<u64>,
    plugin_notice: Option<Arc<String>>,
}
fn change_source(state: &AppState) -> Option<oven_app::session::changes::Source> {
    let id = state.levels.session.id.as_deref()?;
    oven_app::session::changes::Source::session(&oven_app::dirs::sessions_dir()?, id)
}

impl Projection {
    pub fn new(initial: AppState, startup: Option<&str>) -> Self {
        let pending = pending_prompt(&initial);
        let mut history = HistoryCache::default();

        let base = history.project(
            &initial.history,
            &initial.deferred_history,
            initial.levels.session.archive.is_some(),
            &initial.turn_changes,
            change_source(&initial).as_ref(),
        );
        let frame = Frame {
            modes: initial.primary_modes(),
            plugin_status: initial.plugin_status,
            plugin_progress: initial.plugin_progress,
            plugins: initial.plugins,
            bundled_commands: initial.bundled_commands,
            plugin_review: initial.plugin_review,
            history: base,
            queued_inputs: initial.queued_inputs,
            outbox: Outbox::default(),
            levels: initial.levels,
            pending,
            recovering: false,
            response: None,
            live: Default::default(),
            trace: Default::default(),
            commands_processed: 0,
            failed_submissions: Default::default(),
            awaiting_turn: false,
            end: None,
            error: startup.map(|s| Arc::new(diagnostic(Key::SessionElsewhere, s))),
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
            retired: Default::default(),
            first_request: None,
            plugin_notice: initial.plugin_notice,
        }
    }
    pub fn resume(&mut self, app: &oven_app::App) {
        let processed = self.frame.commands_processed;
        *self = Self::new(app.state(), app.startup_notice());
        self.frame.commands_processed = processed;
    }
    pub fn snapshot(&self) -> Frame {
        let mut frame = self.frame.clone();
        if frame.awaiting_turn
            && let Some((id, row)) = &self.submitted
        {
            frame.outbox.echo = Some(*id);
            Arc::make_mut(&mut frame.history).blocks.push(row.clone());
        }
        frame
    }
    pub fn open_failed(&mut self, error: impl Into<anyhow::Error>) {
        self.frame.error = Some(Arc::new(describe(Key::SessionOpenFailed, error)));
    }
    pub fn event(&mut self, kind: &AppEventKind) {
        if let AppEventKind::Agent(event) = kind {
            self.frame.trace.push(event, self.frame.levels.agent_id);
        }
        match kind {
            AppEventKind::HistoryChanged {
                reason: oven_app::HistoryChangeReason::External,
            } => {
                self.frame.live.clear();
                self.submitted = None;
                self.first_request = None;
                self.frame.awaiting_turn = false;
                self.turn = Default::default();
            }
            AppEventKind::InputStarted(queued) => {
                // Deferred inputs are echoed only when the scheduler starts them.
                // The watch channel can skip the idle frame between two turns.
                self.frame.live.clear();
                self.turn = Default::default();
                self.retired.insert(queued.id);
                self.first_request = self.frame.outbox.started(queued.id);
                self.start_input(queued.clone());
            }
            AppEventKind::ImagesRejected { report, .. } => {
                self.frame.error = Some(Arc::new(caption(report.clone(), Key::AttachmentFailed)))
            }
            AppEventKind::Error(report) => {
                self.frame.error = Some(Arc::new(caption(report.clone(), Key::RequestFailed)))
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
                AgentEvent::Stream(event) => self.turn.stream(&mut self.frame.live, a.at, event),
                AgentEvent::Turn(TurnEvent::NoticeAppended { text }) => {
                    if let Some(row) = Block::watch_notice(text) {
                        live::finish_stream(&mut self.frame.live, None);
                        self.frame.live.push(row.at(a.at));
                    }
                }
                AgentEvent::Turn(TurnEvent::UserAppended { id, text }) => {
                    let mut row = Block::new(BlockKind::User, text);
                    row.local_command = id
                        .and_then(|id| {
                            self.retired.insert(id);
                            self.frame.outbox.started(id)
                        })
                        .and_then(NonZeroU64::new);
                    live::finish_stream(&mut self.frame.live, None);
                    self.frame.live.push(row.at(a.at));
                }
                AgentEvent::Turn(TurnEvent::StepStarted { model, .. }) => {
                    self.frame.recovering = false;
                    live::finish_stream(&mut self.frame.live, None);
                    self.turn.model = model.as_deref().map(Arc::from);
                    self.step_usage = None;
                }
                AgentEvent::Usage { usage, breakdown } => {
                    self.step_usage = Some(ResponseMetrics {
                        usage: *usage,
                        breakdown: *breakdown,
                        provider_ms: 0,
                    });
                    self.frame.response = self.step_usage;
                }
                AgentEvent::Turn(TurnEvent::StepFinished {
                    stop: oven_app::StepStop::CandidateDiscarded,
                    ..
                }) => {
                    self.first_request = None;
                    self.frame.live = Default::default();
                    self.frame.response = None;
                    self.step_usage = None;
                }
                AgentEvent::Turn(TurnEvent::StepFinished { provider_ms, .. }) => {
                    self.first_request = None;
                    self.frame.response = self.step_usage.take().map(|metrics| ResponseMetrics {
                        provider_ms: *provider_ms,
                        ..metrics
                    });
                }
                AgentEvent::Turn(TurnEvent::StepRejected { .. }) => self.first_request = None,
                AgentEvent::Turn(TurnEvent::Failed { error, .. }) => {
                    if let Some(command) = self.first_request.take() {
                        Arc::make_mut(&mut self.frame.failed_submissions).push(command);
                    }
                    self.turn.end = Some(TurnEnd::Failed(a.turn_id));
                    self.frame.error = Some(Arc::new(request(error.code, &error.to_string())))
                }
                AgentEvent::Turn(TurnEvent::Completed { .. } | TurnEvent::Cancelled { .. }) => {
                    self.first_request = None;
                    self.turn.end = TurnEnd::from_event(a);
                }
                AgentEvent::Tool(event) => {
                    self.first_request = None;
                    self.turn.tool(&mut self.frame.live, a.at, event);
                }
                _ => {}
            },
            _ => {}
        }
    }
    pub fn disconnected(&mut self, current: &AppState) {
        let mut state = current.clone();
        if let Some(id) = state.levels.phase.turn_id() {
            self.turn.end.get_or_insert(TurnEnd::Failed(id));
        }
        state.levels.phase = oven_app::AppPhase::Idle;
        state.levels.session.read_only = true;
        state.pending_request = None;
        state.queued_inputs = Default::default();
        self.submitted = None;
        self.frame
            .error
            .get_or_insert_with(|| Arc::new(Key::Closed.into()));
        self.reconcile(&state);
    }

    pub fn lagged(&mut self) {
        self.first_request = None;
        self.frame.trace = Default::default();
        self.frame.recovering = true;
        self.frame.live = Default::default();
        self.turn = Default::default();
        self.step_usage = None;
        self.frame.response = None;
    }

    fn start_input(&mut self, queued: QueuedInput) {
        let mut row = match queued.input {
            Input::Chat(text) => Block::new(BlockKind::User, text),
            Input::Edit { text, images, .. } => {
                Block::with_images(text, images.unwrap_or_default())
            }
            Input::Images { text, images } => Block::with_images(text, images),
            Input::Slash { name, args } => {
                Block::new(BlockKind::User, format!("/{name} {args}").trim_end())
            }
            _ => return,
        };
        row.local_command = self.first_request.and_then(NonZeroU64::new);
        // Local submissions do not carry an agent event timestamp.
        let now = chrono::Utc::now()
            .timestamp_millis()
            .try_into()
            .unwrap_or_default();
        self.submitted = Some((queued.id, row.at(now)));
    }

    pub(crate) fn withdrawable(&self, state: &AppState) -> BTreeSet<InputId> {
        let mut ids = self.frame.outbox.withdrawable(&state.queued_inputs);
        ids.retain(|id| !self.retired.contains(id));
        ids
    }

    pub(crate) fn withdrawn(&mut self, id: InputId, input: Input) {
        self.retired.insert(id);
        let command = if self
            .submitted
            .take_if(|(pending, _)| *pending == id)
            .is_some()
        {
            self.first_request.take()
        } else {
            self.frame.outbox.started(id)
        };
        let draft = command.map_or(ReturnedDraft::Inherited(input), ReturnedDraft::Local);
        self.frame
            .outbox
            .return_draft(self.frame.commands_processed + 1, draft);
    }

    pub(crate) fn scheduled(&mut self, result: Result<CommandResult, AppError>) {
        if matches!(result, Err(_) | Ok(CommandResult::Refused)) {
            let n = self.frame.commands_processed + 1;
            self.frame.outbox.return_draft(n, ReturnedDraft::Local(n));
        }
        self.applied(result);
    }

    pub fn applied(&mut self, result: Result<CommandResult, AppError>) {
        self.frame.commands_processed += 1;
        if !self.frame.failed_submissions.is_empty()
            && self.frame.levels.phase.is_idle()
            && !self.frame.awaiting_turn
            && self.frame.queued_inputs.is_empty()
        {
            self.frame.failed_submissions = Default::default();
        }
        self.frame.error = match result {
            Err(error) => Some(Arc::new(describe(Key::RequestFailed, error))),
            Ok(CommandResult::Refused) => Some(Arc::new(Key::Expired.into())),
            Ok(CommandResult::Accepted(id)) => {
                Arc::make_mut(&mut self.frame.outbox.scheduled)
                    .insert(id, self.frame.commands_processed);
                None
            }
            Ok(CommandResult::Submitted(queued))
                if matches!(
                    &queued.input,
                    Input::Edit { .. } | Input::Chat(_) | Input::Images { .. }
                ) =>
            {
                self.first_request = Some(self.frame.commands_processed);
                self.start_input(queued);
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
        frame.plugin_progress = current.plugin_progress.clone();
        frame.modes = current.primary_modes();
        frame.plugins = current.plugins.clone();
        frame.bundled_commands = current.bundled_commands.clone();
        frame.plugin_review = current.plugin_review.clone();
        self.retired
            .retain(|id| current.queued_inputs.iter().any(|q| q.id == *id));
        if self.retired.is_empty() {
            frame.queued_inputs = current.queued_inputs.clone();
        } else {
            frame.queued_inputs = Arc::new(
                current
                    .queued_inputs
                    .iter()
                    .filter(|q| !self.retired.contains(&q.id))
                    .cloned()
                    .collect(),
            );
        }
        let queued = self
            .submitted
            .as_ref()
            .is_some_and(|(id, _)| frame.queued_inputs.iter().any(|input| input.id == *id));
        let compacted = frame.levels.session.archive != current.levels.session.archive;
        let idle = current.levels.phase.is_idle();
        // During preflight the pending draft is still echoed by snapshot().
        // Keep it separate until the summary has replaced the old context.
        let starting = current.levels.phase.is_active()
            && !matches!(
                current.levels.phase,
                oven_app::AppPhase::Preparing | oven_app::AppPhase::Compacting { .. }
            )
            && !queued
            && self.submitted.is_some();
        if idle {
            if self.submitted.is_none()
                && frame.queued_inputs.is_empty()
                && !frame.outbox.scheduled.is_empty()
            {
                frame.outbox.scheduled = Default::default();
            }
            if let Some(end) = self.turn.end {
                frame.end = Some(end);
            }
            frame.recovering = false;
            self.step_usage = None;
            if frame.response.is_some_and(|r| {
                r.usage != current.levels.last_turn_usage
                    || r.breakdown != current.levels.context_breakdown
            }) || (frame.levels.session.id.is_some()
                && frame.levels.session.id != current.levels.session.id)
                || frame.levels.model != current.levels.model
            {
                frame.response = None;
            }
        }
        self.history.refresh_deferred(current, &mut frame.history);
        // A deferred prompt may already be running when the previous turn's
        // committed history arrives. Insert it after that history, once.
        if idle || starting || compacted {
            if compacted
                || current.levels.session.id != frame.levels.session.id
                    && frame.levels.session.id.is_some()
            {
                self.interrupted.clear()
            }
            let old = self.history.snapshot();
            let base = self.history.project(
                &current.history,
                &current.deferred_history,
                current.levels.session.archive.is_some(),
                &current.turn_changes,
                change_source(current).as_ref(),
            );
            if !self.interrupted.is_empty() && !Arc::ptr_eq(&old, &base) {
                let prefix = unchanged_prefix(&old, &base);
                self.interrupted.retain(|(at, _)| *at <= prefix);
            }
            // The scheduler can dequeue before the turn starts (e.g. image import).
            // A fast turn may also settle between two frames.
            if idle && !queued && (frame.error.is_some() || !Arc::ptr_eq(&base, &old)) {
                self.submitted = None;
            }
            let cancelled = idle && matches!(self.turn.end, Some(TurnEnd::Cancelled(_)));
            if cancelled
                && let Some(last) = frame.live.last()
                && last.kind == BlockKind::Assistant
                && last.running
            {
                self.interrupted.push((
                    base.blocks.len(),
                    Arc::new(Block {
                        timestamp_ms: last.timestamp_ms,
                        model: last.model.clone(),
                        ..Block::new(BlockKind::Stopped, &last.body)
                    }),
                ));
            }
            if self.interrupted.is_empty() {
                frame.history = base;
            } else if frame.levels.phase.is_active() || cancelled || !Arc::ptr_eq(&old, &base) {
                frame.history = with_interruptions(&base, &self.interrupted);
            }
        }
        if starting && let Some((_, row)) = self.submitted.take() {
            Arc::make_mut(&mut frame.history).blocks.push(row);
        }
        if idle
            || frame.levels.session.id != current.levels.session.id
                && frame.levels.session.id.is_some()
        {
            frame.trace = Default::default();
        }
        if idle {
            self.turn = Default::default();
            frame.live = Default::default();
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
        let approval = match &current.pending_request {
            Some((_, AgentEvent::Tool(oven_app::ToolEvent::ApprovalRequested { call_id, .. }))) => {
                Some(*call_id)
            }
            _ => None,
        };
        self.turn.sync_approval(&mut frame.live, approval);
    }
}

fn pending_prompt(state: &AppState) -> Option<Prompt> {
    state
        .pending_request
        .as_ref()
        .and_then(|(_, event)| Prompt::from_event(event.clone()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn retry_replaces_stopped_turn_but_preserves_earlier_turns() {
        use super::{Block, BlockKind, History, unchanged_prefix};
        use std::sync::Arc;
        let mut before = History::default();
        before.blocks = vec![
            Arc::new(Block::new(BlockKind::User, "first")),
            Arc::new(Block::new(BlockKind::User, "retry")),
        ];
        let mut after = before.clone();
        after
            .blocks
            .push(Arc::new(Block::new(BlockKind::Tool("echo".into()), "ok")));
        assert_eq!(unchanged_prefix(&before, &after), 2);
        Arc::make_mut(&mut after.blocks[1]).timestamp_ms = Some(123);
        assert_eq!(unchanged_prefix(&before, &after), 1);
        after.blocks[1] = Arc::new(Block::new(BlockKind::User, "edited"));
        assert_eq!(unchanged_prefix(&before, &after), 1);
    }

    use super::{Key, request};
    use crate::i18n::Caption;
    use oven_app::AgentError;
    use oven_llm::ProviderError;

    #[test]
    fn authentication_toast_omits_response_body() {
        let error = AgentError::from(ProviderError::Auth("sensitive response".into()));
        assert_eq!(
            request(error.code, &error.to_string()),
            Caption::Local(Key::CredentialRejected)
        );
        assert_eq!(
            request(oven_errors::Code::Unknown, "request timeout"),
            Caption::Local(Key::RequestFailed)
        );
    }
}
