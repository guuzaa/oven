use std::borrow::Cow;
use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use oven_app::AgentMode;
use oven_app::AppLevels;
use oven_app::FileMentions;
use oven_app::ProviderView;
use oven_app::keybindings::Shortcut;
use ratatui::Frame;
use ratatui::buffer::CellDiffOption;
use ratatui::layout::Rect;
use ratatui::layout::{Constraint, Direction, Layout, Position};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use tui_textarea::{CursorMove, CursorRenderMode, TextArea, WrapMode};
use unicode_width::UnicodeWidthStr;

const PROMPT_COLS: u16 = 2;
const MAX_INPUT_ROWS: u16 = 8;
const BORDER_COLS: u16 = 2;
const BORDER_ROWS: u16 = 2;
const WHEEL_SCROLL_ROWS: u8 = 1;

use super::file_mention_popup::{FileMentionPopup, FileMentionPopupAction};
use super::model_picker::{ModelPicker, ModelPickerAction};
use super::setup_wizard::{SetupWizard, SetupWizardAction};
use super::slash_command_popup::{SlashCommandPopup, SlashCommandPopupAction};
use crate::core::component::{Action, KeyResult, State};
use crate::core::hint;
use crate::core::shell;
use crate::core::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overlay {
    None,
    Slash,
    Mention,
    Model,
    Setup,
}

mod inline;

pub struct InputView {
    attachments: Vec<inline::Attachment>,
    textarea: TextArea<'static>,
    slash_command: SlashCommandPopup,
    file_mention: FileMentionPopup,
    model_picker: ModelPicker,
    setup: SetupWizard,
    root: PathBuf,
    mentions: Option<FileMentions>,
    restricted: bool,
    area: Rect,
}

impl InputView {
    pub fn new(commands: Vec<(String, String)>, provider: ProviderView) -> Self {
        Self {
            attachments: Vec::new(),
            textarea: new_textarea(),
            slash_command: SlashCommandPopup::new(commands),
            file_mention: FileMentionPopup::new(),
            model_picker: ModelPicker::new(Vec::new()),
            setup: SetupWizard::new(provider),
            root: PathBuf::new(),
            mentions: None,
            restricted: false,
            area: Rect::default(),
        }
    }

    pub(crate) fn update_commands(&mut self, commands: Vec<(String, String)>) {
        self.slash_command = SlashCommandPopup::new(commands);
        self.slash_command
            .offer_effort(self.model_picker.adjustable());
        self.refresh_popups();
    }

    pub fn with_root(mut self, root: impl AsRef<Path>) -> Self {
        self.root = root.as_ref().to_path_buf();
        self
    }

    /// Follows the providers and models the app reports.
    pub fn sync(&mut self, levels: &AppLevels) {
        if self.restricted != levels.permissions.settings.guard_context() {
            self.restricted = levels.permissions.settings.guard_context();
            self.mentions = None;
            self.file_mention.close();
        }
        self.model_picker.update_models(&levels.models);
        self.model_picker.sync_active(levels);
        self.slash_command
            .offer_effort(self.model_picker.adjustable());
        self.setup.set_current(&levels.provider);
        self.setup.set_configured(&levels.configured_providers);
    }

    #[cfg(test)]
    pub(crate) fn with_files(mut self, files: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.mentions = Some(FileMentions::from_files(files));
        self
    }

    pub fn height(&mut self, area_width: u16) -> u16 {
        composer_height(&mut self.textarea, area_width)
    }

    pub fn clear(&mut self) {
        self.attachments.clear();
        self.textarea = new_textarea();
        self.close_popups();
        self.model_picker.close();
        self.setup.close();
    }

    /// Closes the completion popups, leaving the typed text alone: the composer
    /// is answering a question, so nothing it holds may be completed into.
    pub(crate) fn close_popups(&mut self) {
        self.slash_command.close();
        self.file_mention.close();
    }

    pub fn overlay(&self) -> Overlay {
        if self.setup.is_open() {
            Overlay::Setup
        } else if self.model_picker.is_open() {
            Overlay::Model
        } else if self.slash_command.is_open() {
            Overlay::Slash
        } else if self.file_mention.is_open() {
            Overlay::Mention
        } else {
            Overlay::None
        }
    }

    pub fn overlay_height(&self) -> u16 {
        match self.overlay() {
            Overlay::None => 0,
            Overlay::Setup => self.setup.height(),
            Overlay::Model => self.model_picker.height(),
            Overlay::Slash => self.slash_command.height(),
            Overlay::Mention => self.file_mention.height(),
        }
    }

    /// The keys the open popup answers, so the composer can state them on its
    /// own border instead of the popup borrowing a row.
    pub(crate) fn overlay_hint(&self) -> Option<&'static str> {
        match self.overlay() {
            Overlay::None => None,
            Overlay::Setup => Some(self.setup.hint()),
            Overlay::Model => Some(self.model_picker.hint()),
            Overlay::Slash => Some(self.slash_command.hint()),
            Overlay::Mention => Some(self.file_mention.hint()),
        }
    }

    pub fn draw_overlay(&mut self, f: &mut Frame<'_>, area: Rect, app: &oven_app::App) {
        match self.overlay() {
            Overlay::None => {}
            Overlay::Setup => self.setup.draw(f, area),
            Overlay::Model => self.model_picker.draw(f, area, app),
            Overlay::Slash => self.slash_command.draw(f, area),
            Overlay::Mention => self.file_mention.draw(f, area),
        }
    }

    pub(crate) fn draw_composer(
        &mut self,
        f: &mut Frame<'_>,
        area: Rect,
        state: &State,
        hint: Option<&str>,
        activity: Option<Line<'static>>,
        armed: bool,
    ) {
        self.area = area;
        let active = shell::is_active(&self.text());
        let inner = draw_composer_border(f, area, self.border_style(state, armed), hint, activity);
        let field = draw_prompt(f, inner, active);
        if self.setup.is_open() {
            draw_setup_prompt(f, field, &self.setup);
            force_repaint(f, field);
        } else {
            self.textarea.set_style(shell::text_style(active));
            self.textarea.set_cursor_line_style(Style::default());
            const GUIDE: &str = "message…  / commands · @ files";
            let placeholder = if !active
                && matches!(hint, Some(hint::IDLE | hint::REWIND))
                && GUIDE.width() <= usize::from(field.width)
            {
                GUIDE
            } else {
                shell::placeholder(active)
            };
            self.textarea.set_placeholder_text(placeholder);
            draw_field(f, field, &self.textarea);
        }
    }

    pub(crate) fn open_setup(&mut self) {
        self.setup.open();
    }

    pub(crate) fn paste(&mut self, text: &str) {
        if self.setup.is_open() {
            self.setup.paste(text);
            return;
        }
        if self.model_picker.is_open() {
            self.model_picker.paste(text);
            self.sync_picker_line();
            return;
        }
        self.edit(|area| {
            area.insert_str(normalize_pasted(text));
        });
        self.refresh_popups();
    }

    pub(crate) fn set_text(&mut self, text: &str) {
        self.attachments.clear();
        self.replace_text(text, text);
    }

    fn text(&self) -> String {
        self.textarea.lines().join("\n")
    }

    /// True when Enter would not send: the composer has no draft.
    pub(crate) fn is_blank(&self) -> bool {
        self.text().trim().is_empty()
    }

    /// Replaces the composer text, leaving the cursor at the end of
    /// `cursor_in` — the whole text when setting it, the spliced prefix when
    /// inserting a mention.
    fn replace_text(&mut self, text: &str, cursor_in: &str) {
        let lines: Vec<String> = text.split('\n').map(str::to_string).collect();
        let cursor_lines: Vec<&str> = cursor_in.split('\n').collect();
        let row = cursor_lines.len().saturating_sub(1);
        let col = cursor_lines.last().map_or(0, |l| l.chars().count());
        self.edit(|area| area.set_lines(lines, (row, col)));
        self.refresh_popups();
    }

    fn splice(&mut self, before: &str, insert: &str, after: &str) {
        let text = format!("{before}{insert}{after}");
        let cursor = format!("{before}{insert}");
        self.replace_text(&text, &cursor);
    }

    /// Mirrors the open picker's command line into the composer, so the filter
    /// being typed is visible in the input box rather than in the popup.
    fn sync_picker_line(&mut self) {
        let line = self.model_picker.line();
        self.set_text(&line);
    }

    fn refresh_popups(&mut self) {
        let text = self.text();
        if self.attachments.is_empty() {
            self.slash_command.refresh(&text);
        } else {
            self.slash_command.close();
        }
        if self.slash_command.is_open() || self.setup.is_open() || self.model_picker.is_open() {
            self.file_mention.close();
            return;
        }
        let cursor = cursor_byte(&text, self.textarea.cursor());
        if !FileMentionPopup::has_token(&text, cursor) {
            self.file_mention.close();
            return;
        }
        let created = self.mentions.is_none();
        let mentions = self
            .mentions
            .get_or_insert_with(|| FileMentions::for_session(&self.root, self.restricted));
        self.file_mention.refresh(&text, cursor, mentions, !created);
    }

    fn border_style(&self, state: &State, armed: bool) -> Style {
        if armed {
            return theme::border_alert();
        }
        if shell::is_active(&self.text()) {
            theme::shell()
        } else if matches!(state.mode, AgentMode::Plan | AgentMode::Ptc) {
            theme::mode()
        } else if state.mode == AgentMode::Ask {
            theme::ask_mode()
        } else if self.setup.is_open() || self.textarea.lines().iter().any(|line| !line.is_empty())
        {
            theme::border_active()
        } else {
            theme::border_idle()
        }
    }
}

impl InputView {
    fn submit_slash_command(&mut self, text: String) -> KeyResult {
        if self.slash_command.local_effort
            && let Some((name, args)) = slash_parts(&text)
            && name.eq_ignore_ascii_case("effort")
        {
            if args.is_empty() {
                self.model_picker.open_effort();
                self.sync_picker_line();
                return KeyResult::Handled;
            }
            let command = format!("/model {} {args}", self.model_picker.active);
            self.clear();
            return submit_command(command);
        }
        if setup_opens(&text) {
            self.setup.open();
            self.set_text("/setup ");
            return KeyResult::Action(Action::QuietSubmit(text));
        }
        // `/model` (with at most one fragment) opens the picker
        // instead of submitting; two or more args keep the manual
        // fast path. Bare `/model` still runs so the Reply
        // (current model) can show below the status bar.
        if let Some(filter) = model_filter_from(&text) {
            self.model_picker.open(&filter);
            self.sync_picker_line();
            return if filter.is_empty() {
                KeyResult::Action(Action::QuietSubmit(text))
            } else {
                KeyResult::Handled
            };
        }
        self.clear();
        submit_command(text)
    }

    #[cfg(test)]
    pub(crate) fn handle_key(&mut self, key: KeyEvent, state: &State) -> KeyResult {
        let map = oven_app::keybindings::Keymap::defaults(oven_app::keybindings::Client::Tui);
        self.handle_bound_key(key, state, crate::core::keys::action(&map, key))
    }

    pub(crate) fn handle_bound_key(
        &mut self,
        key: KeyEvent,
        state: &State,
        binding: Option<Shortcut>,
    ) -> KeyResult {
        if self.setup.is_open() {
            return match self.setup.handle_key(key) {
                SetupWizardAction::Handled => KeyResult::Handled,
                SetupWizardAction::Submit(text) => {
                    self.clear();
                    submit_command(text)
                }
                SetupWizardAction::Close => {
                    if !self.is_blank() {
                        self.set_text("/setup");
                    }
                    KeyResult::Handled
                }
            };
        }

        if self.model_picker.is_open() {
            let action = self.model_picker.handle_key(key);
            if self.model_picker.is_open() {
                self.sync_picker_line();
            }
            return match action {
                ModelPickerAction::Handled => KeyResult::Handled,
                ModelPickerAction::Submit(text) => {
                    self.clear();
                    submit_command(text)
                }
                ModelPickerAction::CloseEffort => {
                    self.set_text("/effort");
                    KeyResult::Handled
                }
                ModelPickerAction::Close => {
                    self.set_text("/model");
                    KeyResult::Handled
                }
            };
        }

        if self.slash_command.is_open()
            && let Some(action) = self.slash_command.handle_key(key)
        {
            return match action {
                SlashCommandPopupAction::Handled => KeyResult::Handled,
                SlashCommandPopupAction::Fill(text) => {
                    self.set_text(&text);
                    KeyResult::Handled
                }
                SlashCommandPopupAction::Submit(text) => self.submit_slash_command(text),
            };
        }

        if self.file_mention.is_open()
            && let Some(action) = self.file_mention.handle_key(key)
        {
            return match action {
                FileMentionPopupAction::Handled => KeyResult::Handled,
                FileMentionPopupAction::Fill {
                    before,
                    insert,
                    after,
                } => {
                    self.splice(&before, &insert, &after);
                    KeyResult::Handled
                }
            };
        }
        match binding {
            Some(Shortcut::TuiBreak) => {
                self.edit(|area| {
                    area.insert_newline();
                });
                self.refresh_popups();
                KeyResult::Handled
            }
            // The UI needs both the caption and the attachment handles. It
            // clears this draft only after accepting the submission.
            Some(Shortcut::TuiSend) if self.has_attachments() => {
                let text = self.caption();
                KeyResult::Action(if state.busy {
                    Action::Queue(text)
                } else {
                    Action::Submit(text)
                })
            }
            Some(Shortcut::TuiSend) => {
                let text = self.text().trim().to_string();
                if text.is_empty() || (shell::is_active(&text) && shell::command(&text).is_none()) {
                    return KeyResult::Handled;
                }
                let result = if state.busy && !is_model_or_setup(&text) {
                    KeyResult::Action(Action::Queue(text))
                } else {
                    submit_command(text)
                };
                self.clear();
                result
            }
            _ if key.code == KeyCode::Enter => KeyResult::Handled,
            _ => {
                self.edit(|area| {
                    area.input(key);
                });
                self.refresh_popups();
                KeyResult::Handled
            }
        }
    }

    pub(crate) fn handle_mouse(&mut self, mouse: MouseEvent, _state: &State) -> KeyResult {
        let direction = match mouse.kind {
            MouseEventKind::ScrollUp => CursorMove::Up,
            MouseEventKind::ScrollDown => CursorMove::Down,
            _ => return KeyResult::Ignored,
        };
        let in_area = self.area.contains(Position {
            x: mouse.column,
            y: mouse.row,
        });
        if !in_area || self.setup.is_open() || self.textarea.lines().len() < 2 {
            return KeyResult::Ignored;
        }
        // `CursorMove` moves by one wrapped screen row and is a no-op past
        // the first/last row, so the viewport can never scroll past the
        // actual content (unlike `TextArea::scroll`, which lets the top row
        // run past the end and leaves the box mostly blank).
        for _ in 0..WHEEL_SCROLL_ROWS {
            self.textarea.move_cursor(direction);
        }
        KeyResult::Handled
    }
}

/// A slash command split into its name and the arguments that follow it.
fn slash_parts(text: &str) -> Option<(&str, &str)> {
    let body = text.trim().strip_prefix('/')?;
    let (name, args) = body.split_once(char::is_whitespace).unwrap_or((body, ""));
    Some((name, args.trim_start()))
}

fn is_model_or_setup(text: &str) -> bool {
    slash_parts(text).is_some_and(|(name, _)| {
        name.eq_ignore_ascii_case("model") || name.eq_ignore_ascii_case("setup")
    })
}

fn setup_opens(text: &str) -> bool {
    slash_parts(text)
        .is_some_and(|(name, args)| name.eq_ignore_ascii_case("setup") && args.is_empty())
}

pub(crate) fn image_prompt(text: &str, images: &[oven_llm::ImageRef]) -> String {
    image_prompt_from(text, images, 1, "")
}

pub(crate) fn image_prompt_from(
    text: &str,
    images: &[oven_llm::ImageRef],
    start: usize,
    prefix: &str,
) -> String {
    let mut parts: Vec<_> = images
        .iter()
        .enumerate()
        .map(|(i, img)| {
            format!(
                "[{prefix}{} · {}×{} · {} KiB]",
                i + start,
                img.width,
                img.height,
                img.bytes.div_ceil(1024)
            )
        })
        .collect();
    if !text.is_empty() {
        parts.push(text.to_owned());
    }
    parts.join(" ")
}

fn submit_command(text: String) -> KeyResult {
    if is_model_or_setup(&text) {
        KeyResult::Action(Action::QuietSubmit(text))
    } else {
        KeyResult::Action(Action::Submit(text))
    }
}

pub(crate) fn display_user_input(text: &str) -> String {
    if !text.trim_start().starts_with("/setup") {
        return text.to_string();
    }
    text.split(' ')
        .map(|token| {
            token
                .strip_prefix("api_key=")
                .filter(|v| !v.is_empty())
                .map_or(token, |_| "api_key=***")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn composer_height(textarea: &mut TextArea<'_>, area_width: u16) -> u16 {
    let bordered = fits_border(Rect::new(0, 0, area_width, BORDER_ROWS + 1));
    let inner_w = if bordered {
        area_width.saturating_sub(BORDER_COLS)
    } else {
        area_width
    };
    let text_width = inner_w.saturating_sub(PROMPT_COLS);
    let rows = textarea.measure(text_width).preferred_rows;
    if bordered {
        rows.saturating_add(BORDER_ROWS)
    } else {
        rows
    }
}

fn draw_prompt(f: &mut Frame<'_>, inner: Rect, active: bool) -> Rect {
    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(PROMPT_COLS), Constraint::Min(1)])
        .split(inner);
    f.render_widget(
        Paragraph::new(Span::styled(
            shell::prompt(active),
            shell::prompt_style(active),
        )),
        chunks[0],
    );
    chunks[1]
}

fn draw_field(f: &mut Frame<'_>, field: Rect, textarea: &TextArea<'_>) {
    f.render_widget(textarea, field);
    park_caret(f, textarea.rendered_cursor_position());
    // A deleted wide glyph's trailing column is blank in both buffers, so
    // the diff skips it and the terminal keeps painting that half — a
    // white block beside the cursor. Force every composer cell out.
    force_repaint(f, field);
}

/// A question owns its reply. Commands, attachments and any pending draft
/// belong to the main composer and stay untouched while answering.
pub(crate) struct AnswerInput(TextArea<'static>);

impl AnswerInput {
    pub(crate) fn new() -> Self {
        let mut field = new_textarea();
        field.set_placeholder_text("answer…");
        Self(field)
    }

    pub(crate) fn height(&mut self, width: u16) -> u16 {
        composer_height(&mut self.0, width)
    }

    pub(crate) fn draw(&self, f: &mut Frame<'_>, area: Rect, activity: Option<Line<'static>>) {
        let inner = draw_composer_border(
            f,
            area,
            theme::border_active(),
            Some(hint::ANSWER),
            activity,
        );
        let field = draw_prompt(f, inner, false);
        draw_field(f, field, &self.0);
    }

    pub(crate) fn paste(&mut self, text: &str) {
        self.0.insert_str(normalize_pasted(text));
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> Option<String> {
        match key.code {
            KeyCode::Enter if key.modifiers.is_empty() => {
                let text = self.0.lines().join("\n");
                let answer = text.trim();
                return (!answer.is_empty()).then(|| answer.to_string());
            }
            KeyCode::Enter if key.modifiers.contains(KeyModifiers::ALT) => {
                self.0.insert_newline();
            }
            _ => {
                self.0.input(key);
            }
        }
        None
    }
}

fn draw_setup_prompt(f: &mut Frame<'_>, area: Rect, setup: &SetupWizard) {
    if area.is_empty() {
        return;
    }
    let value = setup.prompt_value();
    let caret = text_caret(area, value.as_deref().unwrap_or_default());
    let line = match value {
        Some(text) if text.width() >= usize::from(area.width) => Line::from(text).right_aligned(),
        Some(text) => Line::from(text),
        None => Line::styled(setup.prompt_hint(), theme::dim()),
    };
    let field = Rect {
        width: area.width - 1,
        ..area
    };
    f.render_widget(line, field);
    f.buffer_mut()[caret].set_style(theme::selection());
    park_caret(f, Some(caret));
}

/// A terminal draws its IME composition window — pinyin and its candidates — at
/// the hardware cursor, so the composer parks that cursor on the caret. `Ui`
/// hides it again after the frame, which keeps the caret the block the composer
/// draws. Without the park the repaint of every composer cell leaves the cursor
/// on the right edge of the box, so the composition is written there, runs off
/// the screen, and the terminal scrolls the whole UI sideways.
fn park_caret(f: &mut Frame<'_>, caret: Option<Position>) {
    if let Some(caret) = caret {
        f.set_cursor_position(caret);
    }
}

/// Caret after `text`, pinned to the last column of `area` so it stays on
/// screen when the text is clipped.
fn text_caret(area: Rect, text: &str) -> Position {
    let width = u16::try_from(text.width()).unwrap_or(area.width);
    Position {
        x: area.x + width.min(area.width.saturating_sub(1)),
        y: area.y,
    }
}

/// If `text` is a `/model` command with at most one argument (`/model` or
/// `/model <fragment>`), return the fragment to seed the picker filter with.
/// Two or more arguments return `None` so the line submits directly.
fn model_filter_from(text: &str) -> Option<String> {
    let (name, args) = slash_parts(text)?;
    if !name.eq_ignore_ascii_case("model") {
        return None;
    }
    let mut args = args.split_whitespace();
    let fragment = args.next().unwrap_or("");
    args.next().is_none().then(|| fragment.to_string())
}

fn cursor_byte(text: &str, (row, col): (usize, usize)) -> usize {
    let mut offset = 0;
    for (i, line) in text.split('\n').enumerate() {
        if i == row {
            return offset + char_index_to_byte(line, col);
        }
        offset += line.len() + 1;
    }
    text.len()
}

fn char_index_to_byte(line: &str, col: usize) -> usize {
    line.char_indices().nth(col).map_or(line.len(), |(i, _)| i)
}

pub(crate) fn fits_border(area: Rect) -> bool {
    area.height > BORDER_ROWS && area.width > PROMPT_COLS + BORDER_COLS
}

fn draw_composer_border(
    f: &mut Frame<'_>,
    area: Rect,
    style: Style,
    hint: Option<&str>,
    activity: Option<Line<'static>>,
) -> Rect {
    if !fits_border(area) {
        return area;
    }
    let mut block = Block::bordered()
        .border_type(theme::border_type())
        .border_style(style);
    if let Some(activity) = activity {
        block = block.title_top(activity);
    }
    if let Some(hint) = hint {
        let hint = hint::fit(
            hint,
            usize::from(area.width.saturating_sub(BORDER_COLS + 1)),
        );
        if !hint.is_empty() {
            let style = if style == theme::border_alert() {
                style
            } else {
                theme::dim()
            };
            let mut title = Line::from(vec![Span::raw(" "), Span::styled(hint, style)]);
            if title.width() < usize::from(area.width - BORDER_COLS) {
                title.push_span(" ");
            }
            block = block.title_bottom(title.right_aligned());
        }
    }
    let inner = block.inner(area);
    f.render_widget(block, area);
    inner
}

fn normalize_pasted(text: &str) -> Cow<'_, str> {
    if !text.contains('\r') {
        return Cow::Borrowed(text);
    }
    Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
}

fn force_repaint(f: &mut Frame<'_>, area: Rect) {
    let buf = f.buffer_mut();
    let area = area.intersection(*buf.area());
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            buf[(x, y)].set_diff_option(CellDiffOption::AlwaysUpdate);
        }
    }
}

fn new_textarea() -> TextArea<'static> {
    let mut ta = TextArea::default();
    ta.set_cursor_line_style(Style::default());
    ta.set_cursor_render_mode(CursorRenderMode::Cell);
    ta.set_placeholder_text("message…");
    ta.set_wrap_mode(WrapMode::WordOrGlyph);
    ta.set_min_rows(1);
    ta.set_max_rows(MAX_INPUT_ROWS);
    ta
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::component::idle_levels;
    use crossterm::event::KeyCode;
    use oven_app::ModelChoice;
    use oven_llm::{EffortSupport, ReasoningEffort};
    use ratatui::style::Color;

    fn commands() -> Vec<(String, String)> {
        vec![
            ("clear".into(), "Clear conversation history.".into()),
            ("exit".into(), "End the session.".into()),
            ("model".into(), "Switch model and reasoning effort.".into()),
            ("plan".into(), "Enter plan mode.".into()),
            ("setup".into(), "Configure provider.".into()),
        ]
    }

    fn models() -> Vec<ModelChoice> {
        vec![
            ModelChoice {
                supports_vision: None,
                id: "gpt-4o".into(),
                provider: "OpenAI".into(),
                effort_support: levels(&[
                    ReasoningEffort::Off,
                    ReasoningEffort::Minimal,
                    ReasoningEffort::Low,
                    ReasoningEffort::Medium,
                    ReasoningEffort::High,
                ]),
            },
            ModelChoice {
                supports_vision: None,
                id: "gpt-4o-mini".into(),
                provider: "OpenAI".into(),
                effort_support: levels(&[ReasoningEffort::Off, ReasoningEffort::Low]),
            },
            ModelChoice {
                supports_vision: None,
                id: "deepseek-chat".into(),
                provider: "DeepSeek".into(),
                effort_support: levels(&[
                    ReasoningEffort::Off,
                    ReasoningEffort::Low,
                    ReasoningEffort::High,
                    ReasoningEffort::Max,
                ]),
            },
        ]
    }

    fn levels(levels: &[ReasoningEffort]) -> EffortSupport {
        EffortSupport::Levels(std::borrow::Cow::Owned(levels.to_vec()))
    }

    fn view() -> InputView {
        let mut view = InputView::new(commands(), ProviderView::default());
        view.model_picker.update_models(&models());
        view
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn type_text(view: &mut InputView, text: &str) {
        for ch in text.chars() {
            view.handle_key(key(KeyCode::Char(ch)), &State::new());
        }
    }

    fn sample_image(color: u8) -> oven_llm::ImageRef {
        oven_app::images::from_rgba(1, 1, vec![color; 4]).unwrap()
    }

    #[test]
    fn inline_image_is_rendered_and_backspace_removes_just_the_attachment() {
        let mut view = view();
        view.paste("before");
        view.insert_image(sample_image(42));
        view.paste("after");
        let (screen, _) = render(&mut view, 48, 4, &State::new());
        assert!(screen.contains("before[image]after"), "{screen}");
        for _ in 0..5 {
            view.handle_key(key(KeyCode::Left), &State::new());
        }
        view.handle_key(key(KeyCode::Backspace), &State::new());
        assert_eq!(view.text(), "beforeafter");
        assert!(!view.has_attachments());
    }

    #[test]
    fn inline_images_move_as_units_and_keep_their_identity_after_edits() {
        let mut view = view();
        let first = sample_image(1);
        let second = sample_image(2);
        view.insert_image(second.clone());
        view.handle_key(key(KeyCode::Left), &State::new());
        view.insert_image(first.clone());
        assert_eq!(view.images().collect::<Vec<_>>(), vec![&first, &second]);
        view.handle_key(key(KeyCode::Left), &State::new());
        view.paste("中\n文");
        assert_eq!(view.text(), "中\n文[image][image]");
        view.handle_key(key(KeyCode::Delete), &State::new());
        assert_eq!(view.images().collect::<Vec<_>>(), vec![&second]);
        assert_eq!(view.caption(), "中\n文");
        view.handle_key(key(KeyCode::Right), &State::new());
        view.handle_key(key(KeyCode::Backspace), &State::new());
        assert_eq!(view.text(), "中\n文");
        assert!(!view.has_attachments());
    }

    #[test]
    fn inline_image_selection_replacement_does_not_bind_literal_tags() {
        let mut view = view();
        view.paste("[image]");
        view.insert_image(sample_image(3));
        view.paste("[clipboard]");
        assert_eq!(view.caption(), "[image][clipboard]");
        view.textarea.select_all();
        view.paste("[image]");
        assert_eq!(view.caption(), "[image]");
        assert!(!view.has_attachments());
    }

    #[test]
    fn slash_command_opens_on_slash() {
        let mut view = view();
        type_text(&mut view, "/");
        assert!(view.slash_command.is_open());
        assert_eq!(view.overlay_height(), 5);
        assert_eq!(view.overlay(), Overlay::Slash);
    }

    #[test]
    fn slash_command_filters_by_prefix() {
        let mut view = view();
        type_text(&mut view, "/c");
        assert_eq!(view.slash_command.matches(), vec![0]);
    }

    #[test]
    fn slash_command_filter_is_case_insensitive() {
        let mut view = view();
        type_text(&mut view, "/E");
        assert_eq!(view.slash_command.matches(), vec![1]);
    }

    #[test]
    fn slash_command_closes_when_slash_deleted() {
        let mut view = view();
        type_text(&mut view, "/c");
        view.handle_key(key(KeyCode::Backspace), &State::new());
        view.handle_key(key(KeyCode::Backspace), &State::new());
        assert!(!view.slash_command.is_open());
    }

    #[test]
    fn no_match_yields_empty_list() {
        let mut view = view();
        type_text(&mut view, "/nope");
        assert!(view.slash_command.matches().is_empty());
    }

    #[test]
    fn esc_closes_slash_command() {
        let mut view = view();
        type_text(&mut view, "/");
        let result = view.handle_key(key(KeyCode::Esc), &State::new());
        assert!(matches!(result, KeyResult::Handled));
        assert!(!view.slash_command.is_open());
    }

    #[test]
    fn enter_exact_match_submits() {
        let mut view = view();
        type_text(&mut view, "/exit");
        let result = view.handle_key(key(KeyCode::Enter), &State::new());
        match result {
            KeyResult::Action(Action::Submit(text)) => assert_eq!(text, "/exit"),
            _ => panic!("expected submit"),
        }
    }

    #[test]
    fn enter_with_args_preserves_them() {
        let mut view = view();
        type_text(&mut view, "/clear hi");
        let result = view.handle_key(key(KeyCode::Enter), &State::new());
        match result {
            KeyResult::Action(Action::Submit(text)) => assert_eq!(text, "/clear hi"),
            _ => panic!("expected submit"),
        }
    }

    #[test]
    fn enter_prefix_fills_command() {
        let mut view = view();
        type_text(&mut view, "/ex");
        let result = view.handle_key(key(KeyCode::Enter), &State::new());
        assert!(matches!(result, KeyResult::Handled));
        assert_eq!(view.textarea.lines()[0], "/exit ");
        assert!(view.slash_command.is_open());
    }

    #[test]
    fn tab_fills_selected() {
        let mut view = view();
        type_text(&mut view, "/c");
        let result = view.handle_key(key(KeyCode::Tab), &State::new());
        assert!(matches!(result, KeyResult::Handled));
        assert_eq!(view.textarea.lines()[0], "/clear ");
    }

    #[test]
    fn arrows_change_selection() {
        let mut view = view();
        type_text(&mut view, "/");
        assert_eq!(view.slash_command.selected_command(), Some(0));
        view.handle_key(key(KeyCode::Down), &State::new());
        assert_eq!(view.slash_command.selected_command(), Some(1));
        view.handle_key(key(KeyCode::Down), &State::new());
        assert_eq!(view.slash_command.selected_command(), Some(2));
        view.handle_key(key(KeyCode::Down), &State::new());
        assert_eq!(view.slash_command.selected_command(), Some(3));
        view.handle_key(key(KeyCode::Down), &State::new());
        assert_eq!(view.slash_command.selected_command(), Some(4));
        view.handle_key(key(KeyCode::Down), &State::new());
        assert_eq!(view.slash_command.selected_command(), Some(0));
    }

    #[test]
    fn enter_without_match_submits_typed_text() {
        let mut view = view();
        type_text(&mut view, "/nope");
        let result = view.handle_key(key(KeyCode::Enter), &State::new());
        match result {
            KeyResult::Action(Action::Submit(text)) => assert_eq!(text, "/nope"),
            _ => panic!("expected submit"),
        }
    }

    #[test]
    fn busy_allows_typing() {
        let mut view = view();
        let state = State {
            busy: true,
            ..State::new()
        };
        let result = view.handle_key(key(KeyCode::Char('x')), &state);
        assert!(matches!(result, KeyResult::Handled));
        assert_eq!(view.textarea.lines()[0], "x");
    }

    #[test]
    fn busy_enter_queues_text() {
        let mut view = view();
        type_text(&mut view, "hello");
        let state = State {
            busy: true,
            ..State::new()
        };
        let result = view.handle_key(key(KeyCode::Enter), &state);
        match result {
            KeyResult::Action(Action::Queue(text)) => assert_eq!(text, "hello"),
            _ => panic!("expected queue"),
        }
        assert!(view.textarea.lines()[0].is_empty());
    }

    #[test]
    fn busy_enter_empty_does_not_queue() {
        let mut view = view();
        let state = State {
            busy: true,
            ..State::new()
        };
        let result = view.handle_key(key(KeyCode::Enter), &state);
        assert!(matches!(result, KeyResult::Handled));
    }

    #[test]
    fn busy_alt_enter_inserts_newline() {
        let mut view = view();
        type_text(&mut view, "a");
        let state = State {
            busy: true,
            ..State::new()
        };
        let result = view.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT), &state);
        assert!(matches!(result, KeyResult::Handled));
        assert_eq!(view.textarea.lines()[0], "a");
        assert_eq!(view.textarea.lines().len(), 2);
    }

    #[test]
    fn busy_exact_slash_submits_immediately() {
        let mut view = view();
        type_text(&mut view, "/clear");
        let state = State {
            busy: true,
            ..State::new()
        };
        let result = view.handle_key(key(KeyCode::Enter), &state);
        match result {
            KeyResult::Action(Action::Submit(text)) => assert_eq!(text, "/clear"),
            _ => panic!("expected submit"),
        }
    }

    fn open_picker(view: &mut InputView) {
        type_text(view, "/model");
        view.handle_key(key(KeyCode::Enter), &State::new());
        assert!(view.model_picker.is_open());
    }

    #[test]
    fn model_picker_opens_on_enter() {
        let mut view = view();
        type_text(&mut view, "/model");
        assert!(!view.model_picker.is_open());

        let result = view.handle_key(key(KeyCode::Enter), &State::new());
        match result {
            KeyResult::Action(Action::QuietSubmit(text)) => assert_eq!(text, "/model"),
            _ => panic!("expected QuietSubmit /model"),
        }
        assert!(view.model_picker.is_open());
        assert_eq!(view.textarea.lines()[0], "/model ");
        assert_eq!(view.model_picker.matches(), vec![0, 1, 2]);
    }

    #[test]
    fn model_picker_seeds_filter_from_typed_fragment() {
        let mut view = view();
        type_text(&mut view, "/model g");
        view.handle_key(key(KeyCode::Enter), &State::new());
        assert!(view.model_picker.is_open());
        assert_eq!(view.model_picker.filter(), "g");
        assert_eq!(view.model_picker.matches(), vec![0, 1]);
    }

    #[test]
    fn model_filter_typing_and_backspace() {
        let mut view = view();
        open_picker(&mut view);
        for ch in ['d', 'e', 'e', 'p'] {
            view.handle_key(key(KeyCode::Char(ch)), &State::new());
        }
        assert_eq!(view.model_picker.filter(), "deep");
        assert_eq!(view.model_picker.matches(), vec![2]);
        assert_eq!(view.textarea.lines()[0], "/model deep");

        view.handle_key(key(KeyCode::Backspace), &State::new());
        assert_eq!(view.model_picker.filter(), "dee");
        assert_eq!(view.model_picker.matches(), vec![2]);

        for _ in 0..3 {
            view.handle_key(key(KeyCode::Backspace), &State::new());
        }
        assert_eq!(view.model_picker.filter(), "");
        assert_eq!(view.model_picker.matches(), vec![0, 1, 2]);
        assert_eq!(view.textarea.lines()[0], "/model ");
    }

    #[test]
    fn picker_tab_completes_the_highlighted_model_into_the_composer() {
        let mut view = view();
        open_picker(&mut view);
        type_text(&mut view, "deep");
        let result = view.handle_key(key(KeyCode::Tab), &State::new());
        assert!(matches!(result, KeyResult::Handled));
        assert_eq!(view.textarea.lines()[0], "/model deepseek-chat");
        assert_eq!(view.model_picker.matches(), vec![2]);
    }

    #[test]
    fn picker_mirrors_the_highlighted_effort_into_the_composer() {
        let mut view = view();
        open_picker(&mut view);
        view.handle_key(key(KeyCode::Enter), &State::new());
        assert_eq!(view.textarea.lines()[0], "/model gpt-4o");

        view.handle_key(key(KeyCode::Down), &State::new());
        assert_eq!(view.textarea.lines()[0], "/model gpt-4o default");
    }

    #[test]
    fn model_enter_advances_then_effort_submits() {
        let mut view = view();
        type_text(&mut view, "/model deep");
        view.handle_key(key(KeyCode::Enter), &State::new());
        assert!(view.model_picker.is_open());
        assert_eq!(view.model_picker.matches(), vec![2]);

        // First Enter confirms the model and advances to the effort stage.
        view.handle_key(key(KeyCode::Enter), &State::new());
        // Second Enter restores the model’s saved setting.
        let result = view.handle_key(key(KeyCode::Enter), &State::new());
        match result {
            KeyResult::Action(Action::QuietSubmit(text)) => {
                assert_eq!(text, "/model deepseek-chat");
            }
            _ => panic!("expected QuietSubmit"),
        }
        assert!(!view.model_picker.is_open());
    }

    #[test]
    fn effort_shortcut_keeps_protocol_and_preselects_effective_level() {
        let mut view = view();
        let mut state = idle_levels();
        state.model = "deepseek/deepseek-v4-flash:responses".into();
        state.reasoning_effort = Some(ReasoningEffort::Medium);
        view.sync(&state);
        type_text(&mut view, "/effort");
        view.handle_key(key(KeyCode::Enter), &State::new());
        assert_eq!(
            view.textarea.lines()[0],
            "/model deepseek/deepseek-v4-flash:responses high"
        );
        view.handle_key(key(KeyCode::Down), &State::new());
        let result = view.handle_key(key(KeyCode::Enter), &State::new());
        assert!(
            matches!(result, KeyResult::Action(Action::QuietSubmit(s)) if s == "/model deepseek/deepseek-v4-flash:responses max")
        );
        type_text(&mut view, "/effort default");
        let result = view.handle_key(key(KeyCode::Enter), &State::new());
        assert!(
            matches!(result, KeyResult::Action(Action::QuietSubmit(s)) if s == "/model deepseek/deepseek-v4-flash:responses default")
        );
    }

    #[test]
    fn effort_arrows_select_low() {
        let mut view = view();
        type_text(&mut view, "/model deep");
        view.handle_key(key(KeyCode::Enter), &State::new());
        view.handle_key(key(KeyCode::Enter), &State::new());
        for _ in 0..3 {
            view.handle_key(key(KeyCode::Down), &State::new());
        }
        let result = view.handle_key(key(KeyCode::Enter), &State::new());
        match result {
            KeyResult::Action(Action::QuietSubmit(text)) => {
                assert_eq!(text, "/model deepseek-chat low");
            }
            _ => panic!("expected QuietSubmit"),
        }
    }

    #[test]
    fn effort_keep_current_submits_without_effort() {
        let mut view = view();
        open_picker(&mut view);
        view.handle_key(key(KeyCode::Enter), &State::new());
        let result = view.handle_key(key(KeyCode::Enter), &State::new());
        match result {
            KeyResult::Action(Action::QuietSubmit(text)) => assert_eq!(text, "/model gpt-4o"),
            _ => panic!("expected QuietSubmit"),
        }
    }

    #[test]
    fn effort_esc_returns_to_model_stage() {
        let mut view = view();
        open_picker(&mut view);
        view.handle_key(key(KeyCode::Enter), &State::new());
        let result = view.handle_key(key(KeyCode::Esc), &State::new());
        assert!(matches!(result, KeyResult::Handled));
        assert!(view.model_picker.is_open());
        assert_eq!(view.model_picker.matches(), vec![0, 1, 2]);
    }

    #[test]
    fn esc_closes_picker_and_restores_input() {
        let mut view = view();
        open_picker(&mut view);
        let result = view.handle_key(key(KeyCode::Esc), &State::new());
        assert!(matches!(result, KeyResult::Handled));
        assert!(!view.model_picker.is_open());
        assert_eq!(view.textarea.lines()[0], "/model");
    }

    #[test]
    fn manual_fast_path_submits_without_picker() {
        let mut view = view();
        type_text(&mut view, "/model gpt-4o high");
        let result = view.handle_key(key(KeyCode::Enter), &State::new());
        match result {
            KeyResult::Action(Action::QuietSubmit(text)) => {
                assert_eq!(text, "/model gpt-4o high");
            }
            _ => panic!("expected QuietSubmit"),
        }
        assert!(!view.model_picker.is_open());
    }

    #[test]
    fn update_models_refreshes_picker() {
        let mut view = InputView::new(commands(), ProviderView::default());
        view.sync(&AppLevels {
            models: vec![ModelChoice {
                supports_vision: None,
                id: "kimi-k2".into(),
                provider: "Moonshot".into(),
                effort_support: EffortSupport::Unknown,
            }],
            ..idle_levels()
        });
        type_text(&mut view, "/model");
        view.handle_key(key(KeyCode::Enter), &State::new());
        assert_eq!(view.model_picker.matches(), vec![0]);
    }

    #[test]
    fn set_text_replaces_single_line_and_places_cursor() {
        let mut view = view();
        type_text(&mut view, "draft");
        view.set_text("hello");
        assert_eq!(view.textarea.lines()[0], "hello");
        assert_eq!(view.textarea.cursor(), (0, 5));
    }

    #[test]
    fn set_text_supports_multiline() {
        let mut view = view();
        view.set_text("line one\nline two");
        assert_eq!(view.textarea.lines(), &["line one", "line two"]);
        assert_eq!(view.textarea.cursor(), (1, 8));
    }

    #[test]
    fn paste_normalizes_line_endings() {
        for (src, expected) in [
            ("a\nb", ["a", "b"].as_slice()),
            ("a\r\nb", ["a", "b"].as_slice()),
            ("a\rb", ["a", "b"].as_slice()),
            ("a\n\nb", ["a", "", "b"].as_slice()),
        ] {
            let mut view = view();
            view.paste(src);
            assert_eq!(view.textarea.lines(), expected, "{src:?}");
        }
    }

    #[test]
    fn syncing_state_does_not_touch_the_draft() {
        let mut view = view();
        type_text(&mut view, "draft");
        view.sync(&idle_levels());
        assert_eq!(view.textarea.lines()[0], "draft");
    }

    #[test]
    fn setup_wizard_opens_on_enter() {
        let mut view = view();
        type_text(&mut view, "/setup");
        let result = view.handle_key(key(KeyCode::Enter), &State::new());
        match result {
            KeyResult::Action(Action::QuietSubmit(text)) => assert_eq!(text, "/setup"),
            _ => panic!("expected QuietSubmit /setup"),
        }
        assert!(view.setup.is_open());
        assert_eq!(view.textarea.lines()[0], "/setup ");
    }

    #[test]
    fn open_setup_opens_wizard() {
        let mut view = view();
        view.open_setup();
        assert!(view.setup.is_open());
        view.handle_key(key(KeyCode::Esc), &State::new());
        assert!(view.is_blank());
        assert_eq!(view.overlay(), Overlay::None);
    }

    #[test]
    fn setup_with_args_submits_without_wizard() {
        let mut view = view();
        type_text(&mut view, "/setup name=deepseek");
        let result = view.handle_key(key(KeyCode::Enter), &State::new());
        match result {
            KeyResult::Action(Action::QuietSubmit(text)) => {
                assert_eq!(text, "/setup name=deepseek");
            }
            _ => panic!("expected QuietSubmit"),
        }
        assert!(!view.setup.is_open());
    }

    #[test]
    fn setup_esc_closes_and_restores_input() {
        let mut view = view();
        type_text(&mut view, "/setup");
        view.handle_key(key(KeyCode::Enter), &State::new());
        let result = view.handle_key(key(KeyCode::Esc), &State::new());
        assert!(matches!(result, KeyResult::Handled));
        assert!(!view.setup.is_open());
        assert_eq!(view.textarea.lines()[0], "/setup");
    }

    #[test]
    fn model_and_setup_are_silent_slash_commands() {
        assert!(is_model_or_setup("/model"));
        assert!(is_model_or_setup("/MODEL gpt-4o"));
        assert!(is_model_or_setup("/setup name=x"));
        assert!(!is_model_or_setup("/clear"));
        assert!(!is_model_or_setup("hello"));
    }

    #[test]
    fn busy_model_submits_quietly_without_queue() {
        let mut view = view();
        type_text(&mut view, "/model gpt-4o high");
        let result = view.handle_key(
            key(KeyCode::Enter),
            &State {
                busy: true,
                ..State::new()
            },
        );
        match result {
            KeyResult::Action(Action::QuietSubmit(text)) => {
                assert_eq!(text, "/model gpt-4o high");
            }
            _ => panic!("expected QuietSubmit"),
        }
    }

    #[test]
    fn display_user_input_redacts_api_key() {
        assert_eq!(
            display_user_input("/setup name=deepseek api_key=sk-secret"),
            "/setup name=deepseek api_key=***"
        );
        assert_eq!(display_user_input("hello"), "hello");
    }

    #[test]
    fn height_includes_border_when_empty() {
        let mut view = view();
        assert_eq!(view.height(80), 1 + BORDER_ROWS);
    }

    #[test]
    fn height_grows_when_line_wraps() {
        let mut view = view();
        type_text(&mut view, &"x".repeat(20));
        assert_eq!(view.height(12), 3 + BORDER_ROWS);
        assert_eq!(view.height(22), 2 + BORDER_ROWS);
        assert_eq!(view.height(24), 1 + BORDER_ROWS);
    }

    #[test]
    fn height_counts_hard_newlines() {
        let mut view = view();
        view.set_text("a\nb\nc");
        assert_eq!(view.height(80), 3 + BORDER_ROWS);
    }

    #[test]
    fn height_clamps_to_max_rows() {
        let mut view = view();
        view.set_text(
            &(0..20)
                .map(|i| format!("line{i}"))
                .collect::<Vec<_>>()
                .join("\n"),
        );
        assert_eq!(view.height(80), MAX_INPUT_ROWS + BORDER_ROWS);
    }

    #[test]
    fn height_wraps_wide_chars() {
        let mut view = view();
        type_text(&mut view, &"你".repeat(10));
        assert_eq!(view.height(12), 3 + BORDER_ROWS);
        assert_eq!(view.height(22), 2 + BORDER_ROWS);
        assert_eq!(view.height(24), 1 + BORDER_ROWS);
    }

    #[test]
    fn height_skips_border_when_too_narrow() {
        let mut view = view();
        assert_eq!(view.height(PROMPT_COLS + BORDER_COLS), 1);
    }

    fn mention_view() -> InputView {
        view().with_files(["README.md", "src/app.rs", "src/lib.rs"])
    }

    #[test]
    fn cursor_byte_uses_char_index_not_width() {
        for (text, at_end) in [
            ("hello", 5),
            ("你好 @", 4),
            ("こんにちは @", 7),
            ("¿dónde está @", 13),
        ] {
            assert_eq!(cursor_byte(text, (0, at_end)), text.len(), "{text}");
        }
        assert_eq!(cursor_byte("你好 @", (0, 3)), "你好 ".len());
        assert_eq!(cursor_byte("こんにちは @", (0, 6)), "こんにちは ".len());
        assert_eq!(cursor_byte("niño @", (0, 5)), "niño ".len());
    }

    #[test]
    fn mention_opens_on_at() {
        let mut view = mention_view();
        type_text(&mut view, "@");
        assert!(view.file_mention.is_open());
        assert_eq!(view.overlay(), Overlay::Mention);
        assert_eq!(view.overlay_height(), 3);
    }

    #[test]
    fn mention_opens_after_non_ascii_and_space() {
        for typed in ["你好 @", "こんにちは @", "¿dónde está @"] {
            let mut view = mention_view();
            type_text(&mut view, typed);
            assert!(view.file_mention.is_open(), "{typed}");
            assert_eq!(view.overlay(), Overlay::Mention, "{typed}");
            assert_eq!(
                view.textarea.cursor(),
                (0, typed.chars().count()),
                "{typed}"
            );
        }
    }

    #[test]
    fn mention_fill_keeps_non_ascii_prefix() {
        for (typed, filled) in [
            ("看看 @li", "看看 @src/lib.rs "),
            ("見て @li", "見て @src/lib.rs "),
            ("añade @li", "añade @src/lib.rs "),
        ] {
            let mut view = mention_view();
            type_text(&mut view, typed);
            view.handle_key(key(KeyCode::Tab), &State::new());
            assert_eq!(view.textarea.lines()[0], filled, "{typed}");
            assert_eq!(
                view.textarea.cursor(),
                (0, filled.chars().count()),
                "{typed}"
            );
        }
    }

    #[test]
    fn mention_filters_by_query() {
        let mut view = mention_view();
        type_text(&mut view, "@lib");
        assert_eq!(view.file_mention.matches(), &["src/lib.rs"]);
    }

    #[test]
    fn mention_tab_fills_selected() {
        let mut view = mention_view();
        type_text(&mut view, "see @li");
        let result = view.handle_key(key(KeyCode::Tab), &State::new());
        assert!(matches!(result, KeyResult::Handled));
        assert_eq!(view.textarea.lines()[0], "see @src/lib.rs ");
        assert!(!view.file_mention.is_open());
    }

    #[test]
    fn mention_fill_keeps_trailing_text() {
        let mut view = mention_view();
        type_text(&mut view, "see @li please");
        for _ in 0.." please".len() {
            view.handle_key(key(KeyCode::Left), &State::new());
        }
        assert!(view.file_mention.is_open());
        view.handle_key(key(KeyCode::Tab), &State::new());
        assert_eq!(view.textarea.lines()[0], "see @src/lib.rs please");
    }

    #[test]
    fn mention_esc_closes() {
        let mut view = mention_view();
        type_text(&mut view, "@");
        let result = view.handle_key(key(KeyCode::Esc), &State::new());
        assert!(matches!(result, KeyResult::Handled));
        assert!(!view.file_mention.is_open());
        assert_eq!(view.textarea.lines()[0], "@");
    }

    #[test]
    fn mention_closes_when_at_deleted() {
        let mut view = mention_view();
        type_text(&mut view, "@l");
        view.handle_key(key(KeyCode::Backspace), &State::new());
        view.handle_key(key(KeyCode::Backspace), &State::new());
        assert!(!view.file_mention.is_open());
    }

    #[test]
    fn slash_takes_priority_over_mention() {
        let mut view = mention_view();
        type_text(&mut view, "/");
        assert_eq!(view.overlay(), Overlay::Slash);
        assert!(!view.file_mention.is_open());
    }

    #[test]
    fn email_does_not_open_mention() {
        let mut view = mention_view();
        type_text(&mut view, "foo@bar");
        assert!(!view.file_mention.is_open());
        assert_eq!(view.overlay(), Overlay::None);
    }

    #[test]
    fn mention_enter_prefix_fills() {
        let mut view = mention_view();
        type_text(&mut view, "@li");
        let result = view.handle_key(key(KeyCode::Enter), &State::new());
        assert!(matches!(result, KeyResult::Handled));
        assert_eq!(view.textarea.lines()[0], "@src/lib.rs ");
    }

    #[test]
    fn mention_enter_exact_submits() {
        let mut view = mention_view();
        type_text(&mut view, "@src/lib.rs");
        let result = view.handle_key(key(KeyCode::Enter), &State::new());
        match result {
            KeyResult::Action(Action::Submit(text)) => assert_eq!(text, "@src/lib.rs"),
            _ => panic!("expected submit"),
        }
    }

    #[test]
    fn mention_directory_stays_open_for_drill_down() {
        let mut view = view().with_files(["docs/", "docs/guide.md", "src/lib.rs"]);
        type_text(&mut view, "@do");
        view.handle_key(key(KeyCode::Tab), &State::new());
        assert_eq!(view.textarea.lines()[0], "@docs/");
        assert!(view.file_mention.is_open());

        type_text(&mut view, "gu");
        assert_eq!(view.file_mention.matches()[0], "docs/guide.md");
        view.handle_key(key(KeyCode::Tab), &State::new());
        assert_eq!(view.textarea.lines()[0], "@docs/guide.md ");
    }

    #[test]
    fn mention_enter_fills_directory_without_submitting() {
        let mut view = view().with_files(["docs/", "docs/guide.md"]);
        type_text(&mut view, "@do");
        let result = view.handle_key(key(KeyCode::Enter), &State::new());
        assert!(matches!(result, KeyResult::Handled));
        assert_eq!(view.textarea.lines()[0], "@docs/");
    }

    #[test]
    fn mention_arrows_change_selection() {
        let mut view = mention_view();
        type_text(&mut view, "@");
        assert_eq!(view.file_mention.matches()[0], "README.md");
        view.handle_key(key(KeyCode::Down), &State::new());
        view.handle_key(key(KeyCode::Tab), &State::new());
        assert_eq!(view.textarea.lines()[0], "@src/app.rs ");
    }

    fn render(
        view: &mut InputView,
        width: u16,
        height: u16,
        state: &State,
    ) -> (String, ratatui::buffer::Buffer) {
        render_with(view, width, height, state, false)
    }

    fn render_with(
        view: &mut InputView,
        width: u16,
        height: u16,
        state: &State,
        armed: bool,
    ) -> (String, ratatui::buffer::Buffer) {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| {
                view.draw_composer(f, f.area(), state, None, None, armed);
            })
            .unwrap();
        let buf = terminal.backend().buffer().clone();
        let mut out = String::new();
        for y in 0..height {
            for x in 0..width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        (out, buf)
    }

    /// Draws on one terminal and reports where its hardware cursor sits, which
    /// is where a terminal puts the IME composition window.
    fn cursor_position(view: &mut InputView, width: u16, height: u16, state: &State) -> Position {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|f| view.draw_composer(f, f.area(), state, None, None, false))
            .unwrap();
        terminal.backend().cursor_position()
    }

    #[test]
    fn draw_paints_rounded_border_around_prompt() {
        let mut view = view();
        let (out, buf) = render(&mut view, 40, 3, &State::new());
        assert_eq!(buf[(0, 0)].symbol(), "╭", "{out}");
        assert_eq!(buf[(39, 0)].symbol(), "╮", "{out}");
        assert_eq!(buf[(0, 2)].symbol(), "╰", "{out}");
        assert_eq!(buf[(39, 2)].symbol(), "╯", "{out}");
        assert!(out.contains("›"), "{out}");
        assert_eq!(buf[(0, 0)].style().fg, theme::border_idle().fg);
    }

    #[test]
    fn draw_keeps_slash_completion_outside_the_box() {
        let mut view = view();
        type_text(&mut view, "/");
        assert_eq!(view.overlay(), Overlay::Slash);
        let (out, _) = render(&mut view, 40, 3, &State::new());
        assert!(out.contains("/"), "{out}");
        assert!(
            !out.contains("exit") && !out.contains("End the session"),
            "slash popup must not paint inside the input box: {out}"
        );
    }

    #[test]
    fn the_composer_states_its_keys_on_the_bottom_border() {
        const HINT: &str = "enter send · shift-tab mode";
        let mut view = view();
        let state = State::new();
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let mut terminal = Terminal::new(TestBackend::new(40, 3)).unwrap();
        terminal
            .draw(|f| view.draw_composer(f, f.area(), &state, Some(HINT), None, false))
            .unwrap();
        let bottom = |y| {
            (0..40)
                .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                .collect::<String>()
        };
        assert!(bottom(2).contains(HINT), "{:?}", bottom(2));
        assert_eq!(bottom(2).trim_matches(['╰', '╯', '─', ' ']), HINT);
        assert!(!bottom(0).contains(HINT), "{:?}", bottom(0));
    }

    #[test]
    fn draw_drops_border_when_height_is_one() {
        let mut view = view();
        let (out, buf) = render(&mut view, 40, 1, &State::new());
        assert_ne!(buf[(0, 0)].symbol(), "╭", "{out}");
        assert!(out.contains("›"), "{out}");
    }

    #[test]
    fn busy_does_not_change_empty_border() {
        let mut view = view();
        let busy = State {
            busy: true,
            frame: 0,
            ..State::new()
        };
        let (_, buf) = render(&mut view, 40, 3, &busy);
        assert_eq!(buf[(0, 0)].style().fg, theme::border_idle().fg);
    }

    #[test]
    fn typed_text_keeps_active_border_while_busy() {
        let mut view = view();
        type_text(&mut view, "hello");
        let busy = State {
            busy: true,
            ..State::new()
        };
        let (out, buf) = render(&mut view, 40, 3, &busy);
        assert_eq!(buf[(0, 0)].style().fg, theme::border_active().fg);
        assert!(out.contains('›'), "{out}");
        assert!(!out.contains('⋅'), "{out}");
    }

    #[test]
    fn plan_and_ask_modes_use_distinct_border_colors() {
        let mut view = view();
        let (_, idle) = render(&mut view, 40, 3, &State::new());
        assert_eq!(idle[(0, 0)].style().fg, theme::border_idle().fg);

        let plan = State {
            mode: AgentMode::Plan,
            ..State::new()
        };
        let (_, buf) = render(&mut view, 40, 3, &plan);
        assert_eq!(buf[(0, 0)].style().fg, theme::mode().fg);

        let busy_plan = State {
            busy: true,
            mode: AgentMode::Plan,
            ..State::new()
        };
        let (_, buf) = render(&mut view, 40, 3, &busy_plan);
        assert_eq!(buf[(0, 0)].style().fg, theme::mode().fg);

        let ask = State {
            mode: AgentMode::Ask,
            ..State::new()
        };
        let (_, buf) = render(&mut view, 40, 3, &ask);
        assert_eq!(buf[(0, 0)].style().fg, theme::ask_mode().fg);
    }

    #[test]
    fn an_armed_esc_turns_the_border_red() {
        let mut view = view();
        let (_, buf) = render_with(&mut view, 40, 3, &State::new(), true);
        let color = buf[(0, 0)].style().fg;
        assert_eq!(
            color,
            Some(Color::Red),
            "the armed border is red: {color:?}"
        );
    }

    #[test]
    fn bang_uses_shell_border_and_prompt() {
        let mut view = view();
        type_text(&mut view, "!");
        assert_eq!(view.overlay(), Overlay::None);
        let (out, buf) = render(&mut view, 40, 3, &State::new());
        assert_eq!(buf[(0, 0)].style().fg, theme::shell().fg);
        assert!(out.contains('$'), "{out}");
    }

    #[test]
    fn deleting_wide_chars_repaints_the_trailing_column() {
        let mut view = view();
        type_text(&mut view, "你好");
        let (_, before) = render(&mut view, 40, 3, &State::new());
        // Border (1) + prompt (2). "你好" occupies four columns, then the cursor.
        const TEXT_X: u16 = 1 + PROMPT_COLS;
        assert_eq!(before[(TEXT_X, 1)].symbol(), "你");
        assert_eq!(before[(TEXT_X + 2, 1)].symbol(), "好");

        view.handle_key(key(KeyCode::Backspace), &State::new());
        let (_, after) = render(&mut view, 40, 3, &State::new());
        assert_eq!(after[(TEXT_X, 1)].symbol(), "你");
        assert_eq!(after[(TEXT_X + 2, 1)].symbol(), " ");
        // The column "好" used to cover must be sent even though it is blank
        // in both frames; otherwise the terminal keeps the right half.
        assert_eq!(
            after[(TEXT_X + 3, 1)].diff_option,
            CellDiffOption::AlwaysUpdate
        );
        assert_eq!(after[(TEXT_X + 3, 1)].symbol(), " ");
    }

    #[test]
    fn composing_text_anchors_the_terminal_cursor_on_the_caret() {
        let mut view = view();
        type_text(&mut view, "你好");
        // Border (1) + prompt (2); both glyphs cover four columns.
        const CARET_X: u16 = 1 + PROMPT_COLS + 4;
        assert_eq!(
            cursor_position(&mut view, 40, 3, &State::new()),
            Position::new(CARET_X, 1)
        );

        view.handle_key(key(KeyCode::Backspace), &State::new());
        assert_eq!(
            cursor_position(&mut view, 40, 3, &State::new()),
            Position::new(CARET_X - 2, 1)
        );
    }

    #[test]
    fn empty_composer_parks_the_terminal_cursor_at_the_text_start() {
        let mut view = view();
        assert_eq!(
            cursor_position(&mut view, 40, 3, &State::new()),
            Position::new(1 + PROMPT_COLS, 1)
        );
    }

    #[test]
    fn deleting_bang_restores_idle_border() {
        let mut view = view();
        type_text(&mut view, "!");
        view.handle_key(key(KeyCode::Backspace), &State::new());
        let (out, buf) = render(&mut view, 40, 3, &State::new());
        assert_eq!(buf[(0, 0)].style().fg, theme::border_idle().fg);
        assert!(out.contains('›'), "{out}");
    }

    #[test]
    fn bang_wins_over_plan_mode_border() {
        let mut view = view();
        type_text(&mut view, "!ls");
        let plan = State {
            mode: AgentMode::Plan,
            ..State::new()
        };
        let (_, buf) = render(&mut view, 40, 3, &plan);
        assert_eq!(buf[(0, 0)].style().fg, theme::shell().fg);
    }

    #[test]
    fn empty_bang_does_not_submit() {
        let mut view = view();
        type_text(&mut view, "!");
        let result = view.handle_key(key(KeyCode::Enter), &State::new());
        assert!(matches!(result, KeyResult::Handled));
        assert_eq!(view.textarea.lines()[0], "!");
    }

    #[test]
    fn bang_command_submits() {
        let mut view = view();
        type_text(&mut view, "!ls");
        let result = view.handle_key(key(KeyCode::Enter), &State::new());
        match result {
            KeyResult::Action(Action::Submit(text)) => assert_eq!(text, "!ls"),
            _ => panic!("expected submit"),
        }
    }

    fn wheel(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    fn multiline_view(lines: usize) -> InputView {
        let mut view = view();
        let text: Vec<String> = (0..lines).map(|i| format!("line{i}")).collect();
        view.set_text(&text.join("\n"));
        view
    }

    /// Content area is 3 rows tall (5 - 2 border rows) for these tests.
    const CONTENT_ROWS: usize = 3;

    #[test]
    fn wheel_scroll_up_reveals_earlier_lines_past_the_window() {
        let mut view = multiline_view(12);
        let (out, _) = render(&mut view, 40, 5, &State::new());
        assert!(out.contains("line11"), "{out}");
        assert!(!out.contains("line8"), "{out}");

        // The cursor starts pinned to the bottom edge of the window, so it
        // takes `CONTENT_ROWS` ticks to push it out the top and shift the
        // view.
        for _ in 0..CONTENT_ROWS {
            let result = view.handle_mouse(wheel(MouseEventKind::ScrollUp, 5, 2), &State::new());
            assert!(matches!(result, KeyResult::Handled));
        }
        let (out, _) = render(&mut view, 40, 5, &State::new());
        assert!(out.contains("line8"), "{out}");
        assert!(!out.contains("line11"), "{out}");
    }

    #[test]
    fn wheel_scroll_down_at_bottom_does_not_blank_the_box() {
        let mut view = multiline_view(12);
        let (before, _) = render(&mut view, 40, 5, &State::new());
        assert!(before.contains("line11"), "{before}");

        for _ in 0..5 {
            let result = view.handle_mouse(wheel(MouseEventKind::ScrollDown, 5, 2), &State::new());
            assert!(matches!(result, KeyResult::Handled));
        }
        let (after, _) = render(&mut view, 40, 5, &State::new());
        assert_eq!(
            before, after,
            "scrolling past the last line must be a no-op"
        );
    }

    #[test]
    fn wheel_scroll_up_at_top_does_not_blank_the_box() {
        let mut view = multiline_view(12);
        render(&mut view, 40, 5, &State::new());
        for _ in 0..20 {
            view.handle_mouse(wheel(MouseEventKind::ScrollUp, 5, 2), &State::new());
        }
        let (top, _) = render(&mut view, 40, 5, &State::new());
        assert!(top.contains("line0"), "{top}");
        assert!(top.contains("line2"), "{top}");

        let result = view.handle_mouse(wheel(MouseEventKind::ScrollUp, 5, 2), &State::new());
        assert!(matches!(result, KeyResult::Handled));
        let (after, _) = render(&mut view, 40, 5, &State::new());
        assert_eq!(top, after, "scrolling past the first line must be a no-op");
    }

    #[test]
    fn wheel_ignored_on_single_line() {
        let mut view = view();
        type_text(&mut view, "hello");
        render(&mut view, 40, 3, &State::new());
        let result = view.handle_mouse(wheel(MouseEventKind::ScrollUp, 5, 1), &State::new());
        assert!(matches!(result, KeyResult::Ignored));
    }

    #[test]
    fn wheel_outside_area_is_ignored() {
        let mut view = multiline_view(12);
        render(&mut view, 40, 5, &State::new());
        let result = view.handle_mouse(wheel(MouseEventKind::ScrollUp, 5, 20), &State::new());
        assert!(matches!(result, KeyResult::Ignored));
    }

    #[test]
    fn wheel_ignored_while_setup_open() {
        let mut view = multiline_view(12);
        view.open_setup();
        render(&mut view, 40, 5, &State::new());
        let result = view.handle_mouse(wheel(MouseEventKind::ScrollUp, 5, 2), &State::new());
        assert!(matches!(result, KeyResult::Ignored));
    }

    #[test]
    fn non_wheel_mouse_is_ignored() {
        let mut view = multiline_view(12);
        render(&mut view, 40, 5, &State::new());
        let result = view.handle_mouse(wheel(MouseEventKind::Moved, 5, 2), &State::new());
        assert!(matches!(result, KeyResult::Ignored));
    }
}
