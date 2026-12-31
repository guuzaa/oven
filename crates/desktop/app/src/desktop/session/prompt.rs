use super::{Panel, Session};
use gpui::{App, Window};
use oven_app::{AnswerResponse, AnswerTool, UserResponse};

impl Session {
    pub(in crate::desktop) fn can_respond(&self, cx: &App) -> bool {
        self.panel() == Panel::Session
            && self.pending().is_some()
            && !self.read_only()
            && !self.reconnecting
            && !self.detached()
            && !self.prompt.answer.read(cx).composing()
    }

    fn selected_response(&self) -> Option<&UserResponse> {
        self.pending()?
            .options
            .get(self.prompt.selected?)
            .map(|(_, response)| response)
    }

    // Read the same candidate for the counter, the button and the actual command.
    fn answer_text<'a>(&'a self, cx: &'a App) -> &'a str {
        let text = &self.prompt.answer.read(cx).text;
        if text.is_empty()
            && let Some(UserResponse::Answer(AnswerResponse::Answered { answer })) =
                self.selected_response()
        {
            return answer;
        }
        text.trim()
    }

    pub(in crate::desktop) fn answer_len(&self, cx: &App) -> usize {
        self.answer_text(cx).chars().count()
    }

    pub(in crate::desktop) fn can_submit_answer(&self, cx: &App) -> bool {
        self.can_respond(cx)
            && self.pending().is_some_and(|p| p.free)
            && (1..=AnswerTool::MAX_ANSWER_CHARS).contains(&self.answer_len(cx))
    }

    pub(in crate::desktop) fn pick_option(&mut self, index: usize, w: &mut Window, cx: &mut App) {
        if !self.can_respond(cx) {
            return;
        }
        let Some(p) = self.pending() else { return };
        let Some((_, response)) = p.options.get(index) else {
            return;
        };
        if !p.free {
            self.respond(response.clone());
            return;
        }
        // Replacing a typed answer is an edit, so Undo can restore it.
        if !self.prompt.answer.read(cx).text.is_empty() {
            self.prompt.answer.update(cx, |field, cx| {
                field.replace_bytes(0..field.text.len(), "", w, cx);
            });
        }
        self.prompt.selected = Some(index);
        self.prompt.options.scroll_to_item(index);
        self.prompt.answer.read(cx).focus.clone().focus(w, cx);
    }

    pub(in crate::desktop) fn skip_question(&mut self, cx: &mut App) {
        if self.can_respond(cx) && self.pending().is_some_and(|p| p.free) {
            self.respond(UserResponse::Answer(AnswerResponse::Declined));
        }
    }

    pub(super) fn submit_answer(&mut self, cx: &App) {
        if self.pending().is_some_and(|p| p.free) {
            if self.can_submit_answer(cx) {
                self.respond(UserResponse::Answer(AnswerResponse::Answered {
                    answer: self.answer_text(cx).into(),
                }));
            }
        } else if self.can_respond(cx)
            && let Some(response) = self.selected_response()
        {
            self.respond(response.clone());
        }
    }
}
