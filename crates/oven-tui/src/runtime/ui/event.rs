use std::sync::Arc;

use oven_app::{
    AgentEvent, AgentId, AppEvent, AppEventKind, Input, StreamEvent, SubagentEvent, ToolEvent,
    TurnEvent, TurnId,
};

use crate::widgets::choice_popup::ChoicePopup;
use crate::widgets::input::display_user_input;
use crate::widgets::question_prompt::QuestionPrompt;

use super::Ui;
use super::prompt::OverlayPrompt;

impl Ui {
    /// The backend went away mid-turn: close the response so an unfinished
    /// answer is settled before the next prompt archives the pinned one.
    pub(super) fn disconnected(&mut self) {
        self.transcript.finish_response();
        self.state.busy = false;
        self.state.agents = 0;
    }

    /// Thinking deltas trigger layout immediately. Combine adjacent fragments
    /// only in this view, preserving the bus and trace event boundaries.
    pub(super) fn apply_batch(&mut self, events: &[Arc<AppEvent>]) {
        for group in events.chunk_by(|a, b| {
            matches!((thinking(a), thinking(b)), (Some((id, _)), Some((next, _))) if id == next)
        }) {
            if group.len() == 1 {
                self.apply_event(&group[0]);
                continue;
            }
            let mut combined = (*group[0]).clone();
            if let AppEventKind::Agent(env) = &mut combined.kind
                && let AgentEvent::Stream(StreamEvent::ThinkingDelta {text}) = &mut env.event
            {
                for next in &group[1..] {
                    text.push_str(thinking(next).unwrap().1);
                }
            }
            self.apply_event(&combined);
        }
    }

    pub(super) fn show_request(&mut self, event: &AgentEvent) {
        match event {
            AgentEvent::Turn(TurnEvent::LoopLimitReached {
                request_id,
                max_iters,
            }) => {
                self.prompt = Some(OverlayPrompt::LoopLimit {
                    request_id: *request_id,
                    popup: ChoicePopup::loop_limit(*max_iters),
                });
            }
            AgentEvent::Tool(ToolEvent::ApprovalRequested {
                request_id,
                name,
                spec,
                view,
                ..
            }) => {
                self.prompt = Some(OverlayPrompt::Approval {
                    request_id: *request_id,
                    popup: match spec {
                        Some(spec) => ChoicePopup::scoped(
                            name,
                            &format!(
                                "{:?} · {}\n{}\n{}",
                                spec.principal,
                                spec.scope.warning(),
                                view.summary,
                                view.detail.as_deref().unwrap_or("")
                            ),
                            spec.scope.clone(),
                        ),
                        None => ChoicePopup::approval(name, &view.summary),
                    },
                });
            }
            AgentEvent::Tool(ToolEvent::QuestionAsked {
                request_id,
                question,
            }) => {
                self.prompt = Some(OverlayPrompt::Question {
                    request_id: *request_id,
                    popup: QuestionPrompt::new(question.question.clone(), question.options.clone()),
                });
            }
            _ => {}
        }
    }

    pub(super) fn apply_event(&mut self, ev: &AppEvent) {
        match &ev.kind {
            AppEventKind::InputStarted(queued) => match &queued.input {
                Input::Slash { name, args } => self
                    .transcript
                    .start_user_turn(&display_user_input(format!("/{name} {args}").trim_end())),
                input => self.push_submitted(input),
            },
            AppEventKind::Exited => self.quit = true,
            AppEventKind::Subagent(SubagentEvent::Focus { id }) => self.views.focus(*id),
            // A subagent's turn is not the driver's: its events feed its own
            // transcript and nothing else. Only the notification that it
            // finished reaches the composer and the status bar.
            AppEventKind::Agent(env) if env.agent_id != self.views.main_id() => {
                self.views.transcript(env.agent_id).on_event(ev);
                return;
            }
            AppEventKind::Agent(env) => {
                if matches!(env.event, AgentEvent::Turn(TurnEvent::Started)) {
                    self.awaiting_turn = false;
                }
                self.show_request(&env.event);
            }
            AppEventKind::RequestResolved { request_id } => {
                if self
                    .prompt
                    .as_ref()
                    .is_some_and(|prompt| prompt.request_id() == *request_id)
                {
                    self.prompt = None;
                }
            }
            AppEventKind::ImagesRejected { text, images, .. } => {
                self.awaiting_turn = false;
                self.reload_history();
                if self.input.is_blank() && self.importing.is_none() {
                    self.input.set_image_draft(text, images.clone());
                }
            }
            AppEventKind::HistoryChanged { reason } => {
                // A preflight summary replaces only the committed turns. The
                // accepted input was already echoed before the agent started.
                let pending = self.awaiting_turn
                    && *reason == oven_app::HistoryChangeReason::Compacted
                    && self.state_rx.borrow().history.len() == 1;
                let prompt = pending.then(|| self.transcript.rewind_text()).flatten();
                self.reload_history();
                if let Some(prompt) = prompt {
                    self.transcript.start_user_turn(&prompt);
                }
                self.awaiting_turn = false;
            }
            AppEventKind::Error(_) => self.awaiting_turn = false,
            AppEventKind::Shell(_)
            | AppEventKind::Compaction(_)
            | AppEventKind::Plugin { .. }
            | AppEventKind::Notification { .. } => {}
        }
        self.transcript.on_event(ev);
        self.status.on_event(ev);
        self.todos.on_event(ev);
    }

    /// A submitted turn enters the transcript before response events, so its
    /// prompt and response always share one scroll coordinate system.
    pub(super) fn push_submitted(&mut self, input: &Input) {
        self.awaiting_turn = matches!(input, Input::Chat(_) | Input::Images { .. });
        match input {
            Input::Images { text, images } => self
                .transcript
                .start_user_turn(&crate::widgets::input::image_prompt(text, images)),
            Input::Chat(text) | Input::Edit { text, .. } => {
                self.transcript.start_user_turn(&display_user_input(text))
            }
            Input::Shell(command) if !command.is_empty() => {
                self.transcript.start_shell_turn(command);
            }
            Input::Shell(_) | Input::Slash { .. } | Input::Rewind => {}
        }
    }
}

fn thinking(event: &AppEvent) -> Option<((AgentId, TurnId), &str)> {
    let AppEventKind::Agent(env) = &event.kind else {
        return None;
    };
    let AgentEvent::Stream(StreamEvent::ThinkingDelta { text }) = &env.event else {
        return None;
    };
    Some(((env.agent_id, env.turn_id), text))
}
