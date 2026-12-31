pub(super) mod agents;
pub(super) mod choice_popup;
pub(super) mod file_mention_popup;
pub(super) mod input;
pub(super) mod list;
pub(super) mod model_picker;
pub(super) mod question_prompt;
pub(super) mod queue;
pub(super) mod scrollable_text;
pub(super) mod setup_wizard;
pub(super) mod slash_command_popup;
pub(super) mod status;
pub(super) mod todos;
pub(super) mod transcript;

#[cfg(test)]
pub(crate) mod test {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::{Frame, Terminal, backend::TestBackend};

    pub(crate) fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    pub(crate) fn render(
        width: u16,
        height: u16,
        draw: impl FnOnce(&mut Frame<'_>),
    ) -> Terminal<TestBackend> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(draw).unwrap();
        terminal
    }

    pub(crate) fn buffer_text(buf: &ratatui::buffer::Buffer) -> String {
        buf.content().iter().map(|cell| cell.symbol()).collect()
    }

    pub(crate) fn screen_row(terminal: &Terminal<TestBackend>, y: u16) -> String {
        let buffer = terminal.backend().buffer();
        (0..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol())
            .collect()
    }

    pub(crate) fn screen(terminal: &Terminal<TestBackend>) -> Vec<String> {
        (0..terminal.backend().buffer().area.height)
            .map(|y| screen_row(terminal, y))
            .collect()
    }
}
