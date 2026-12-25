use crossterm::event::{KeyCode, KeyEvent};
use oven_app::complete;
use ratatui::Frame;
use ratatui::layout::Rect;

use super::list;

const EMPTY_HINT: &str = "no matching command";

/// Result of a key consumed by the slash-command popup.
pub(crate) enum SlashCommandPopupAction {
    /// The key was consumed without filling or submitting.
    Handled,
    /// Fill the input with the given command text.
    Fill(String),
    /// Submit the given input text.
    Submit(String),
}

/// Slash-command popup rendered below the input.
pub(crate) struct SlashCommandPopup {
    commands: Vec<(String, String)>,
    pub(super) local_effort: bool,
    text: String,
    open: bool,
    selected: usize,
}

impl SlashCommandPopup {
    pub(crate) const HINT: &str = "enter fill · ↑↓ move · tab fill · esc close";

    pub(crate) fn hint(&self) -> &'static str {
        match self.selected_command() {
            None => "esc close",
            Some(idx) if self.is_complete(idx) => "enter run · ↑↓ move · tab fill · esc close",
            Some(_) => Self::HINT,
        }
    }

    fn is_complete(&self, idx: usize) -> bool {
        self.token() == self.commands[idx].0.to_lowercase()
    }

    pub(crate) fn new(commands: Vec<(String, String)>) -> Self {
        Self {
            commands,
            local_effort: false,
            text: String::new(),
            open: false,
            selected: 0,
        }
    }

    pub(super) fn offer_effort(&mut self, enabled: bool) {
        if self.local_effort == enabled {
            return;
        }
        if enabled {
            if self
                .commands
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("effort"))
            {
                return;
            }
            self.commands.push((
                "effort".into(),
                "Change the current model’s reasoning effort".into(),
            ));
        } else {
            self.commands.pop();
            self.selected = self.selected.min(self.matches().len().saturating_sub(1));
        }
        self.local_effort = enabled;
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
        self.selected = 0;
    }

    /// Re-evaluate visibility and selection from the input text.
    pub(crate) fn refresh(&mut self, text: &str) {
        let was_open = self.open;
        let was_child = self.open && self.token().contains(' ');
        self.text = text.to_string();
        self.open = text.trim_start().starts_with('/');
        if !self.open {
            self.selected = 0;
            return;
        }
        let matches = self.matches();
        let token = self.token();
        if !was_open || was_child != token.contains(' ') {
            self.selected = matches
                .iter()
                .position(|&i| self.commands[i].0.eq_ignore_ascii_case(&token))
                .unwrap_or(0);
        }
        list::clamp_selected(&mut self.selected, matches.len());
    }

    /// Index of the currently selected matching command, if any.
    pub(crate) fn selected_command(&self) -> Option<usize> {
        self.matches().get(self.selected).copied()
    }

    /// Indices of commands matching the current input token.
    pub(crate) fn matches(&self) -> Vec<usize> {
        let token = self.token();
        self.commands
            .iter()
            .enumerate()
            .filter_map(|(i, (name, _))| complete::slash_matches(name, &token).then_some(i))
            .collect()
    }

    pub(crate) fn height(&self) -> u16 {
        if !self.open {
            return 0;
        }
        list::bounded_rows(self.matches().len())
    }

    pub(crate) fn draw(&self, f: &mut Frame<'_>, area: Rect) {
        if !self.open {
            return;
        }
        list::draw_suggestions(
            f,
            area,
            EMPTY_HINT,
            '/',
            self.matches().into_iter().map(|idx| {
                let (name, desc) = &self.commands[idx];
                (name.as_str(), desc.as_str())
            }),
            self.selected,
        );
    }

    /// Handle keys while the popup is open.
    ///
    /// Returns `None` when the key should fall through to the input itself.
    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> Option<SlashCommandPopupAction> {
        let rows = self.matches().len();
        match key.code {
            KeyCode::Esc => {
                self.close();
                Some(SlashCommandPopupAction::Handled)
            }
            KeyCode::Tab => {
                if let Some(idx) = self.selected_command() {
                    Some(SlashCommandPopupAction::Fill(self.fill_text(idx)))
                } else {
                    Some(SlashCommandPopupAction::Handled)
                }
            }
            KeyCode::Enter if key.modifiers.is_empty() => {
                if let Some(idx) = self.selected_command() {
                    if self.is_complete(idx) {
                        Some(SlashCommandPopupAction::Submit(
                            self.text.trim().to_string(),
                        ))
                    } else {
                        Some(SlashCommandPopupAction::Fill(self.fill_text(idx)))
                    }
                } else {
                    None
                }
            }
            _ if list::cycle_key(key, &mut self.selected, rows) => {
                Some(SlashCommandPopupAction::Handled)
            }
            _ => None,
        }
    }

    fn token(&self) -> String {
        let trimmed = self.text.trim_start();
        if !trimmed.starts_with('/') {
            return String::new();
        }
        let input = trimmed[1..].trim_start();
        if input.contains(' ')
            && self
                .commands
                .iter()
                .any(|(name, _)| complete::slash_matches(name, input))
        {
            return input.to_lowercase();
        }
        input.split_whitespace().next().unwrap_or("").to_lowercase()
    }

    fn fill_text(&self, idx: usize) -> String {
        format!("/{} ", self.commands[idx].0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;

    #[test]
    fn children_only_appear_after_the_root_and_preserve_arguments() {
        let mut menu = SlashCommandPopup::new(
            ["forge", "forge status", "forge resume", "forge run"]
                .map(|name| (name.into(), String::new()))
                .to_vec(),
        );
        menu.refresh("/for");
        assert_eq!(menu.matches(), [0]);
        menu.refresh("/forge ");
        assert_eq!(menu.matches(), [1, 2, 3]);
        menu.refresh("/forge re");
        assert!(
            matches!(menu.handle_key(KeyEvent::new(KeyCode::Tab,KeyModifiers::NONE)),
            Some(SlashCommandPopupAction::Fill(s)) if s == "/forge resume ")
        );
        for line in ["/forge resume", "/forge run review files", "/forge fix it"] {
            menu.refresh(line);
            assert!(
                matches!(menu.handle_key(KeyEvent::new(KeyCode::Enter,KeyModifiers::NONE)),
                Some(SlashCommandPopupAction::Submit(s)) if s == line)
            );
        }
    }
}
