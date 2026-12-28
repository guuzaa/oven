use std::io;

use std::time::Instant;

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use oven_app::{AppEvent, Command};
use ratatui::layout::Rect;

use crate::core::component::{Action, KeyResult};
use crate::core::esc::{ESC_CONFIRM_WINDOW, EscAction};
use crate::core::keys::action;
use crate::core::paste::{self, Burst};
use crate::widgets::input::{AnswerInput, Overlay};
use oven_app::keybindings::Shortcut;

use super::prompt::{OverlayPrompt, PromptFlow};
use super::{Outbox, Ui};

/// Lines a modified arrow scrolls a subagent's transcript by. A plain arrow
/// switches agents instead.
const VIEWER_SCROLL_LINES: u16 = 1;

impl Ui {
    /// Returns `true` when the app should quit.
    pub(super) fn handle_term_event(&mut self, ev: Event) -> io::Result<bool> {
        if self.preview.is_some() {
            if matches!(
                ev,
                Event::Key(KeyEvent {
                    kind: KeyEventKind::Press,
                    ..
                }) | Event::Mouse(MouseEvent {
                    kind: MouseEventKind::Down(_),
                    ..
                })
            ) {
                self.preview = None;
            }
            return Ok(false);
        }
        match ev {
            Event::Key(key) if key.kind == KeyEventKind::Press => {
                let (burst, trailing) = paste::coalesce(key)?;
                match burst {
                    Burst::Key(key) => {
                        if self.handle_key(key) {
                            return Ok(true);
                        }
                    }
                    Burst::Paste(text) => self.paste(&text),
                }
                if let Some(ev) = trailing {
                    return self.handle_term_event(ev);
                }
            }
            Event::Paste(text) => self.paste(&text),
            Event::Mouse(mouse) => self.handle_mouse(mouse, self.agents_area),
            _ => {}
        }
        Ok(false)
    }

    fn paste(&mut self, text: &str) {
        if self.app.is_read_only() {
            return;
        }
        self.esc_confirm = None;
        if let Some(answer) = self.prompt.as_mut().and_then(OverlayPrompt::answer_mut) {
            answer.paste(text);
        } else if self.prompt.is_none()
            && let Some(field) = &mut self.views.follow_up
        {
            field.paste(text);
        } else if self.prompt.is_none() && self.views.focused_id().is_none() {
            self.input.paste(text);
        }
    }

    fn handle_mouse(&mut self, mouse: MouseEvent, agents_area: Option<Rect>) {
        if self.status.mouse(mouse) {
            return;
        }
        if self
            .prompt
            .as_mut()
            .is_some_and(|prompt| prompt.mouse(mouse))
        {
            return;
        }
        if self.prompt.is_none()
            && let Some(area) = agents_area
            && let Some(id) = self.views.row_at(area, mouse.row)
            && matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left))
        {
            self.views.focus(id);
            return;
        }
        if self.views.focused_id().is_none()
            && self.prompt.is_none()
            && matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left))
            && let Some(key) = self.transcript.archive_click(mouse.column, mouse.row)
            && self.archive_action(key, Some(mouse.row))
        {
            return;
        }
        // Whichever transcript is on screen takes the mouse: sending it to the
        // hidden one would scroll what nobody can see, and copy the wrong text
        // to the clipboard.
        let result = match self.views.focused() {
            Some(view) => view.handle_mouse(mouse, &self.state),
            None => self.transcript.handle_mouse(mouse, &self.state),
        };
        match result {
            KeyResult::Action(Action::Notify(text)) => {
                self.apply_event(&AppEvent::notification(text));
            }
            // The composer is not drawn while a viewer is open, so there is
            // nothing under the mouse there to hand the event to either.
            KeyResult::Ignored
                if !self.app.is_read_only()
                    && self.views.focused_id().is_none()
                    && self.prompt.is_none() =>
            {
                self.input.handle_mouse(mouse, &self.state);
            }
            _ => {}
        }
    }

    fn reader_key(&mut self, key: KeyEvent) -> bool {
        if key.code == KeyCode::Esc && self.views.focused_id().is_some() {
            self.views.close();
            return false;
        }
        let transcript = self.views.focused().unwrap_or(&mut self.transcript);
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return true,
            KeyCode::Char('c' | 'd') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                return true;
            }
            KeyCode::Up | KeyCode::Down => {
                transcript.scroll_lines(key.code == KeyCode::Up, VIEWER_SCROLL_LINES)
            }
            _ => {
                transcript.handle_key(key, &self.state);
            }
        }
        false
    }

    pub(super) fn handle_key(&mut self, key: KeyEvent) -> bool {
        // Discard a pending preview if the user edits or removes its attachment.
        if let Some(task) = self.preview_task.take() {
            task.abort();
        }
        let binding = action(&self.bindings, key);
        if self.views.focused_id().is_none()
            && self.prompt.is_none()
            && (self.app.is_read_only() || self.input.overlay() == Overlay::None)
            && let Some(shortcut) = binding
            && self.archive_action(shortcut, None)
        {
            self.esc_confirm = None;
            return false;
        }
        if self.app.is_read_only() {
            return self.reader_key(key);
        }
        let pending = self
            .esc_confirm
            .take()
            .filter(|(until, _)| Instant::now() < *until)
            .map(|(_, action)| action);
        let result = match self.handle_prompt_key(key) {
            PromptFlow::Kept | PromptFlow::Closed => return false,
            PromptFlow::Free if self.views.focused_id().is_some() => {
                self.handle_viewer_key(key, pending)
            }
            PromptFlow::Free => match key.code {
                _ if binding == Some(Shortcut::Plugin)
                    && self.input.is_blank()
                    && !self.input.has_attachments()
                    && self.input.overlay() == Overlay::None
                    && self.review.as_ref().is_some_and(|r| r.action.is_some()) =>
                {
                    if let Some(command) = self.review.as_ref().and_then(|r| r.action.as_deref()) {
                        self.input.set_text(&format!("/plugins {command}"));
                    }
                    KeyResult::Handled
                }
                _ if binding == Some(Shortcut::Preview)
                    && self.input.overlay() == Overlay::None
                    && self.input.has_attachments() =>
                {
                    if let Some(image) = self.input.image_near_cursor() {
                        self.show_image(image.clone());
                    }
                    KeyResult::Handled
                }
                _ if binding == Some(Shortcut::PasteImage)
                    && self.input.overlay() == Overlay::None =>
                {
                    self.load_image(None);
                    KeyResult::Handled
                }
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    KeyResult::Action(Action::Quit)
                }
                _ if binding == Some(Shortcut::Mode) => {
                    let state = self.state_rx.borrow();
                    let modes = state.primary_modes();
                    let Some(first) = modes.first() else {
                        return false;
                    };
                    if modes.as_slice() == [self.state.mode] {
                        return false;
                    }
                    self.state.mode = modes
                        .iter()
                        .position(|m| *m == self.state.mode)
                        .map_or(*first, |i| modes[(i + 1) % modes.len()]);
                    self.outbox.push(Outbox::Command(Command::SetMode {
                        mode: self.state.mode,
                    }));
                    KeyResult::Handled
                }
                KeyCode::Esc if self.input.overlay() == Overlay::None => self.handle_esc(pending),
                // Plain Enter during rewind would submit before history is truncated.
                _ if self.rewinding
                    && (binding == Some(Shortcut::TuiSend)
                        || key.code == KeyCode::Enter && key.modifiers.is_empty()) =>
                {
                    KeyResult::Handled
                }
                _ => {
                    if key.modifiers.is_empty() && self.try_pick_agent(key.code) {
                        KeyResult::Handled
                    } else {
                        match self.transcript.handle_key(key, &self.state) {
                            KeyResult::Ignored => {
                                self.input.handle_bound_key(key, &self.state, binding)
                            }
                            other => other,
                        }
                    }
                }
            },
        };

        match result {
            KeyResult::Action(Action::Queue(ref text) | Action::Submit(ref text))
                if text.trim() == super::RELOAD_KEYS && !self.input.has_attachments() =>
            {
                self.reload_keys(true);
                false
            }
            KeyResult::Ignored | KeyResult::Handled => false,
            KeyResult::Action(Action::Quit) => {
                if !self.app.is_connected() {
                    self.shutdown_in_flight();
                }
                true
            }
            KeyResult::Action(Action::Cancel) => {
                self.send_cancel();
                false
            }
            KeyResult::Action(Action::Queue(text)) => {
                self.views.release();
                if self.image_action(&text, true) {
                    return false;
                }
                let input = self.app.classify(&text);
                self.outbox.push(Outbox::deferred(input));
                false
            }
            KeyResult::Action(Action::Submit(text)) => {
                self.views.release();
                self.status.clear_reply();
                if self.image_action(&text, false) {
                    return false;
                }
                let input = self.app.classify(&text);
                self.outbox.push(Outbox::Command(Command::Submit { input }));
                false
            }
            KeyResult::Action(Action::QuietSubmit(text)) => {
                let input = self.app.classify(&text);
                self.outbox.push(Outbox::Quiet(input));
                false
            }
            KeyResult::Action(Action::Notify(text)) => {
                self.apply_event(&AppEvent::notification(text));
                false
            }
        }
    }

    /// The strip can take ↑↓ and Enter: it is on screen, and the composer has
    /// no draft those keys would edit or send. An open popup still owns them.
    pub(super) fn strip_nav(&self) -> bool {
        strip_takes_keys(
            self.views.height() > 0,
            self.input.overlay(),
            self.input.is_blank(),
        )
    }

    /// Moves the strip highlight, or opens it on Enter. False when the key
    /// is not one of those, the strip is not taking keys, or Enter has no
    /// row to open — that Enter still belongs to the composer.
    fn try_pick_agent(&mut self, code: KeyCode) -> bool {
        if !matches!(code, KeyCode::Up | KeyCode::Down | KeyCode::Enter) || !self.strip_nav() {
            return false;
        }
        match code {
            KeyCode::Up => {
                self.views.nudge(true);
                true
            }
            KeyCode::Down => {
                self.views.nudge(false);
                true
            }
            KeyCode::Enter => self.views.confirm(),
            _ => false,
        }
    }

    /// A subagent's transcript has the keyboard while it is open: the
    /// composer is not drawn, so nothing typed can leak into it. `Ctrl-C`
    /// still quits. A plain arrow moves to the next agent in the strip,
    /// including the driver; an arrow with a modifier scrolls that
    /// transcript one line. `PgUp`/`PgDn` and the wheel scroll it too.
    fn handle_viewer_key(&mut self, key: KeyEvent, pending: Option<EscAction>) -> KeyResult {
        if let Some(field) = &mut self.views.follow_up {
            if key.code == KeyCode::Esc {
                self.views.follow_up = None;
            } else if key.code == KeyCode::Char('c')
                && key.modifiers.contains(KeyModifiers::CONTROL)
            {
                return KeyResult::Action(Action::Quit);
            } else if let Some(prompt) = field.handle_key(key)
                && let Some(id) = self.views.focused_id()
            {
                self.views.follow_up = None;
                self.outbox.push(Outbox::Command(Command::FollowUpSubagent {
                    id,
                    prompt,
                    interrupt: false,
                }));
            }
            return KeyResult::Handled;
        }
        match key.code {
            KeyCode::Enter if key.modifiers.is_empty() => {
                self.views.follow_up = Some(AnswerInput::new());
                return KeyResult::Handled;
            }
            KeyCode::Esc => return self.handle_esc(pending),
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                return KeyResult::Action(Action::Quit);
            }
            KeyCode::Char('x') if key.modifiers.is_empty() => {
                if let Some(id) = self.views.focused_id() {
                    self.outbox
                        .push(Outbox::Command(Command::StopSubagent { id }));
                }
                return KeyResult::Handled;
            }
            KeyCode::Up | KeyCode::Down if key.modifiers.is_empty() => {
                self.views.switch(key.code == KeyCode::Up);
                return KeyResult::Handled;
            }
            KeyCode::Up | KeyCode::Down => {
                if let Some(view) = self.views.focused() {
                    view.scroll_lines(key.code == KeyCode::Up, VIEWER_SCROLL_LINES);
                }
                return KeyResult::Handled;
            }
            _ => {}
        }
        let result = match self.views.focused() {
            Some(view) => view.handle_key(key, &self.state),
            None => KeyResult::Ignored,
        };
        if let KeyResult::Action(Action::Notify(text)) = result {
            self.apply_event(&AppEvent::notification(text));
        }
        KeyResult::Handled
    }
    /// Drops an expired arm so the next Esc starts the confirm pair over.
    /// True when the hint was still on screen and has to be painted away.
    pub(super) fn expire_esc_confirm(&mut self) -> bool {
        if self
            .esc_confirm
            .as_ref()
            .is_some_and(|(until, _)| Instant::now() >= *until)
        {
            self.esc_confirm = None;
            return true;
        }
        false
    }

    /// The first press only arms the action the status bar announces; the
    /// second, inside the window, performs it.
    fn handle_esc(&mut self, pending: Option<EscAction>) -> KeyResult {
        let action = self.esc_action();
        // A finished strip stays up so its transcript can be reopened. Esc
        // hides it only when the key has nothing else to do. A rewind still
        // waits for the confirm and refills the composer.
        if matches!(action, EscAction::Ignore) {
            self.views.dismiss_settled();
            return KeyResult::Handled;
        }
        if pending.as_ref() != Some(&action) && !action.acts_immediately() {
            self.esc_confirm = Some((Instant::now() + ESC_CONFIRM_WINDOW, action));
            return KeyResult::Handled;
        }
        match action {
            EscAction::CloseViewer => {
                self.views.close();
                KeyResult::Handled
            }
            EscAction::PopQueue(id) => {
                self.outbox.push(Outbox::Command(Command::Withdraw { id }));
                KeyResult::Handled
            }
            EscAction::Cancel => KeyResult::Action(Action::Cancel),
            EscAction::Rewind => {
                let Some(text) = self.transcript.rewind_text() else {
                    return KeyResult::Handled;
                };
                self.restore_images(&text);
                self.rewinding = true;
                self.outbox.push(Outbox::Command(Command::Rewind));
                KeyResult::Handled
            }
            EscAction::Ignore => KeyResult::Handled,
        }
    }

    pub(super) fn esc_action(&self) -> EscAction {
        if (self.input.has_attachments() || self.importing.is_some())
            && self.views.focused_id().is_none()
            && !self.state.busy
        {
            return EscAction::Ignore;
        }
        let state = self.state_rx.borrow();
        EscAction::new(
            state
                .queued_inputs
                .iter()
                .rfind(|q| q.deferred)
                .map(|q| q.id),
            self.views.focused_id().is_some(),
            self.state.busy,
            self.rewinding,
            self.transcript.can_rewind(),
        )
    }
}

fn strip_takes_keys(shown: bool, overlay: Overlay, blank: bool) -> bool {
    shown && overlay == Overlay::None && blank
}

#[cfg(test)]
mod tests {
    use super::strip_takes_keys;
    use crate::widgets::input::Overlay;

    #[test]
    fn an_open_popup_keeps_the_arrows() {
        assert!(
            !strip_takes_keys(true, Overlay::Slash, true),
            "a completion popup owns ↑↓ even when the composer text is blank"
        );
        assert!(!strip_takes_keys(true, Overlay::Mention, true));
        assert!(!strip_takes_keys(true, Overlay::Model, true));
        assert!(!strip_takes_keys(true, Overlay::Setup, true));
        assert!(
            !strip_takes_keys(true, Overlay::None, false),
            "a draft keeps the arrows for the composer"
        );
        assert!(!strip_takes_keys(false, Overlay::None, true));
        assert!(strip_takes_keys(true, Overlay::None, true));
    }
}
