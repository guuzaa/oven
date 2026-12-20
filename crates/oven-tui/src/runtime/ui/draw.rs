use ratatui::Frame;
use ratatui::text::Line;

use crate::core::hint::{self, Prompt};
use crate::core::{layout, theme};
use crate::widgets::input::{InputView, fits_border};
use crate::widgets::queue;

use super::Ui;
use super::prompt::OverlayPrompt;

impl Ui {
    pub(super) fn draw(&mut self, f: &mut Frame<'_>) {
        let area = f.area();
        if let Some(preview) = &self.preview {
            preview.draw(f);
            return;
        }
        let (input_h, overlay_height) = if self.app.is_read_only() {
            (1, 0)
        } else if let Some(prompt) = &mut self.prompt {
            let height = prompt
                .answer_mut()
                .map_or(1, |answer| answer.height(area.width));
            (height, prompt.height(area.width))
        } else if let Some(rows) = self.views.viewer_rows() {
            (rows, 0)
        } else {
            (self.input.height(area.width), self.input.overlay_height())
        };
        let loading_image =
            self.importing.is_some() && self.views.focused_id().is_none() && self.prompt.is_none();
        let (inputs, status) = {
            let snapshot = self.state_rx.borrow();
            (
                snapshot.queued_inputs.clone(),
                snapshot.plugin_status.clone(),
            )
        };
        let workflow =
            !status.is_empty() && self.views.focused_id().is_none() && self.prompt.is_none();
        let mut queued = inputs.iter().filter(|q| q.deferred);
        let first = queued.next();
        let remaining = queued.count();
        let regions = layout::split(
            area,
            input_h.saturating_add(u16::from(loading_image) + u16::from(workflow)),
            queue::height(remaining + usize::from(first.is_some())),
            self.views.height(),
            self.todos.height(),
            overlay_height,
            self.prompt.is_some(),
        );
        self.agents_area = regions.agents;

        match self.views.focused() {
            Some(view) => view.draw(f, regions.transcript, &self.state),
            None => self.transcript.draw(f, regions.transcript, &self.state),
        }
        if let (Some(queue), Some(first)) = (regions.queue, first) {
            queue::draw(f, queue, &first.label, remaining);
        }
        if let Some(agents) = regions.agents {
            self.views.draw_strip(f, agents, self.state.busy);
        }
        if let Some(todos) = regions.todos {
            self.todos.draw(f, todos);
        }
        if self.app.is_read_only() {
            let hint = if self.views.focused_id().is_some() {
                "Read-only · esc back · q exit · ↑↓ scroll"
            } else {
                "Read-only · q exit · ↑↓ scroll"
            };
            f.render_widget(Line::styled(hint, theme::dim()), regions.input);
            self.status.draw_bar(f, regions.status, &self.state);
            self.status.draw_reply_overlay(f, regions.transcript);
            return;
        }
        if self.views.focused_id().is_some() && self.prompt.is_none() {
            self.views
                .draw_hint(f, regions.input, self.esc_action(), self.esc_armed());
            self.status.draw_bar(f, regions.status, &self.state);
            self.status.draw_reply_overlay(f, regions.transcript);
            return;
        }
        let armed = self.esc_armed();
        let mut input = regions.input;
        if workflow && input.height > 1 {
            f.render_widget(
                ratatui::widgets::Paragraph::new(oven_app::workflow_label(&status))
                    .style(crate::core::theme::dim()),
                ratatui::layout::Rect { height: 1, ..input },
            );
            input.y += 1;
            input.height -= 1;
        }
        if loading_image && input.height > 1 {
            let label = "Loading image…";
            f.render_widget(
                ratatui::widgets::Paragraph::new(label),
                ratatui::layout::Rect { height: 1, ..input },
            );
            input.y += 1;
            input.height -= 1;
        }
        let keys = composer_hint(
            &self.input,
            self.prompt.as_ref(),
            hint::Keys::resting(
                self.esc_action(),
                armed,
                self.views.strip_band(self.strip_nav()),
            ),
        );
        if let Some(prompt) = &mut self.prompt {
            if let Some(answer) = prompt.answer_mut() {
                answer.draw(
                    f,
                    input,
                    self.status.activity_title(&self.state, true, input),
                );
            } else {
                let text = hint::fit(keys.unwrap_or_default(), usize::from(input.width));
                f.render_widget(Line::styled(text, theme::dim()), input);
            }
        } else {
            self.input.draw_composer(
                f,
                input,
                &self.state,
                keys,
                self.status.activity_title(&self.state, false, input),
                armed,
            );
        }
        if let Some(overlay) = regions.overlay {
            match self.prompt.as_mut() {
                Some(prompt) => prompt.draw(f, overlay),
                None => self.input.draw_overlay(f, overlay, &self.app),
            }
        }
        let editing = self
            .prompt
            .as_ref()
            .is_none_or(OverlayPrompt::awaits_typed_answer);
        if editing
            && !fits_border(input)
            && !input.is_empty()
            && (armed || self.prompt.is_some() || regions.overlay.is_some())
            && let Some(keys) = keys
        {
            let text = hint::fit(keys, usize::from(regions.status.width));
            let style = if armed {
                theme::border_alert()
            } else {
                theme::dim()
            };
            f.render_widget(Line::styled(text, style), regions.status);
        } else {
            self.status.draw_bar(f, regions.status, &self.state);
        }
        self.status.draw_reply_overlay(f, regions.transcript);
    }
}

/// The keys that apply right now, drawn on the composer border: whichever box
/// owns the keyboard states them, and the composer falls back to its own.
pub(super) fn composer_hint(
    input: &InputView,
    prompt: Option<&OverlayPrompt>,
    mut keys: hint::Keys,
) -> Option<&'static str> {
    keys.overlay = input.overlay_hint();
    keys.prompt = prompt.map(|prompt| {
        if prompt.awaits_typed_answer() {
            Prompt::Answer
        } else {
            Prompt::Keys(prompt.hint())
        }
    });
    match hint::composer(keys) {
        Some(hint::IDLE) if input.has_attachments() => {
            Some("alt-p preview · enter send · alt-enter newline")
        }
        other => other,
    }
}
