use super::scrollable_text::{Marquee, ScrollableText};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};

use oven_app::QuestionOption;

use super::input::AnswerInput;
use super::list;
use crate::core::theme;

const TITLE: &str = "the agent is asking";
const ANSWER_LABEL: &str = "Answer…";
const OTHER_LABEL: &str = "Other…";
const OTHER_DESCRIPTION: &str = "type your own answer";
#[cfg(test)]
const TITLE_ROWS: u16 = 1;

pub(crate) enum QuestionPromptAction {
    /// The prompt consumed the key.
    Handled,
    /// The user picked this answer.
    Answered(String),
    /// The user skipped the question.
    Declined,
    /// The user cancelled the whole turn.
    Cancelled,
}

/// A question from the agent, answered either by picking one of the offered
/// options or by typing a reply into the input box.
pub(crate) struct QuestionPrompt {
    question: String,
    options: Vec<QuestionOption>,
    selected: usize,
    typing: bool,
    answer: Option<Box<AnswerInput>>,
    body: ScrollableText,
    marquee: Marquee,
}

impl QuestionPrompt {
    pub(crate) const HINT: &str = "enter answer · ↑↓ select · ←→ scroll · ctrl-c cancel · esc skip";

    pub(crate) fn new(question: String, options: Vec<QuestionOption>) -> Self {
        Self {
            question,
            options,
            selected: 0,
            typing: false,
            answer: None,
            body: ScrollableText::default(),
            marquee: Marquee::default(),
        }
    }

    /// Whether the prompt is waiting for text from the input box.
    pub(crate) fn awaits_typed_answer(&self) -> bool {
        self.typing
    }

    pub(crate) fn answer_mut(&mut self) -> Option<&mut AnswerInput> {
        self.answer.as_deref_mut().filter(|_| self.typing)
    }

    fn rows(&self) -> usize {
        self.options.len() + 1
    }

    pub(crate) fn height(&self, width: u16) -> u16 {
        ScrollableText::height(&self.question, width, self.rows() as u16)
    }

    pub(crate) fn mouse(&mut self, mouse: MouseEvent) -> bool {
        self.marquee.hover(mouse);
        self.body.mouse(mouse)
    }

    pub(crate) fn draw(&mut self, f: &mut Frame<'_>, area: Rect) {
        let choices = self.body.draw(
            f,
            area,
            TITLE,
            &self.question,
            self.rows() as u16,
            !self.typing,
        );
        let first = (self.selected + 1).saturating_sub(usize::from(choices.height));
        for row in 0..choices.height {
            let index = first + usize::from(row);
            let selected = !self.typing && index == self.selected;
            let (label, desc) = match self.options.get(index) {
                Some(option) => (
                    option.label.as_str(),
                    option.description.as_deref().unwrap_or_default(),
                ),
                None if self.options.is_empty() => (ANSWER_LABEL, OTHER_DESCRIPTION),
                None => (OTHER_LABEL, OTHER_DESCRIPTION),
            };
            let style = if selected {
                theme::accent()
            } else {
                Default::default()
            };
            let mut line = Line::from(Span::styled(label.replace(['\r', '\n', '\t'], " "), style));
            if !desc.is_empty() {
                line.push_span(Span::styled(
                    format!("  {}", desc.replace(['\r', '\n', '\t'], " ")),
                    theme::dim(),
                ));
            }
            let y = choices.y + row;
            let indent = choices.width.min(2);
            let rect = Rect::new(choices.x + indent, y, choices.width - indent, 1);
            if selected {
                f.render_widget(
                    Span::styled(list::SELECTED_MARK, style),
                    Rect::new(choices.x, y, indent, 1),
                );
                line = self.marquee.window(line, rect);
            }
            f.render_widget(line, rect);
        }
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> QuestionPromptAction {
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return QuestionPromptAction::Cancelled;
        }
        if self.body.page_key(key.code) {
            return QuestionPromptAction::Handled;
        }
        if let Some(answer) = self.answer_mut() {
            return match key.code {
                KeyCode::Esc => {
                    self.typing = false;
                    QuestionPromptAction::Handled
                }
                _ => answer.handle_key(key).map_or(
                    QuestionPromptAction::Handled,
                    QuestionPromptAction::Answered,
                ),
            };
        }
        match key.code {
            KeyCode::Char(' ') => {
                self.body.toggle();
                QuestionPromptAction::Handled
            }
            KeyCode::Left | KeyCode::Right => {
                self.marquee.step(key.code == KeyCode::Right);
                QuestionPromptAction::Handled
            }
            KeyCode::Enter if key.modifiers.is_empty() => match self.options.get(self.selected) {
                Some(option) => QuestionPromptAction::Answered(option.label.clone()),
                // The "Other…" row: the input box takes over from here.
                None => {
                    self.body.pause();
                    self.answer
                        .get_or_insert_with(|| Box::new(AnswerInput::new()));
                    self.typing = true;
                    QuestionPromptAction::Handled
                }
            },
            KeyCode::Esc => QuestionPromptAction::Declined,
            _ => {
                let rows = self.rows();
                if list::cycle_key(key, &mut self.selected, rows) {
                    self.marquee = Marquee::default();
                }
                QuestionPromptAction::Handled
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    const WIDTH: u16 = 40;
    const NARROW: u16 = 20;
    const WIDE: u16 = 120;
    const WORD_COUNT: usize = 30;

    fn option(label: &str) -> QuestionOption {
        QuestionOption {
            label: label.to_string(),
            description: None,
        }
    }

    fn with_options(question: &str) -> QuestionPrompt {
        QuestionPrompt::new(
            question.to_string(),
            vec![option("postgres"), option("sqlite")],
        )
    }

    fn without_options(question: &str) -> QuestionPrompt {
        QuestionPrompt::new(question.to_string(), Vec::new())
    }

    impl QuestionPrompt {
        fn question_rows(&self, width: u16) -> u16 {
            ScrollableText::rows(&self.question, width)
        }
    }

    fn long_question() -> String {
        "context ".repeat(WORD_COUNT)
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    /// The prompt drawn at `WIDTH`, one string per rendered row.
    fn drawn(prompt: &mut QuestionPrompt) -> Vec<String> {
        render(prompt, prompt.height(WIDTH))
    }

    fn render(prompt: &mut QuestionPrompt, height: u16) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(WIDTH, height)).unwrap();
        terminal.draw(|f| prompt.draw(f, f.area())).unwrap();
        let buf = terminal.backend().buffer();
        (0..height)
            .map(|y| {
                (0..WIDTH)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn inline_answers_are_reachable_while_typing_and_space_still_types() {
        let mut prompt =
            without_options("题目\n\nint main() {\n    return 0;\n}\n\nA. 246    B. 123");
        let rows = render(&mut prompt, 6);
        assert!(rows[0].contains("space play"));
        prompt.handle_key(key(KeyCode::Char(' ')));
        assert!(render(&mut prompt, 6)[0].contains("space pause"));
        prompt.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            prompt.handle_key(key(KeyCode::Char(' '))),
            QuestionPromptAction::Handled
        ));
        prompt.handle_key(key(KeyCode::PageDown));
        let rows = render(&mut prompt, 6);
        assert!(rows[4].contains("B. 123"));
        assert!(rows[5].contains(ANSWER_LABEL));
    }

    #[test]
    fn wraps_questions_and_scrolls_multiline_choices_without_losing_the_end() {
        let mut prompt = QuestionPrompt::new(
            format!("{}end", "abcdefghijklmnopqrstuv ".repeat(5)),
            vec![QuestionOption {
                label: format!("{}label-end", "中文".repeat(20)),
                description: Some(format!("{}\ndescription-end", "details ".repeat(12))),
            }],
        );
        let rows = drawn(&mut prompt);
        assert!(rows[5].contains("end"), "{rows:?}");
        assert!(rows[6].starts_with("▸ 中"), "{rows:?}");
        assert!(rows.last().unwrap().contains(OTHER_LABEL));
        for _ in 0..100 {
            prompt.handle_key(key(KeyCode::Right));
        }
        assert!(drawn(&mut prompt)[6].contains("description-end"));
        prompt.handle_key(key(KeyCode::Down));
        assert!(drawn(&mut prompt)[6].contains("中"));
        prompt.handle_key(key(KeyCode::Up));
        assert!(drawn(&mut prompt)[6].starts_with("▸ 中"));
        assert!(
            matches!(prompt.handle_key(key(KeyCode::Enter)), QuestionPromptAction::Answered(label) if label.ends_with("label-end"))
        );
    }

    #[test]
    fn paging_keeps_choices_pinned_and_resize_clamps_the_offset() {
        let mut prompt = with_options("first\nsecond\nthird\nfourth\nfifth");
        let top = render(&mut prompt, 7);
        assert!(top[0].contains("PgUp/PgDn"));
        assert!(top[1].contains("first"));
        prompt.handle_key(key(KeyCode::PageDown));
        let bottom = render(&mut prompt, 7);
        assert!(bottom[3].contains("fifth"));
        assert_eq!(bottom[4..], top[4..]);
        prompt.handle_key(key(KeyCode::PageUp));
        assert_eq!(render(&mut prompt, 7), top);
        prompt.handle_key(key(KeyCode::Up));
        assert!(render(&mut prompt, 4)[3].contains("▸ Other"));
        prompt.handle_key(key(KeyCode::PageDown));
        assert!(drawn(&mut prompt)[1].contains("first"));
    }

    #[test]
    fn enter_picks_the_selected_option() {
        let mut prompt = with_options("which database?");
        let action = prompt.handle_key(key(KeyCode::Enter));
        assert!(matches!(action, QuestionPromptAction::Answered(label) if label == "postgres"));
    }

    #[test]
    fn arrows_walk_every_row_including_other() {
        let mut prompt = with_options("which database?");
        prompt.handle_key(key(KeyCode::Down));
        let action = prompt.handle_key(key(KeyCode::Enter));
        assert!(matches!(action, QuestionPromptAction::Answered(label) if label == "sqlite"));
    }

    #[test]
    fn choosing_other_hands_over_to_the_input_box() {
        let mut prompt = with_options("which database?");
        prompt.handle_key(key(KeyCode::Down));
        prompt.handle_key(key(KeyCode::Down));
        assert!(!prompt.awaits_typed_answer());
        assert!(matches!(
            prompt.handle_key(key(KeyCode::Enter)),
            QuestionPromptAction::Handled
        ));
        assert!(prompt.awaits_typed_answer());
        assert!(matches!(
            prompt.handle_key(key(KeyCode::Char('d'))),
            QuestionPromptAction::Handled
        ));
    }

    #[test]
    fn escape_returns_from_typing_to_the_options() {
        let mut prompt = with_options("which database?");
        prompt.handle_key(key(KeyCode::Down));
        prompt.handle_key(key(KeyCode::Down));
        prompt.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            prompt.handle_key(key(KeyCode::Esc)),
            QuestionPromptAction::Handled
        ));
        assert!(!prompt.awaits_typed_answer());
    }

    #[test]
    fn escape_skips_the_question() {
        let mut prompt = with_options("which database?");
        assert!(matches!(
            prompt.handle_key(key(KeyCode::Esc)),
            QuestionPromptAction::Declined
        ));
    }

    #[test]
    fn ctrl_c_cancels_the_turn_in_either_mode() {
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        let mut prompt = with_options("which database?");
        assert!(matches!(
            prompt.handle_key(ctrl_c),
            QuestionPromptAction::Cancelled
        ));
        let mut prompt = with_options("which database?");
        prompt.handle_key(key(KeyCode::Down));
        prompt.handle_key(key(KeyCode::Down));
        prompt.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            prompt.handle_key(ctrl_c),
            QuestionPromptAction::Cancelled
        ));
    }

    #[test]
    fn a_question_without_options_starts_with_other_selected() {
        let mut prompt = without_options("what should I name it?");
        assert!(matches!(
            prompt.handle_key(key(KeyCode::Enter)),
            QuestionPromptAction::Handled
        ));
        assert!(prompt.awaits_typed_answer());
    }

    #[test]
    fn height_covers_the_question_and_every_row() {
        assert_eq!(
            with_options("which database?").height(WIDTH),
            TITLE_ROWS + 4
        );
        assert_eq!(without_options("q").height(WIDTH), TITLE_ROWS + 2);
    }

    #[test]
    fn a_long_question_is_given_the_rows_it_wraps_into() {
        let long = without_options(&long_question());
        assert_eq!(without_options("short").question_rows(WIDE), 1);
        assert!(long.question_rows(WIDE) > 1);
        assert!(long.question_rows(NARROW) > long.question_rows(WIDE));
        assert!(long.height(NARROW) > long.height(WIDE));
    }

    #[test]
    fn the_whole_question_is_drawn() {
        let mut long = without_options(&long_question());
        let rows = drawn(&mut long);
        let question: String = rows[1..=usize::from(long.question_rows(WIDTH))].join("");
        assert_eq!(
            question.split_whitespace().collect::<Vec<_>>(),
            long_question().split_whitespace().collect::<Vec<_>>(),
            "every word of the question must be visible"
        );
        assert!(
            rows.last().unwrap().contains(ANSWER_LABEL),
            "{:?}",
            rows.last()
        );
    }

    #[test]
    fn a_multi_line_question_keeps_its_lines() {
        let mut prompt = without_options("first line\nsecond line");
        let rows = drawn(&mut prompt);
        assert!(rows[1].contains("first line"), "{:?}", rows[1]);
        assert!(rows[2].contains("second line"), "{:?}", rows[2]);
    }

    #[test]
    fn selected_row_is_visible_in_the_options_block() {
        let mut prompt = with_options("which database?");
        prompt.handle_key(key(KeyCode::Down));
        prompt.handle_key(key(KeyCode::Down));
        let rows = drawn(&mut prompt);
        let option_row = usize::from(TITLE_ROWS + prompt.question_rows(WIDTH));
        assert!(rows[0].contains(TITLE), "{:?}", rows[0]);
        assert!(rows[1].contains("which database?"), "{:?}", rows[1]);
        assert!(
            rows[option_row].contains("postgres"),
            "{:?}",
            rows[option_row]
        );
        assert!(!rows[option_row].contains(list::SELECTED_MARK));
        let other_row = option_row + 2;
        assert!(
            rows[other_row].contains(&format!("{}{OTHER_LABEL}", list::SELECTED_MARK)),
            "{:?}",
            rows[other_row]
        );
    }
}
