use crossterm::event::{KeyEvent, MouseEvent};
use oven_app::{AnswerResponse, UserRequestId, UserResponse};
use ratatui::Frame;
use ratatui::layout::Rect;

use crate::widgets::choice_popup::{ChoicePopup, ChoicePopupAction};
use crate::widgets::input::AnswerInput;
use crate::widgets::question_prompt::{QuestionPrompt, QuestionPromptAction};

use super::Ui;

pub(super) enum OverlayPrompt {
    Choice {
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
            Self::Choice { popup, .. } => popup.height(width),
            Self::Question { popup, .. } => popup.height(width),
        }
    }

    pub(super) fn mouse(&mut self, mouse: MouseEvent) -> bool {
        match self {
            Self::Choice { popup, .. } => popup.mouse(mouse),
            Self::Question { popup, .. } => popup.mouse(mouse),
        }
    }

    pub(super) fn draw(&mut self, f: &mut Frame<'_>, area: Rect) {
        match self {
            Self::Choice { popup, .. } => popup.draw(f, area),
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
            Self::Choice { request_id, .. } | Self::Question { request_id, .. } => *request_id,
        }
    }

    /// The keys the open prompt answers.
    pub(super) fn hint(&self) -> &'static str {
        match self {
            Self::Choice { popup, .. } => popup.hint(),
            Self::Question { .. } => QuestionPrompt::HINT,
        }
    }
}

impl Ui {
    /// Give the open prompt first refusal on a key and report whether it was consumed.
    /// Keep the prompt in place until it produces a response or cancellation.
    pub(super) fn handle_prompt_key(&mut self, key: KeyEvent) -> bool {
        let Some(prompt) = &mut self.prompt else {
            return false;
        };
        let request_id = prompt.request_id();
        let response = match prompt {
            OverlayPrompt::Choice { popup, .. } => match popup.handle_key(key) {
                ChoicePopupAction::Handled => return true,
                ChoicePopupAction::Confirm(row) => Some(popup.response(row)),
                ChoicePopupAction::Cancel => None,
            },
            OverlayPrompt::Question { popup, .. } => match popup.handle_key(key) {
                QuestionPromptAction::Handled => return true,
                QuestionPromptAction::Answered(answer) => {
                    Some(UserResponse::Answer(AnswerResponse::Answered { answer }))
                }
                QuestionPromptAction::Declined => {
                    Some(UserResponse::Answer(AnswerResponse::Declined))
                }
                QuestionPromptAction::Cancelled => None,
            },
        };
        self.prompt = None;
        match response {
            Some(response) => self.respond(request_id, response),
            None => self.send_cancel(),
        }
        true
    }
}
