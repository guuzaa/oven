use oven_app::keybindings::{Keymap, Shortcut};
use ratatui::Frame;
use ratatui::text::Line;

use crate::core::hint::{self, Prompt};
use crate::core::{layout, theme};
use crate::widgets::input::{InputView, fits_border};
use crate::widgets::queue;

use super::Ui;
use super::prompt::OverlayPrompt;

impl Ui {
    fn composer_keys(&self, armed: bool) -> Option<&'static str> {
        composer_hint(
            &self.input,
            self.prompt.as_ref(),
            hint::Keys::resting(
                self.esc_action(),
                armed,
                self.views.strip_band(self.strip_nav()),
            ),
        )
    }

    fn draw_startup_hint(&self, f: &mut Frame<'_>, area: ratatui::layout::Rect) {
        let snapshot = self.state_rx.borrow();
        if snapshot.history.is_empty()
            && self.transcript.is_empty()
            && !self.state.working()
            && area.height >= 4
            && let Some(text) = snapshot.levels.permissions.settings.startup_notice()
        {
            let hint = ratatui::widgets::Paragraph::new(text)
                .style(theme::dim())
                .wrap(ratatui::widgets::Wrap { trim: true });
            f.render_widget(hint, area);
        }
    }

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
        } else if let Some(rows) = self.views.viewer_rows(area.width) {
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
            None => {
                self.transcript.draw(f, regions.transcript, &self.state);
                self.load_visible_archive();
                self.draw_startup_hint(f, regions.transcript);
            }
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
        let keys = self
            .composer_keys(armed)
            .map(|h| self.hints.get(h).map_or(h, String::as_str));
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
        Some(hint::IDLE) if input.has_attachments() => Some(PREVIEW_HINT),
        other => other,
    }
}

const PREVIEW_HINT: &str = "alt-p preview · enter send · alt-enter newline";

pub(super) fn custom_hints(map: &Keymap) -> std::collections::BTreeMap<&'static str, String> {
    [
        hint::IDLE,
        hint::REWIND,
        hint::BUSY,
        hint::QUEUED,
        PREVIEW_HINT,
    ]
    .into_iter()
    .filter_map(|hint| bound_hint(map, hint).map(|text| (hint, text)))
    .collect()
}

fn bound_hint(map: &Keymap, hint: &str) -> Option<String> {
    let mut result = None;
    for (action, phrase, verb) in [
        (Shortcut::TuiSend, "enter send", "send"),
        (Shortcut::TuiSend, "enter queue", "queue"),
        (Shortcut::TuiBreak, "alt-enter newline", "newline"),
        (Shortcut::Mode, "shift-tab mode", "mode"),
        (Shortcut::Preview, "alt-p preview", "preview"),
    ] {
        if !hint.contains(phrase) {
            continue;
        }
        let keys = map.keys(action);
        if keys.len() == 1 && keys[0].to_string() == action.defaults()[0] {
            continue;
        }
        let line = result.get_or_insert_with(|| hint.to_owned());
        *line = line
            .split(" · ")
            .filter_map(|part| {
                if part != phrase {
                    Some(part.to_owned())
                } else {
                    keys.first().map(|k| format!("{} {verb}", k.label()))
                }
            })
            .collect::<Vec<_>>()
            .join(" · ");
    }
    result
}
