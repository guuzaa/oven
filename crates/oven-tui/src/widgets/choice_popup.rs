use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent};
use oven_app::{ApprovalDecision, ApprovalScope};
use ratatui::Frame;
use ratatui::layout::Rect;

use super::list;
use super::scrollable_text::ScrollableText;

const NO_CHOICES: &str = "no choices";
const APPROVAL_TITLE: &str = "approval required";
const APPROVAL_HINT: &str = "y approve · n reject · ↑↓ move · enter select · ctrl-c cancel";
const APPROVAL_ITEMS: [(&str, &str); 2] = [
    ("Reject", "do not run this operation"),
    ("Approve", "only this time"),
];

const LOOP_LIMIT_TITLE: &str = "agent loop limit reached";
const LOOP_LIMIT_HINT: &str = "y continue · n exit · ↑↓ move · enter select · ctrl-c cancel";
const LOOP_LIMIT_ITEMS: [(&str, &str); 2] = [
    ("Continue", "run another round"),
    ("Exit", "stop this turn"),
];

pub(crate) enum ChoicePopupAction {
    Handled,
    Confirm(usize),
    Cancel,
}

pub(crate) struct ChoicePopup {
    title: String,
    detail: String,
    hint: &'static str,
    items: &'static [(&'static str, &'static str)],
    selected: usize,
    scope: Option<ApprovalScope>,
    body: ScrollableText,
}

impl ChoicePopup {
    pub(crate) fn approval(name: &str, summary: &str) -> Self {
        Self::scoped(name, summary, ApprovalScope::Once)
    }

    pub(crate) fn scoped(name: &str, summary: &str, scope: ApprovalScope) -> Self {
        let items: &'static [(&str, &str)] = match scope {
            ApprovalScope::Once => &APPROVAL_ITEMS,
            ApprovalScope::HostReview => &[("Reject", ""), ("Review command", "no sandbox")],
            ApprovalScope::HostOnce => &[("Reject", ""), ("Run on host once", "no sandbox")],
            ApprovalScope::WebGet { .. } => &[
                ("Reject", ""),
                ("Approve once", "this URL"),
                ("Allow for session", "GET on this origin"),
            ],
        };
        Self {
            title: format!("{APPROVAL_TITLE} · {name}"),
            detail: summary.to_string(),
            hint: if matches!(scope, ApprovalScope::HostReview | ApprovalScope::HostOnce) {
                "n reject · ↑↓ move · enter select · ctrl-c cancel"
            } else {
                APPROVAL_HINT
            },
            items,
            scope: Some(scope),
            selected: 0,
            body: ScrollableText::default(),
        }
    }

    pub(crate) fn decision(&self, row: usize) -> ApprovalDecision {
        self.scope
            .as_ref()
            .and_then(|s| s.choices().get(row).copied())
            .unwrap_or(ApprovalDecision::Rejected)
    }

    pub(crate) fn loop_limit(max_iters: usize) -> Self {
        Self {
            title: LOOP_LIMIT_TITLE.to_string(),
            detail: format!("ran {max_iters} iterations"),
            hint: LOOP_LIMIT_HINT,
            scope: None,
            items: &LOOP_LIMIT_ITEMS,
            selected: 0,
            body: ScrollableText::default(),
        }
    }

    pub(crate) fn height(&self, width: u16) -> u16 {
        ScrollableText::height(&self.detail, width, self.items.len() as u16)
    }

    pub(crate) fn mouse(&mut self, mouse: MouseEvent) -> bool {
        self.body.mouse(mouse)
    }

    pub(crate) fn draw(&mut self, f: &mut Frame<'_>, area: Rect) {
        let choices = self.body.draw(
            f,
            area,
            &self.title,
            &self.detail,
            self.items.len() as u16,
            false,
        );
        if choices.height > 0 {
            list::draw_choice_list(
                f,
                choices,
                NO_CHOICES,
                self.items.iter().copied(),
                self.selected,
            );
        }
    }

    /// Keys shown below the choices.
    pub(crate) fn hint(&self) -> &'static str {
        self.hint
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> ChoicePopupAction {
        if self.body.page_key(key.code) {
            return ChoicePopupAction::Handled;
        }
        match key.code {
            KeyCode::Enter if key.modifiers.is_empty() => ChoicePopupAction::Confirm(self.selected),
            KeyCode::Char('y' | 'Y')
                if key.modifiers.difference(KeyModifiers::SHIFT).is_empty() =>
            {
                match self.scope {
                    Some(ApprovalScope::HostReview | ApprovalScope::HostOnce) => {
                        ChoicePopupAction::Handled
                    }
                    Some(_) => ChoicePopupAction::Confirm(1),
                    None => ChoicePopupAction::Confirm(0),
                }
            }
            KeyCode::Esc | KeyCode::Char('n' | 'N')
                if key.modifiers.difference(KeyModifiers::SHIFT).is_empty() =>
            {
                ChoicePopupAction::Confirm(if self.scope.is_some() { 0 } else { 1 })
            }
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                ChoicePopupAction::Cancel
            }
            _ if list::cycle_key(key, &mut self.selected, self.items.len()) => {
                ChoicePopupAction::Handled
            }
            _ => ChoicePopupAction::Handled,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn approval_pages_the_command_without_moving_the_decisions() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;
        let mut popup =
            ChoicePopup::approval("bash", &format!("run {}\nlast argument", "abc ".repeat(80)));
        assert!(popup.height(52) > 6);
        let mut terminal = Terminal::new(TestBackend::new(52, 6)).unwrap();
        let mut draw = |popup: &mut ChoicePopup| {
            terminal.draw(|f| popup.draw(f, f.area())).unwrap();
            let buf = terminal.backend().buffer();
            (0..6)
                .map(|y| (0..52).map(|x| buf[(x, y)].symbol()).collect::<String>())
                .collect::<Vec<_>>()
        };
        let top = draw(&mut popup);
        assert!(top[0].contains(APPROVAL_TITLE));
        assert!(top[1].contains("run abc"));
        assert!(top[4].contains("▸ Reject"));
        assert!(top[5].contains("Approve"));
        for _ in 0..4 {
            assert!(matches!(
                popup.handle_key(key(KeyCode::PageDown)),
                ChoicePopupAction::Handled
            ));
            let bottom = draw(&mut popup);
            assert_eq!(top[4..], bottom[4..]);
        }
        assert!(draw(&mut popup)[3].contains("last argument"));
        assert!(matches!(
            popup.handle_key(key(KeyCode::Char('n'))),
            ChoicePopupAction::Confirm(0)
        ));
    }

    #[test]
    fn enter_confirms_selected_row() {
        let mut popup = ChoicePopup::loop_limit(100);
        assert!(matches!(
            popup.handle_key(key(KeyCode::Enter)),
            ChoicePopupAction::Confirm(0)
        ));
        let mut popup = ChoicePopup::loop_limit(100);
        popup.handle_key(key(KeyCode::Down));
        assert!(matches!(
            popup.handle_key(key(KeyCode::Enter)),
            ChoicePopupAction::Confirm(1)
        ));
    }

    #[test]
    fn y_continues_n_and_esc_exit() {
        let mut popup = ChoicePopup::loop_limit(2);
        assert!(matches!(
            popup.handle_key(key(KeyCode::Char('y'))),
            ChoicePopupAction::Confirm(0)
        ));
        let mut popup = ChoicePopup::loop_limit(2);
        assert!(matches!(
            popup.handle_key(key(KeyCode::Char('n'))),
            ChoicePopupAction::Confirm(1)
        ));
        let mut popup = ChoicePopup::loop_limit(2);
        assert!(matches!(
            popup.handle_key(key(KeyCode::Esc)),
            ChoicePopupAction::Confirm(1)
        ));
    }

    #[test]
    fn host_requires_an_explicit_choice_and_session_is_separate() {
        let mut host = ChoicePopup::scoped("bash", "command", ApprovalScope::HostOnce);
        assert!(matches!(
            host.handle_key(key(KeyCode::Enter)),
            ChoicePopupAction::Confirm(0)
        ));
        assert_eq!(host.decision(0), ApprovalDecision::Rejected);
        assert!(matches!(
            host.handle_key(key(KeyCode::Char('y'))),
            ChoicePopupAction::Handled
        ));
        assert_eq!(host.decision(1), ApprovalDecision::ConfirmHostOnce);
        let web = ChoicePopup::scoped(
            "web_fetch",
            "GET",
            ApprovalScope::WebGet {
                origin: "https://docs.rs".into(),
            },
        );
        assert_eq!(web.decision(1), ApprovalDecision::Approved);
        assert_eq!(web.decision(2), ApprovalDecision::AllowSessionOrigin);
    }

    #[test]
    fn ctrl_c_cancels() {
        let mut popup = ChoicePopup::approval("bash", "run ls");
        let key = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert!(matches!(popup.handle_key(key), ChoicePopupAction::Cancel));
    }

    #[test]
    fn an_approval_says_approval_and_names_the_call_to_come() {
        let popup = ChoicePopup::approval("bash", "run ls -la");

        assert_eq!(popup.title, "approval required · bash");
        assert_eq!(popup.detail, "run ls -la");
    }
}
