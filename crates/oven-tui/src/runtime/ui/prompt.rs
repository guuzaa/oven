use crossterm::event::{KeyEvent, MouseEvent};
use oven_app::{AnswerResponse, ApprovalDecision, LoopLimitDecision, UserRequestId, UserResponse};
use ratatui::Frame;
use ratatui::layout::Rect;

use crate::widgets::choice_popup::{ChoicePopup, ChoicePopupAction};
use crate::widgets::input::AnswerInput;
use crate::widgets::question_prompt::{QuestionPrompt, QuestionPromptAction};

use super::Ui;

pub(super) enum OverlayPrompt {
    Approval {
        request_id: UserRequestId,
        popup: ChoicePopup,
    },
    LoopLimit {
        request_id: UserRequestId,
        popup: ChoicePopup,
    },
    Question {
        request_id: UserRequestId,
        popup: QuestionPrompt,
    },
}

impl OverlayPrompt {
    /// Rows the prompt wants; the question needs the width to wrap into them.
    pub(super) fn height(&self, width: u16) -> u16 {
        match self {
            Self::Approval { popup, .. } | Self::LoopLimit { popup, .. } => popup.height(width),
            Self::Question { popup, .. } => popup.height(width),
        }
    }

    pub(super) fn mouse(&mut self, mouse: MouseEvent) -> bool {
        match self {
            Self::Approval { popup, .. } | Self::LoopLimit { popup, .. } => popup.mouse(mouse),
            Self::Question { popup, .. } => popup.mouse(mouse),
        }
    }

    pub(super) fn draw(&mut self, f: &mut Frame<'_>, area: Rect) {
        match self {
            Self::Approval { popup, .. } | Self::LoopLimit { popup, .. } => popup.draw(f, area),
            Self::Question { popup, .. } => popup.draw(f, area),
        }
    }

    /// Whether the open question expects its answer typed into the input box.
    pub(super) fn awaits_typed_answer(&self) -> bool {
        matches!(self, Self::Question { popup, .. } if popup.awaits_typed_answer())
    }

    pub(super) fn answer_mut(&mut self) -> Option<&mut AnswerInput> {
        match self {
            Self::Question { popup, .. } => popup.answer_mut(),
            _ => None,
        }
    }

    pub(super) fn request_id(&self) -> UserRequestId {
        match self {
            Self::Approval { request_id, .. }
            | Self::LoopLimit { request_id, .. }
            | Self::Question { request_id, .. } => *request_id,
        }
    }

    /// The keys the open prompt answers.
    pub(super) fn hint(&self) -> &'static str {
        match self {
            Self::Approval { popup, .. } | Self::LoopLimit { popup, .. } => popup.hint(),
            Self::Question { .. } => QuestionPrompt::HINT,
        }
    }
}

/// What an open overlay prompt does with a key.
pub(super) enum PromptFlow {
    /// No prompt is open.
    Free,
    /// The prompt kept the key and stays open.
    Kept,
    /// The prompt is finished with: it approved, answered, declined or
    /// cancelled, so it closes.
    Closed,
}

impl Ui {
    /// Gives the open overlay prompt first refusal on `key`.
    ///
    /// The prompt is taken out of `self` so the decision it produces can be
    /// sent with `&mut self`, then put back unless it is finished with.
    pub(super) fn handle_prompt_key(&mut self, key: KeyEvent) -> PromptFlow {
        let Some(mut prompt) = self.prompt.take() else {
            return PromptFlow::Free;
        };
        let flow = match &mut prompt {
            OverlayPrompt::Approval { request_id, popup } => match popup.handle_key(key) {
                ChoicePopupAction::Handled => PromptFlow::Kept,
                ChoicePopupAction::Confirm(row) => {
                    let decision = if row == 0 {
                        ApprovalDecision::Approved
                    } else {
                        ApprovalDecision::Rejected
                    };
                    self.respond(*request_id, UserResponse::Approval(decision));
                    PromptFlow::Closed
                }
                ChoicePopupAction::Cancel => {
                    self.send_cancel();
                    PromptFlow::Closed
                }
            },
            OverlayPrompt::LoopLimit { request_id, popup } => match popup.handle_key(key) {
                ChoicePopupAction::Handled => PromptFlow::Kept,
                ChoicePopupAction::Confirm(row) => {
                    let decision = if row == 0 {
                        LoopLimitDecision::Continue
                    } else {
                        LoopLimitDecision::Exit
                    };
                    self.respond(*request_id, UserResponse::LoopLimit(decision));
                    PromptFlow::Closed
                }
                ChoicePopupAction::Cancel => {
                    self.send_cancel();
                    PromptFlow::Closed
                }
            },
            OverlayPrompt::Question { request_id, popup } => match popup.handle_key(key) {
                QuestionPromptAction::Handled => PromptFlow::Kept,
                QuestionPromptAction::Answered(answer) => {
                    self.respond_question(*request_id, AnswerResponse::Answered { answer });
                    PromptFlow::Closed
                }
                QuestionPromptAction::Declined => {
                    self.respond_question(*request_id, AnswerResponse::Declined);
                    PromptFlow::Closed
                }
                QuestionPromptAction::Cancelled => {
                    self.send_cancel();
                    PromptFlow::Closed
                }
            },
        };
        if matches!(flow, PromptFlow::Kept) {
            self.prompt = Some(prompt);
        }
        flow
    }
}
