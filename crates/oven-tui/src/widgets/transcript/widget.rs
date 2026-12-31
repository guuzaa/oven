mod archive;
use oven_errors::{Code, Report};
use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
#[cfg(test)]
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::activity::Activity;
use super::changes::ChangeSet;
use super::collapsible::{Collapsible, Section};

use crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use oven_app::{
    AgentEvent, AnswerTool, AppEvent, AppEventKind, COMPACTION_CANCELLED, CompactionEvent,
    LocalShell, ShellEvent, StepStop, StreamEvent, ToolEvent, ToolResult, ToolView, TurnEvent,
    present_tool,
};
use oven_llm::{ContentBlock, Message, Role};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};

use crate::core::component::{Action, KeyResult, State};
use crate::core::theme;
use crate::platform::clipboard;

use super::kinds::{Header, LineKind, Outcome, Row};
use super::markdown::{CopyBuf, LineCopy, MarkdownStream};
use super::selection::{SelPos, highlight_line};
use super::wrap::{
    Buf, Live, MAX_SHELL_DISPLAY_LINES, PROMPT_BODY_SLOTS, RESULT_LABEL, THINKING_LABEL,
    THOUGHT_LABEL, apply_hover, apply_shimmer, fits_stream_caret, format_elapsed, format_outcome,
    format_thought, line_display_width, line_has_glyph, paint_rows, paint_visible, shimmer_phase,
    shows_whole, sticky_prompt_window, sticky_row_index, stream_caret_line, tail_lines,
    trim_message, wrap_body_into, wrap_collapsible_into, wrap_markdown_into, wrap_open_body,
    wrap_row_into, wrap_title,
};

const MOUSE_SCROLL_STEP: u16 = 3;
/// Body lines one wheel tick moves inside a sent prompt.
const PROMPT_WHEEL_STEP: isize = 1;
pub(super) const STREAM_CARET: &str = "▊";
const CARET_FRAMES: u64 = 5;
/// The caret blinks on every other tick of that length.
const CARET_BLINK: u64 = 2;
/// How often the viewport is laid out before it is taken to be settled.
const LAYOUT_PASSES: usize = 2;
const DOUBLE_CLICK_TIMEOUT: Duration = Duration::from_millis(500);
pub(super) use super::wrap::MAX_STICKY_PROMPT_ROWS;
const NO_OUTPUT: &str = "(no output)";
pub(super) const LOOP_LIMIT_REACHED: &str = "agent loop limit reached";
pub(super) const PROVIDER_RETRIED: &str = "provider retried";
/// How long a provider had to wait before it was asked again, for the wait
/// to be worth a line of its own in the transcript.
const RETRY_NOTICE_MIN_WAIT_MS: u64 = 1000;

/// A settled Markdown prefix and its visual rows (including the separator).
#[derive(Default)]
struct StreamPrefix {
    markdown_lines: usize,
    visual_rows: usize,
}

#[derive(PartialEq)]
enum Click {
    Header(usize),
    Text(SelPos),
}

// Cache whole logical rows so a soft wrap, Markdown run or prompt frame is
// never split at the cache boundary.
const CACHE_MARGIN: usize = 128;

#[derive(Default)]
struct Layout {
    lines: Vec<Line<'static>>,
    copies: Vec<LineCopy>,
}

pub struct Transcript {
    pub(super) rows: Vec<Row>,
    archive_rows: usize,
    archive_images: Vec<oven_llm::ImageRef>,
    history_lines: usize,
    layouts: Vec<OnceCell<Layout>>,
    // Only visit resident rows when trimming, regardless of history length.
    resident: RefCell<Vec<usize>>,
    /// Wrapped-line offset where each row starts, parallel to `rows`.
    row_offsets: Vec<usize>,
    /// Logical indices survive reflow. Wrapped positions come from row_offsets.
    prompt_rows: Vec<usize>,
    /// New or toggled bodies to check on the next automatic fold.
    pending_folds: BTreeSet<usize>,
    streaming: String,
    stream_kind: LineKind,
    /// Whether new streamed text needs to be parsed and wrapped for display.
    stream_dirty: bool,
    /// The streaming body, parsed once per line instead of once per frame.
    markdown: MarkdownStream,
    stream_prefix: StreamPrefix,
    pub(super) wrapped_stream: Vec<Line<'static>>,
    stream_copies: Vec<LineCopy>,
    /// None follows newest content; Some is an anchored wrapped-line index.
    pub(super) top: Option<usize>,
    pub(crate) area: Rect,
    pub(super) select_anchor: Option<SelPos>,
    select_head: Option<SelPos>,
    pub(super) dragging: bool,
    hovered_collapsible: Option<Header>,
    last_click: Option<(Click, Instant)>,
    word_anchor: Option<(SelPos, SelPos)>,
    /// Thinking and tool calls since the last visible text. One burst inside
    /// it sums tool counts across steps.
    activity: Activity,
    activity_row: Option<usize>,
    /// History may group multiple tool calls before their replies.
    pending_questions: BTreeMap<String, String>,
    changes: Option<ChangeSet>,
    reading_diff: bool,
    follow_hint: Option<u16>,
    /// Wrapped-line start and height of the prompt pinned at the top of the
    /// last draw. Scroll math uses it so a wheel step moves the body, not
    /// the header.
    sticky_prompt: Option<(usize, u16)>,
    render_start: usize,
}

impl Transcript {
    pub fn new() -> Self {
        Self {
            rows: Vec::new(),
            archive_rows: 0,
            archive_images: Vec::new(),
            history_lines: 0,
            layouts: Vec::new(),
            resident: RefCell::default(),
            row_offsets: Vec::new(),
            prompt_rows: Vec::new(),
            pending_folds: BTreeSet::new(),
            streaming: String::new(),
            stream_kind: LineKind::Text,
            stream_dirty: false,
            markdown: MarkdownStream::new(),
            stream_prefix: StreamPrefix::default(),
            wrapped_stream: Vec::new(),
            stream_copies: Vec::new(),
            top: None,
            area: Rect::default(),
            select_anchor: None,
            select_head: None,
            dragging: false,
            hovered_collapsible: None,
            last_click: None,
            word_anchor: None,
            activity: Activity::default(),
            activity_row: None,
            pending_questions: BTreeMap::new(),
            changes: None,
            reading_diff: false,
            follow_hint: None,
            sticky_prompt: None,
            render_start: 0,
        }
    }

    /// Appends a row the user submitted: their prompt or a shell command.
    pub(super) fn push_prompt(&mut self, kind: LineKind, text: &str) {
        self.stop_live_thinking();
        self.seal_activity();
        self.close_changes();
        self.push_row(kind, text);
    }

    /// Starts a turn at the tail by appending its prompt before any response
    /// events can arrive.
    pub(crate) fn start_user_turn(&mut self, text: &str) {
        self.start_turn(LineKind::User, text);
    }

    /// Starts a local shell turn at the tail.
    pub(crate) fn start_shell_turn(&mut self, command: &str) {
        self.start_turn(LineKind::Shell, command);
    }

    fn start_turn(&mut self, kind: LineKind, text: &str) {
        self.push_prompt(kind, text);
        self.top = None;
    }

    pub(crate) fn show_plugins(&mut self, text: &str) {
        self.seal_activity();
        self.push_row(LineKind::System, text);
        self.top = None;
    }

    pub fn push_shell_output(&mut self, output: &str, ok: bool) {
        self.seal_activity();
        let body = trim_message(output);
        self.push_row(LineKind::ShellResult(ok), result_body(&body));
    }

    #[cfg(test)]
    pub(super) fn has_sticky_prompt(&self) -> bool {
        self.sticky_prompt.is_some()
    }

    pub(crate) fn can_rewind(&self) -> bool {
        self.rewind_row().is_some()
    }

    fn rewind_row(&self) -> Option<&Row> {
        let idx = *self.prompt_rows.last()?;
        (idx >= self.archive_rows).then(|| &self.rows[idx])
    }

    pub(crate) fn rewind_text(&self) -> Option<String> {
        let row = self.rewind_row()?;
        Some(if row.kind == LineKind::Shell {
            oven_app::display_shell_line(&row.text)
        } else {
            row.text.clone()
        })
    }

    /// Closes the current response the way a completed turn does. The prompt
    /// row stays where it is, so the turn keeps its header after it ends.
    pub(crate) fn finish_response(&mut self) {
        self.pending_questions.clear();
        self.stop_live_thinking();
        self.flush_streaming();
        self.seal_activity();
        self.finish_preview();
    }

    /// Rebuilds the rows from a history without promoting the last user
    /// message, the way the pinned prompt path does.
    #[cfg(test)]
    pub(crate) fn replace_from(&mut self, messages: &[Message]) {
        let mut fresh = Self::new();
        fresh.seed_timed(&timed_messages(messages));
        *self = fresh;
    }

    /// Pre-fill the transcript from a persisted session's messages when
    /// resuming. Renders the same row kinds the live event stream produces;
    /// attachments share a single prompt row with their caption.
    #[cfg(test)]
    pub fn seed(&mut self, messages: &[Message]) {
        self.seed_timed(&timed_messages(messages));
    }

    #[cfg(test)]
    pub fn seed_timed(&mut self, messages: &[(Arc<Message>, u64, Option<u64>)]) {
        self.seed_messages(
            messages.iter().map(|(m, ts, ms)| (m.as_ref(), *ts, *ms)),
            false,
        );
    }

    fn seed_messages<'a>(
        &mut self,
        messages: impl Iterator<Item = (&'a Message, u64, Option<u64>)>,
        archived: bool,
    ) {
        let mut turn_started_at: Option<u64> = None;
        for (m, ts, thinking_ms) in messages {
            match m.role {
                Role::User => self.seed_user(m, ts, &mut turn_started_at, archived),
                Role::Tool => self.seed_tool(m),
                Role::Assistant => self.seed_assistant(m, ts, thinking_ms, turn_started_at),
                Role::System => {}
            }
        }
        self.pending_questions.clear();
        self.seal_activity();
        self.close_changes();
    }

    fn seed_tool(&mut self, m: &Message) {
        for block in &m.content {
            if let ContentBlock::ToolResult {
                tool_use_id,
                content,
                is_error,
                ..
            } = block
            {
                self.note_seed_result(tool_use_id, *is_error, content);
            }
        }
    }

    fn seed_user(
        &mut self,
        m: &Message,
        ts: u64,
        turn_started_at: &mut Option<u64>,
        archived: bool,
    ) {
        let images: Vec<_> = m.image_refs().cloned().collect();
        if !images.is_empty() {
            *turn_started_at = Some(ts);
            self.seal_activity();
            self.close_changes();
            let label = if archived {
                let start = self.archive_images.len() + 1;
                let label = crate::widgets::input::image_prompt_from(
                    &m.text(),
                    &images,
                    start,
                    "/preview archive ",
                );
                self.archive_images.extend(images);
                label
            } else {
                crate::widgets::input::image_prompt(&m.text(), &images)
            };
            self.push_row(LineKind::User, &label);
            return;
        }
        for block in &m.content {
            match block {
                ContentBlock::Text { text } => {
                    self.seal_activity();
                    if let Some(sh) = LocalShell::try_parse(text) {
                        self.push_prompt(LineKind::Shell, &sh.command);
                        self.push_shell_output(&sh.output, sh.ok());
                    } else if oven_app::notice_body(text).is_some() {
                        self.push_row(LineKind::System, notice_body(text));
                    } else {
                        *turn_started_at = Some(ts);
                        self.close_changes();
                        self.push_row(LineKind::User, text);
                    }
                }
                ContentBlock::ToolResult {
                    tool_use_id,
                    content,
                    is_error,
                    ..
                } => self.note_seed_result(tool_use_id, *is_error, content),
                _ => {}
            }
        }
    }

    fn seed_assistant(
        &mut self,
        m: &Message,
        ts: u64,
        thinking_ms: Option<u64>,
        turn_started_at: Option<u64>,
    ) {
        let mut emitted = false;
        let mut has_tool = false;
        // Providers that open the text block first (an empty
        // leading `content` delta) persist the reasoning after the
        // answer; live events always put reasoning first, so the
        // seeded transcript renders the same order.
        let is_thinking = |block: &ContentBlock| matches!(block, ContentBlock::Thinking { .. });
        let blocks = m
            .content
            .iter()
            .filter(|block| is_thinking(block))
            .chain(m.content.iter().filter(|block| !is_thinking(block)));
        for block in blocks {
            match block {
                ContentBlock::Thinking { thinking } => {
                    self.push_thinking(&format_thought(thinking_ms), thinking, false);
                    emitted = true;
                }
                ContentBlock::Text { text } => {
                    let body = trim_message(text);
                    if has_visible_text(&body) {
                        self.stop_live_thinking();
                        self.seal_activity();
                        self.push_row(LineKind::Text, &body);
                        emitted = true;
                    }
                }
                ContentBlock::ToolUse(call) => {
                    self.note_tool_start(
                        call.id(),
                        call.name(),
                        &present_tool(call.name(), call.input()),
                    );
                    emitted = true;
                    has_tool = true;
                }
                _ => {}
            }
        }
        // A message ending in a tool call is mid-turn: the answer
        // it led to is still to come, so no turn end yet.
        if emitted && !has_tool {
            self.push_elapsed(turn_elapsed(turn_started_at, ts));
        }
    }

    pub(super) fn total_lines(&self) -> usize {
        self.history_lines + self.wrapped_stream.len()
    }

    fn width(&self) -> usize {
        self.area.width as usize
    }

    fn height(&self) -> usize {
        self.area.height as usize
    }

    pub(super) fn current_top(&self) -> usize {
        self.top
            .unwrap_or_else(|| self.total_lines().saturating_sub(self.height()))
    }

    pub(crate) fn scroll_lines(&mut self, up: bool, n: u16) {
        match up {
            true => self.scroll_up(n),
            false => self.scroll_down(n),
        }
    }

    pub(super) fn scroll_up(&mut self, n: u16) {
        let mut origin = self.body_origin();
        for _ in 0..n {
            if origin == 0 {
                break;
            }
            origin -= 1;
            origin = self.skip_prompt_up(origin);
        }
        self.anchor_scroll(origin);
    }

    pub(super) fn scroll_down(&mut self, n: u16) {
        let tail = self.body_start(None);
        let mut origin = self.body_origin();
        for _ in 0..n {
            if origin >= tail {
                origin = tail;
                break;
            }
            origin += 1;
            origin = self.skip_prompt_down(origin, tail);
        }
        self.anchor_scroll(origin);
    }

    /// Anchors `origin` only when it draws a body line above the tail. Landing
    /// on the tail, or inside a prompt the tail already pins, keeps following
    /// new rows.
    fn anchor_scroll(&mut self, origin: usize) {
        self.top = (self.body_start(Some(origin)) < self.body_start(None)).then_some(origin);
        if self.top.is_none() {
            self.reading_diff = false;
        }
    }

    /// First wrapped body line `top` draws. `None` follows the tail.
    ///
    /// A short turn draws that line at the prompt's end, past the index that
    /// would fill the viewport from the last line. The lines between the two
    /// are above the viewport, so a scroll that stops there is not the tail.
    fn body_start(&self, top: Option<usize>) -> usize {
        let total = self.total_lines();
        if total == 0 {
            return 0;
        }
        let prompt = self.prompt_for_focus(top, total);
        let height = Self::content_rows(self.area.height, prompt);
        let max_top = total.saturating_sub(height);
        let mut start = top.unwrap_or(max_top);
        if let Some((_, end)) = prompt
            && start < end
        {
            start = end;
        }
        start
    }

    /// First body line under the pinned prompt. Following the tail uses the
    /// origin of the last draw, so a scroll step moves from what is on screen.
    fn body_origin(&self) -> usize {
        if let Some(top) = self.top {
            return top;
        }
        if self.sticky_prompt.is_some() {
            return self.render_start;
        }
        self.total_lines().saturating_sub(self.height().max(1))
    }

    /// A prompt is a header, so scrolling up through it lands on the previous
    /// turn instead of walking the frame line by line.
    fn skip_prompt_up(&self, mut origin: usize) -> usize {
        while let Some((start, _)) = self.prompt_bounds_containing(origin) {
            if start == 0 {
                return 0;
            }
            origin = start - 1;
        }
        origin
    }

    fn skip_prompt_down(&self, mut origin: usize, max_top: usize) -> usize {
        while let Some((_, end)) = self.prompt_bounds_containing(origin) {
            if end >= max_top {
                return max_top;
            }
            origin = end;
        }
        origin
    }

    /// Scrolls the sent prompt under the pointer when its body is taller than
    /// the frame. At the end of that window the wheel falls through to the
    /// transcript.
    fn scroll_prompt_at(&mut self, column: u16, row: u16, delta: isize) -> bool {
        let Some(idx) = self.prompt_row_at(column, row) else {
            return false;
        };
        let max = self.rows[idx].prompt_body.saturating_sub(PROMPT_BODY_SLOTS);
        if max == 0 {
            return false;
        }
        let next = self.rows[idx]
            .prompt_scroll
            .saturating_add_signed(delta)
            .min(max);
        if next == self.rows[idx].prompt_scroll {
            return false;
        }
        let applied = isize::try_from(next).unwrap_or(0)
            - isize::try_from(self.rows[idx].prompt_scroll).unwrap_or(0);
        let body = self.prompt_body_span(idx);
        self.rows[idx].prompt_scroll = next;
        self.rewrap_row(idx);
        if let Some((start, end)) = body {
            self.follow_prompt_scroll(start, end, -applied);
        }
        true
    }

    fn prompt_row_at(&self, column: u16, row: u16) -> Option<usize> {
        let line = self.pos_at(column, row).line;
        self.prompt_row_containing(line)
    }

    /// The prompt row whose wrapped lines hold `line`.
    fn prompt_row_containing(&self, line: usize) -> Option<usize> {
        let idx = self.row_at_line(line)?;
        self.rows[idx].kind.is_prompt().then_some(idx)
    }

    fn row_at_line(&self, line: usize) -> Option<usize> {
        if line >= self.history_lines {
            return None;
        }
        self.row_offsets
            .partition_point(|&offset| offset <= line)
            .checked_sub(1)
    }

    /// The wrapped lines of one row, from its first line to the start of the
    /// next one.
    fn row_span(&self, idx: usize) -> Option<(usize, usize)> {
        let start = *self.row_offsets.get(idx)?;
        let end = self
            .row_offsets
            .get(idx + 1)
            .copied()
            .unwrap_or(self.history_lines);
        Some((start, end))
    }

    /// Body lines of a framed prompt, excluding its borders and any leading blank.
    fn prompt_body_span(&self, idx: usize) -> Option<(usize, usize)> {
        let (start, end) = self.row_span(idx)?;
        let frame_start = start
            + self
                .layout(idx)
                .lines
                .iter()
                .position(|l| line_display_width(l) > 0)?;
        let body_end = end.checked_sub(1)?;
        (body_end > frame_start + 1).then_some((frame_start + 1, body_end))
    }

    fn follow_prompt_scroll(&mut self, body_start: usize, body_end: usize, delta: isize) {
        let map = |pos: SelPos| -> Option<SelPos> {
            if pos.line < body_start || pos.line >= body_end {
                return Some(pos);
            }
            let line = pos.line.checked_add_signed(delta)?;
            (body_start..body_end)
                .contains(&line)
                .then_some(SelPos { line, col: pos.col })
        };
        let (Some(anchor), Some(head)) = (
            self.select_anchor.and_then(map),
            self.select_head.and_then(map),
        ) else {
            self.clear_selection();
            return;
        };
        self.word_anchor = self.word_anchor.and_then(|(a, b)| Some((map(a)?, map(b)?)));
        self.select_anchor = Some(anchor);
        self.select_head = Some(head);
    }

    fn sticky_wrapped_line(&self, start: usize, sticky_height: u16, rel_y: usize) -> usize {
        let end = self
            .prompt_row_containing(start)
            .and_then(|idx| self.row_span(idx))
            .map_or(start, |(_, end)| end);
        let frame_len = end.saturating_sub(start).max(1);
        start + sticky_row_index(frame_len, usize::from(sticky_height), rel_y)
    }

    fn finish_preview(&mut self) {
        if let Some(changes) = &mut self.changes {
            let idx = changes.row;
            if let Some(first) = changes.clear_preview(&mut self.rows[idx]) {
                self.rewrap_suffix(idx, first, false);
            }
        }
    }

    fn close_changes(&mut self) {
        self.finish_preview();
        self.reading_diff = false;
        if let Some(changes) = self.changes.take() {
            let idx = changes.row;
            self.rows[idx].collapsible.as_mut().unwrap().collapse_tree();
            self.rewrap_row(idx);
        }
    }

    fn note_tool_start(&mut self, call_id: &str, name: &str, view: &ToolView) {
        self.stop_live_thinking();
        if name == AnswerTool::NAME {
            let question = view
                .summary
                .strip_prefix(AnswerTool::VERB)
                .map(str::trim_start)
                .filter(|text| !text.is_empty())
                .unwrap_or(&view.summary);
            self.pending_questions
                .insert(call_id.to_owned(), question.to_owned());
            return;
        }
        if matches!(name, "file_edit" | "file_write")
            && let Some((_, path)) = view.summary.split_once(' ')
            && !path.is_empty()
            && let Some(patch) = view.detail.as_deref()
        {
            if self.activity.is_flat_thinking() {
                self.seal_activity();
            }
            if self.changes.is_none() {
                self.changes = Some(ChangeSet::new(self.rows.len()));
                self.append_row(
                    LineKind::Changes,
                    String::new(),
                    Some(Collapsible::from_sections(Vec::new())),
                );
            }
            let changes = self.changes.as_mut().unwrap();
            let idx = changes.row;
            let first = changes.start(&mut self.rows[idx], call_id, path, &view.summary, patch);
            self.rewrap_suffix(idx, first, true);
            return;
        }
        let row = self.ensure_activity();
        if !view.collapse {
            let kind = if view.detail.is_some() {
                LineKind::Diff
            } else {
                LineKind::Tool
            };
            let body = view.detail.clone().unwrap_or_default();
            self.activity.start_standalone(
                &mut self.rows[row],
                call_id.to_string(),
                kind,
                view.summary.clone(),
                body,
            );
        } else {
            self.activity.start_call(
                &mut self.rows[row],
                call_id.to_string(),
                &view.summary,
                view.detail.as_deref(),
            );
        }
        self.rewrap_activity_tail(row, true);
    }

    fn finish_tool(&mut self, id: &str, name: &str, result: &ToolResult, detail: Option<&str>) {
        let (ok, output) = match result {
            ToolResult::Success { output } => (true, output.as_str()),
            ToolResult::Failed { output, error } => (false, output.as_deref().unwrap_or(error)),
            ToolResult::Rejected { reason } => (false, reason.as_str()),
            ToolResult::Cancelled => (false, "cancelled"),
        };
        let program;
        let detail = if name == oven_app::PTC_TOOL && ok {
            program = format!("{}\n\n{output}", detail.unwrap_or_default());
            Some(program.as_str())
        } else {
            detail
        };
        self.note_tool_end(id, ok, output, detail);
    }

    fn note_tool_end(&mut self, call_id: &str, ok: bool, output: &str, detail: Option<&str>) {
        if let Some(question) = self.pending_questions.remove(call_id) {
            // Keep subsequent thinking below the reply. A replayed parallel
            // tool may still need to finish in the preceding activity.
            if !self.activity.tools_running() {
                self.seal_activity();
            }
            self.push_row(LineKind::Question, &question);
            if !ok {
                self.push_row(LineKind::Error, output);
            } else if let Some(answer) = detail.or_else(|| AnswerTool::reply_from_output(output)) {
                self.push_row(LineKind::Answer, answer);
            } else {
                self.push_row(LineKind::System, output);
            }
            return;
        }
        let landed = detail.filter(|text| !text.is_empty());
        if let Some(changes) = &mut self.changes {
            let idx = changes.row;
            if let Some(first) = changes.finish(&mut self.rows[idx], call_id, ok, output, landed) {
                self.rewrap_suffix(idx, first, true);
                return;
            }
        }
        let Some(row) = self.activity_row else { return };
        let redraw = self
            .activity
            .finish_call(
                &mut self.rows[row],
                call_id,
                landed,
                !ok,
                (!ok).then_some(output),
            )
            .unwrap_or_else(|| {
                self.activity.finish_standalone(
                    &mut self.rows[row],
                    call_id,
                    ok,
                    standalone_output(ok, output),
                )
            });
        if redraw {
            self.rewrap_row(row);
        }
    }

    fn note_seed_result(&mut self, tool_use_id: &str, is_error: bool, content: &[ContentBlock]) {
        self.note_tool_end(tool_use_id, !is_error, &result_text(content), None);
    }

    fn ensure_activity(&mut self) -> usize {
        if self.activity_row.is_none() {
            // Open from the start: the row shows the newest of its body while
            // the turn runs. A row the user closed reads as closed, so a later
            // delta does not reopen it.
            self.push_row_with_detail(
                LineKind::Activity,
                String::new(),
                Some(Collapsible::from_sections(Vec::new())),
            );
            self.activity_row = Some(self.rows.len() - 1);
        }
        self.activity_row.expect("activity just opened")
    }

    /// Stops appending to the open activity. The row stays, folded unless the
    /// user pinned it open.
    fn seal_activity(&mut self) {
        self.activity = Activity::default();
        let Some(row) = self.activity_row.take() else {
            return;
        };
        if let Some(body) = self.rows[row].collapsible.as_mut() {
            body.collapse_tree();
        }
        self.rewrap_row(row);
    }

    fn finish_error(&mut self, report: &Report) {
        self.settle_pending();
        self.push_report(report);
        self.push_separator();
    }

    pub(crate) fn push_report(&mut self, report: &Report) {
        self.push_row_with_detail(
            LineKind::Error,
            crate::errors::message(report.code()).to_owned(),
            report.diagnostic().map(Collapsible::collapsed),
        );
    }

    pub(super) fn push_row(&mut self, kind: LineKind, text: &str) {
        let (text, collapsible) = match kind {
            LineKind::ToolResult(_) => (RESULT_LABEL.to_string(), Some(Collapsible::new(text))),
            LineKind::ShellResult(_) => (tail_lines(text, MAX_SHELL_DISPLAY_LINES), None),
            _ => (text.to_string(), None),
        };
        self.push_row_with_detail(kind, text, collapsible);
    }

    /// `live` is a thinking window still receiving deltas. Seeded thoughts are
    /// already finished, so they must not be retitled when the next tool starts.
    fn push_thinking(&mut self, title: &str, text: &str, live: bool) {
        let row = self.ensure_activity();
        self.activity
            .push_thinking(&mut self.rows[row], title, text, live);
        self.rewrap_activity_tail(row, false);
    }

    fn push_row_with_detail(
        &mut self,
        kind: LineKind,
        text: String,
        collapsible: Option<Collapsible>,
    ) {
        self.collapse_open();
        self.append_row(kind, text, collapsible);
    }

    fn append_row(&mut self, kind: LineKind, text: String, collapsible: Option<Collapsible>) {
        let idx = self.rows.len();
        if kind.is_prompt() {
            self.prompt_rows.push(idx);
        }
        if collapsible.is_some() {
            self.pending_folds.insert(idx);
        }
        self.rows.push(Row {
            kind,
            text,
            collapsible,
            headers: Vec::new(),
            prompt_scroll: 0,
            prompt_body: 0,
        });
        if self.history_lines == 0 {
            self.stream_prefix = StreamPrefix::default();
        }
        self.row_offsets.push(self.history_lines);
        self.wrap_row(idx);
    }

    /// Closes every body a new row opens, and rewraps just those rows: a row
    /// rewrapped in place shifts the ones after it as a block, so walking the
    /// rows forwards keeps every span valid for the next one.
    fn collapse_open(&mut self) {
        // A pinned child can keep its parent open. Toggling that child
        // registers the parent again. Live edits fold in close_changes.
        while let Some(idx) = self.pending_folds.pop_first() {
            if self
                .changes
                .as_ref()
                .is_some_and(|changes| changes.row == idx)
            {
                continue;
            }
            let closes = self.rows[idx]
                .collapsible
                .as_mut()
                .is_some_and(Collapsible::collapse);
            if closes {
                self.rewrap_row(idx);
            }
        }
    }

    /// Wraps one row into `buf`, asking for `separator`: the blank line that
    /// keeps rows apart, which every row after the first one leads with.
    fn wrap_row_into(
        buf: &mut Buf<'_>,
        row: &Row,
        width: usize,
        live: Live,
        separator: bool,
    ) -> (Vec<Header>, usize) {
        if let Some(collapsible) = &row.collapsible {
            (
                wrap_collapsible_into(
                    buf,
                    row.kind,
                    &row.text,
                    collapsible,
                    width,
                    live,
                    separator,
                ),
                0,
            )
        } else {
            (
                Vec::new(),
                wrap_row_into(
                    buf,
                    row.kind,
                    &row.text,
                    width,
                    separator,
                    row.prompt_scroll,
                ),
            )
        }
    }

    /// Settles the response and stamps how long the turn took.
    fn end_turn(&mut self, duration_ms: u64) {
        self.finish_response();
        self.push_elapsed(duration_ms);
    }

    fn push_separator(&mut self) {
        self.push_turn_end("", LineKind::Separator);
    }

    fn push_elapsed(&mut self, duration_ms: u64) {
        if duration_ms == 0 {
            self.push_turn_end("", LineKind::Separator);
            return;
        }
        self.push_turn_end(&format_elapsed(duration_ms), LineKind::Separator);
    }

    /// Settles an answer the turn did not finish: the text that arrived is
    /// marked as cut off, so it does not read as a whole reply.
    fn flush_partial(&mut self) {
        let (kind, body) = self.take_stream();
        if !body.is_empty() {
            self.append_row(kind, format!("{body}…"), None);
        }
    }

    /// Settles what a turn left open: the thinking that was still live, the
    /// answer it did not finish, and the activity that was open.
    fn settle_pending(&mut self) {
        self.pending_questions.clear();
        self.stop_live_thinking();
        self.flush_partial();
        self.seal_activity();
    }

    /// The turn-end line of a turn that did not end with an answer.
    fn push_outcome(&mut self, outcome: Outcome, duration_ms: u64) {
        if duration_ms == 0 {
            let label = match outcome {
                Outcome::Cancelled => outcome.label(),
                Outcome::Failed => "",
            };
            self.push_turn_end(label, LineKind::Separator);
            return;
        }
        self.push_turn_end(
            &format_outcome(outcome.label(), duration_ms),
            outcome.kind(),
        );
    }

    fn push_turn_end(&mut self, text: &str, kind: LineKind) {
        self.finish_preview();
        if matches!(
            self.rows.last().map(|r| r.kind),
            Some(LineKind::Separator) | None
        ) {
            return;
        }
        self.push_row(kind, text);
    }

    fn take_stream(&mut self) -> (LineKind, String) {
        self.stream_dirty = false;
        self.wrapped_stream.clear();
        self.stream_copies.clear();
        self.markdown.reset();
        self.stream_prefix = StreamPrefix::default();
        (
            self.stream_kind,
            trim_message(&std::mem::take(&mut self.streaming)),
        )
    }

    fn flush_streaming(&mut self) {
        let (kind, body) = self.take_stream();
        if has_visible_text(&body) {
            self.append_row(kind, body, None);
        }
    }

    pub(super) fn push_stream(&mut self, kind: LineKind, text: &str) {
        if text.is_empty() {
            return;
        }
        if !self.streaming.is_empty() && self.stream_kind != kind {
            self.flush_streaming();
        }
        if self.streaming.is_empty() {
            self.collapse_open();
        }
        self.stream_kind = kind;
        self.streaming.push_str(text);
        self.stream_dirty = true;
    }

    fn build_layout(&self, idx: usize) -> (Layout, Vec<Header>, usize) {
        let mut layout = Layout::default();
        let start = self.row_offsets[idx];
        if self.width() == 0 {
            return (layout, Vec::new(), 0);
        }
        let (mut headers, body) = Self::wrap_row_into(
            &mut Buf {
                lines: &mut layout.lines,
                copies: &mut layout.copies,
            },
            &self.rows[idx],
            self.width(),
            self.live_body(idx),
            start > 0,
        );
        for h in &mut headers {
            h.line += start;
        }
        debug_assert_eq!(layout.lines.len(), layout.copies.len());
        (layout, headers, body)
    }

    fn wrap_row(&mut self, idx: usize) {
        let (layout, headers, body) = self.build_layout(idx);
        self.rows[idx].headers = headers;
        self.finish_prompt_window(idx, body);
        self.history_lines += layout.lines.len();
        self.layouts.push(OnceCell::from(layout));
        self.resident.get_mut().push(idx);
        // Seeding and resizing can lay out the entire history before a draw.
        if idx.is_multiple_of(32) {
            self.trim_layouts();
        }
    }

    fn layout(&self, idx: usize) -> &Layout {
        self.layouts[idx].get_or_init(|| {
            let layout = self.build_layout(idx).0;
            self.resident.borrow_mut().push(idx);
            layout
        })
    }

    fn trim_layouts(&mut self) {
        let top = self.current_top();
        let from = top.saturating_sub(CACHE_MARGIN);
        let to = top.saturating_add(self.height() + CACHE_MARGIN);
        let tail = self.history_lines.saturating_sub(CACHE_MARGIN);
        let pinned = self
            .sticky_prompt
            .and_then(|(line, _)| self.row_at_line(line));
        self.resident.get_mut().retain(|&idx| {
            let start = self.row_offsets[idx];
            let end = self
                .row_offsets
                .get(idx + 1)
                .copied()
                .unwrap_or(self.history_lines);
            if (end > from && start < to)
                || end > tail
                || Some(idx) == pinned
                || Some(idx) == self.activity_row
            {
                true
            } else {
                self.layouts[idx].take();
                false
            }
        });
    }

    /// Appends and thinking deltas only change the newest section and
    /// possibly the title. A pinned item's end is a stable split point:
    /// keep all preceding lines, including their copy data and markers.
    /// Resizes, toggles and out-of-order results use the full layout.
    fn rewrap_activity_tail(&mut self, idx: usize, retitle: bool) {
        let row = &self.rows[idx];
        let body = row.collapsible.as_ref().expect("activity body");
        let newest = body.sections().len().saturating_sub(1);
        let Some(&section) = self.activity.pinned.range(..newest).next_back() else {
            return self.rewrap_row(idx);
        };
        self.rewrap_suffix(idx, section + 1, retitle);
    }

    /// Keep the prefix through the previous item, including any open edit
    /// history nested below it. A changed summary can reuse its old space
    /// as long as it still occupies the same number of lines.
    fn rewrap_suffix(&mut self, idx: usize, first: usize, retitle: bool) {
        if self.layouts[idx].get().is_none() {
            return self.rewrap_row(idx);
        }
        let Some(section) = first.checked_sub(1) else {
            return self.rewrap_row(idx);
        };
        let row = &self.rows[idx];
        let body = row.collapsible.as_ref().expect("collapsible row");
        // A closed row or a zero-width viewport has no nested markers.
        let Ok(marker) = row
            .headers
            .binary_search_by(|h| h.path.as_slice().cmp(&[section]))
        else {
            return self.rewrap_row(idx);
        };
        let header = &row.headers[marker];
        let mut live = self.live_body(idx);
        live.first_section = first;
        live.newest_only = true;
        let start = header.line + header.height + header.body_lines;
        let end = self.row_span(idx).expect("activity row").1;
        let mut lines = Vec::new();
        let mut copies = Vec::new();
        let mut buf = Buf {
            lines: &mut lines,
            copies: &mut copies,
        };
        if retitle {
            let title = &row.headers[0];
            let updated = wrap_title(&mut buf, row.kind, &row.text, body, self.width());
            if updated.height != title.height {
                // A new summary line shifts all cached sections.
                return self.rewrap_row(idx);
            }
            let offset = title.line - self.row_offsets[idx];
            self.layouts[idx].get_mut().unwrap().lines[offset..offset + title.height]
                .swap_with_slice(buf.lines);
            buf.lines.clear();
            buf.copies.clear();
        }
        let headers = wrap_open_body(&mut buf, body, row.kind, self.width(), live);
        let retained = &mut self.rows[idx].headers;
        let keep = retained.partition_point(|header| header.line < start);
        retained.truncate(keep);
        retained.extend(headers.into_iter().map(|mut header| {
            header.line += start;
            header
        }));
        let layout = self.layouts[idx].get_mut().unwrap();
        let offset = start - self.row_offsets[idx];
        layout.lines.truncate(offset);
        layout.copies.truncate(offset);
        let delta = shift_of(end - start, lines.len());
        layout.lines.extend(lines);
        layout.copies.extend(copies);
        self.shift_after_row(idx, end, delta);
    }

    /// Rewraps one row where it stands: the wrapped lines above it stay as they
    /// are and the rows after it move as a block, so an event that touches a
    /// single row — a retitled burst, a thinking delta — pays for that row
    /// instead of the whole conversation.
    fn rewrap_row(&mut self, idx: usize) {
        let Some((start, end)) = self.row_span(idx) else {
            return;
        };
        let (layout, headers, body) = self.build_layout(idx);
        self.rows[idx].headers = headers;
        self.finish_prompt_window(idx, body);
        let delta = shift_of(end - start, layout.lines.len());
        if self.layouts[idx].get().is_none() {
            self.resident.get_mut().push(idx);
        }
        self.layouts[idx] = OnceCell::from(layout);
        self.shift_after_row(idx, end, delta);
    }

    fn shift_after_row(&mut self, idx: usize, end: usize, delta: isize) {
        self.history_lines = self.history_lines.saturating_add_signed(delta);
        if delta != 0 {
            for (offset, row) in self.row_offsets[idx + 1..]
                .iter_mut()
                .zip(&mut self.rows[idx + 1..])
            {
                *offset = offset.saturating_add_signed(delta);
                for header in &mut row.headers {
                    header.line = header.line.saturating_add_signed(delta);
                }
            }
            if self.reading_diff
                && let Some(top) = &mut self.top
                && *top >= end
            {
                *top = top.saturating_add_signed(delta);
            }
            self.shift_selection(end, delta);
        }
    }

    fn finish_prompt_window(&mut self, idx: usize, body: usize) {
        let max = body.saturating_sub(PROMPT_BODY_SLOTS);
        self.rows[idx].prompt_body = body;
        self.rows[idx].prompt_scroll = self.rows[idx].prompt_scroll.min(max);
    }

    /// The activity row shows only its newest section while its turn runs, so
    /// a growing body cannot scroll the view up. Once the row is sealed the
    /// whole body draws, and the user can open it to read the rest.
    fn live_body(&self, idx: usize) -> Live {
        if self.activity_row != Some(idx) {
            return Live::default();
        }
        Live {
            first_section: 0,
            newest_only: self.activity.pinned.is_empty(),
            growing: true,
            streaming: self.activity.live_thinking_index(),
            thought: self.activity.is_flat_thinking(),
        }
    }

    pub(super) fn rewrap_stream(&mut self) {
        self.stream_dirty = false;
        let width = self.width();
        self.wrapped_stream.truncate(self.stream_prefix.visual_rows);
        self.stream_copies.truncate(self.stream_prefix.visual_rows);
        if width == 0 || self.streaming.is_empty() {
            return;
        }
        // A trailing newline is not a row yet. Rendering it opens a blank line
        // under the paragraph and the caret drops onto that line.
        let body = if self.stream_kind == LineKind::Text {
            self.streaming.trim_end_matches(['\n', '\r'])
        } else {
            self.streaming.as_str()
        };
        if body.is_empty() {
            return;
        }
        let mut buf = Buf {
            lines: &mut self.wrapped_stream,
            copies: &mut self.stream_copies,
        };
        let separator = self.history_lines != 0;
        if separator && buf.lines.is_empty() {
            buf.push_visual(Line::from(""));
        }
        if self.stream_kind == LineKind::Text {
            let (settled, tail) = self.markdown.render_parts(body);
            let offset = self.stream_prefix.markdown_lines;
            wrap_markdown_into(&mut buf, &settled[offset..], width, offset);
            let boundary = buf.lines.len();
            wrap_markdown_into(&mut buf, tail, width, settled.len());
            while buf.lines.last().is_some_and(|line| !line_has_glyph(line)) {
                buf.lines.pop();
                buf.copies.pop();
            }
            // A blank line hidden at the caret may become visible later.
            // Only advance past rows that survived the trim.
            if boundary <= buf.lines.len() {
                self.stream_prefix = StreamPrefix {
                    markdown_lines: settled.len(),
                    visual_rows: boundary,
                };
            }
        } else {
            wrap_body_into(&mut buf, self.stream_kind, body, width);
            if separator && buf.lines.len() == 1 {
                buf.lines.clear();
                buf.copies.clear();
            }
        }
        debug_assert_eq!(self.wrapped_stream.len(), self.stream_copies.len());
    }

    pub(super) fn rewrap_all(&mut self) {
        self.stream_prefix = StreamPrefix::default();
        self.history_lines = 0;
        self.layouts.clear();
        self.resident.get_mut().clear();
        self.row_offsets.clear();
        for idx in 0..self.rows.len() {
            self.row_offsets.push(self.history_lines);
            self.wrap_row(idx);
        }
        self.rewrap_stream();
        self.reanchor_selection();
    }

    /// Events land mid-drag on every tool call, so a rewrap must never drop an
    /// in-progress selection: both ends are clamped into the new line range.
    fn reanchor_selection(&mut self) {
        let total = self.total_lines();
        if total == 0 {
            self.clear_selection();
            return;
        }
        let last = total - 1;
        let anchor = self.select_anchor.map(|pos| self.clamp_pos(pos, last));
        let head = self.select_head.map(|pos| self.clamp_pos(pos, last));
        self.word_anchor = self
            .word_anchor
            .map(|(a, b)| (self.clamp_pos(a, last), self.clamp_pos(b, last)));
        self.select_anchor = anchor;
        self.select_head = head;
    }

    /// Keeps a drag alive across a row's rewrap: lines at or below the row
    /// moved with it, the ones above it stayed put, so both ends follow.
    fn shift_selection(&mut self, edge: usize, delta: isize) {
        let shift = |pos| shift_pos(pos, edge, delta);
        self.word_anchor = self.word_anchor.map(|(a, b)| (shift(a), shift(b)));
        self.select_anchor = self.select_anchor.map(shift);
        self.select_head = self.select_head.map(shift);
        self.reanchor_selection();
    }

    fn line_width_at(&self, line: usize) -> usize {
        self.line_at(line).map_or(0, line_display_width)
    }

    fn clamp_pos(&self, pos: SelPos, last: usize) -> SelPos {
        let line = pos.line.min(last);
        let width = self.line_width_at(line);
        SelPos {
            line,
            col: pos.col.min(width),
        }
    }

    fn clear_selection(&mut self) {
        self.word_anchor = None;
        self.select_anchor = None;
        self.select_head = None;
        self.dragging = false;
    }

    fn begin_selection(&mut self, column: u16, row: u16) {
        self.clear_selection();
        if self.total_lines() == 0 {
            return;
        }
        let pos = self.pos_at(column, row);
        let header = self.collapsible_header_at(row);
        let target = header
            .as_ref()
            .map_or(Click::Text(pos), |(_, h)| Click::Header(h.line));
        let double = self
            .last_click
            .take()
            .is_some_and(|(last, at)| last == target && at.elapsed() <= DOUBLE_CLICK_TIMEOUT);
        if double {
            if let Some((row, hit)) = header {
                self.toggle_collapsible(row, &hit);
                return;
            }
            self.word_anchor = self.word_at(pos);
        } else {
            self.last_click = Some((target, Instant::now()));
        }
        let (start, end) = self.word_anchor.unwrap_or((pos, pos));
        self.select_anchor = Some(start);
        self.select_head = Some(end);
        self.dragging = true;
    }

    fn update_selection(&mut self, column: u16, row: u16) {
        if self.total_lines() == 0 {
            return;
        }
        let pos = self.pos_at(column, row);
        if let Some((start, end)) = self.word_anchor {
            let (a, b) = if (start..end).contains(&pos) {
                (start, end)
            } else {
                self.word_at(pos).unwrap_or((pos, pos))
            };
            self.select_anchor = Some(start.min(a));
            self.select_head = Some(end.max(b));
        } else {
            self.select_head = Some(pos);
        }
    }

    fn end_selection(&mut self) -> bool {
        self.word_anchor = None;
        self.dragging = false;
        match self.selected_text() {
            Some(text) if clipboard::copy(&text) => true,
            _ => {
                self.clear_selection();
                false
            }
        }
    }

    fn screen_line_at(&self, row: u16) -> usize {
        let height = self.area.height.max(1);
        let rel_y = if row <= self.area.y {
            0
        } else {
            usize::from(row.saturating_sub(self.area.y)).min(usize::from(height - 1))
        };
        match self.sticky_prompt {
            Some((start, sticky_height)) if rel_y < usize::from(sticky_height) => {
                self.sticky_wrapped_line(start, sticky_height, rel_y)
            }
            Some((_, sticky_height)) => self
                .render_start
                .saturating_add(rel_y.saturating_sub(usize::from(sticky_height))),
            None => self.current_top().saturating_add(rel_y),
        }
    }

    fn pos_at(&self, column: u16, row: u16) -> SelPos {
        let total = self.total_lines();
        if total == 0 {
            return SelPos::default();
        }
        let raw_line = self.screen_line_at(row);
        let last = total - 1;
        let line = raw_line.min(last);
        let width = self.line_width_at(line);
        let rel_x = if column <= self.area.x {
            0
        } else {
            usize::from(column.saturating_sub(self.area.x))
        };
        let col = if raw_line > last {
            width
        } else {
            rel_x.min(width)
        };
        SelPos { line, col }
    }

    /// Which prompt to pin, and the first body line under it.
    ///
    /// The prompt is the user or shell row of the turn that contains the
    /// viewport's focus line. Following the tail focuses the last line, so
    /// the latest turn stays pinned after it ends. Scrolling into an earlier
    /// turn pins that turn instead. Body lines start after the pinned prompt
    /// so the question is not drawn twice.
    fn layout_viewport(&mut self, area_height: u16) -> (Option<(usize, usize)>, usize) {
        let total = self.total_lines();
        if total == 0 {
            return (None, 0);
        }
        let mut prompt = None;
        for _ in 0..LAYOUT_PASSES {
            let next = self.prompt_for_focus(self.top, total);
            let before = self.top;
            self.clamp_top(total, Self::content_rows(area_height, next));
            prompt = self.prompt_for_focus(self.top, total);
            if prompt == next && self.top == before {
                break;
            }
        }
        (prompt, self.body_start(self.top))
    }

    fn content_rows(area_height: u16, prompt: Option<(usize, usize)>) -> usize {
        let sticky_h = prompt
            .map(|(start, end)| (end - start).min(MAX_STICKY_PROMPT_ROWS))
            .unwrap_or(0)
            .min(usize::from(area_height));
        usize::from(area_height).saturating_sub(sticky_h)
    }

    fn prompt_for_focus(&self, top: Option<usize>, total: usize) -> Option<(usize, usize)> {
        let focus = top.unwrap_or(total.saturating_sub(1));
        self.sticky_prompt_range(focus)
    }

    fn clamp_top(&mut self, total: usize, height: usize) {
        if self.reading_diff
            && let Some(top) = self.top
        {
            self.top = Some(top.min(self.body_start(None)));
            return;
        }
        if height == 0 || total == 0 {
            return;
        }
        if self
            .top
            .is_some_and(|top| self.body_start(Some(top)) >= self.body_start(None))
        {
            self.top = None;
        }
    }

    /// Prompt of the turn that contains `line`: the latest user or shell row
    /// whose wrapped lines start at or before it.
    fn sticky_prompt_range(&self, line: usize) -> Option<(usize, usize)> {
        if self.history_lines == 0 {
            return None;
        }
        let end = self
            .prompt_rows
            .partition_point(|&idx| self.row_offsets[idx] <= line);
        // The last archived question must not pin over the active summary.
        let start = if self.archive_rows > 0
            && self
                .row_offsets
                .get(self.archive_rows)
                .is_some_and(|&i| line >= i)
        {
            self.prompt_rows.partition_point(|&i| i < self.archive_rows)
        } else {
            0
        };
        // The separator belongs to the new row for scrolling, but the
        // previous prompt stays pinned until the new frame actually starts.
        self.prompt_rows[start..end].iter().rev().find_map(|&idx| {
            self.row_wrapped_range(idx)
                .filter(|&(start, _)| start <= line)
        })
    }

    /// Raw wrapped span of a prompt, including its frame, so scrolling can
    /// step over the whole header.
    fn prompt_bounds_containing(&self, line: usize) -> Option<(usize, usize)> {
        self.prompt_row_containing(line)
            .and_then(|idx| self.row_span(idx))
    }

    /// Wrapped-line range of one row, from its first non-empty line to the
    /// start of the next row.
    fn row_wrapped_range(&self, row: usize) -> Option<(usize, usize)> {
        let (start, end) = self.row_span(row)?;
        if start >= end {
            return None;
        }
        let first_content = self
            .layout(row)
            .lines
            .iter()
            .position(|line| line_display_width(line) > 0)
            .map_or(start, |offset| start + offset);
        Some((first_content, end))
    }

    #[cfg(test)]
    pub(super) fn wrapped(&self) -> Vec<Line<'static>> {
        (0..self.history_lines)
            .filter_map(|i| self.line_at(i).cloned())
            .collect()
    }

    pub(super) fn line_at(&self, idx: usize) -> Option<&Line<'static>> {
        if idx < self.history_lines {
            let row = self.row_at_line(idx)?;
            self.layout(row).lines.get(idx - self.row_offsets[row])
        } else {
            self.wrapped_stream.get(idx - self.history_lines)
        }
    }

    fn normalized_sel(&self) -> Option<(SelPos, SelPos)> {
        let a = self.select_anchor?;
        let b = self.select_head?;
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        if start == end {
            None
        } else {
            Some((start, end))
        }
    }

    fn collapsible_header_at(&self, row: u16) -> Option<(usize, Header)> {
        if self.follow_hint == Some(row) {
            return None;
        }
        let line = self.screen_line_at(row);
        let idx = self.row_at_line(line)?;
        let headers = &self.rows[idx].headers;
        let pos = headers
            .partition_point(|header| header.line <= line)
            .checked_sub(1)?;
        let header = headers[pos].clone();
        if line - header.line >= header.height {
            return None;
        }
        Some((idx, header))
    }

    fn update_hover(&mut self, in_area: bool, row: u16) -> bool {
        let hovered = if in_area {
            self.collapsible_header_at(row).map(|(_, header)| header)
        } else {
            None
        };
        let changed = self.hovered_collapsible != hovered;
        self.hovered_collapsible = hovered;
        changed
    }

    fn toggle_collapsible(&mut self, row: usize, header: &Header) {
        let live = self.live_section(row, header);
        let kind = self.section_kind(row, &header.path);
        let context = self.live_body(row);
        let Some(mut target) = self.rows.get_mut(row).and_then(|r| r.collapsible.as_mut()) else {
            return;
        };
        for idx in &header.path {
            let Some(nested) = target.item_mut(*idx) else {
                return;
            };
            target = nested;
        }
        // A live row shows only its newest section: there the marker opens
        // that section for good, or folds it away when it is already open.
        let whole = match (live, kind) {
            (true, Some(kind)) => shows_whole(context, &header.path, kind, target),
            _ => true,
        };
        if live && !whole {
            target.toggle_pinned();
        } else {
            target.toggle();
        }
        let opening_diff = kind == Some(LineKind::Diff) && target.is_expanded();
        let pinned = target.open_state().pinned;
        self.pending_folds.insert(row);
        if self.rows[row].kind == LineKind::Changes {
            self.reading_diff = opening_diff;
        }
        if self.activity_row == Some(row)
            && let [index] = header.path.as_slice()
        {
            if pinned {
                self.activity.pinned.insert(*index);
            } else {
                self.activity.pinned.remove(index);
            }
        }
        // Opening a large diff should show its beginning even in a live row.
        let (_, start) = self.layout_viewport(self.area.height);
        let following = self.top.is_none();
        self.rewrap_row(row);
        self.top = if following && self.activity_row == Some(row) && !opening_diff {
            None
        } else {
            Some(start)
        };
    }

    /// Whether the header points into a section of the row that is still
    /// growing: such a row shows its newest section alone.
    fn live_section(&self, row: usize, header: &Header) -> bool {
        !header.path.is_empty()
            && self.activity_row == Some(row)
            && !self.rows[row]
                .collapsible
                .as_ref()
                .is_some_and(|body| body.open_state().pinned)
    }

    /// The kind of the section a header points at.
    fn section_kind(&self, row: usize, path: &[usize]) -> Option<LineKind> {
        let section = self.rows.get(row)?.collapsible.as_ref()?.section_at(path)?;
        match section {
            Section::Item { kind, .. } => Some(*kind),
            Section::Text(_) => None,
        }
    }

    /// Settles the live thinking row on the label, for reasoning the agent
    /// never reported a span for (a cancelled or interrupted window).
    fn stop_live_thinking(&mut self) {
        self.retire_thinking(THOUGHT_LABEL);
    }

    /// The agent owns the thinking clock; the transcript only renders the
    /// duration it reports. Reporting retires the row so nothing settles it
    /// back onto the bare label.
    fn report_thinking_done(&mut self, duration_ms: u64) {
        self.retire_thinking(&format_thought(Some(duration_ms)));
    }

    /// Settles the live thought on the label it is given: a thought beside
    /// calls folds into its own header, while a thought on its own keeps its
    /// body until the row is sealed.
    fn retire_thinking(&mut self, title: &str) {
        let Some(row) = self.activity_row else { return };
        let thought = self.activity.live_thinking_index();
        if self.activity.retire_thinking(&mut self.rows[row], title) {
            if thought.is_some_and(|idx| {
                self.rows[row]
                    .collapsible
                    .as_ref()
                    .is_some_and(|body| body.sections().len() == idx + 1)
            }) {
                self.rewrap_activity_tail(row, false);
            } else {
                self.rewrap_row(row);
            }
        }
    }

    /// Header lines that should shimmer: the activity's own title, and the
    /// live thought's header while one streams.
    fn shimmer_lines(&self) -> Vec<usize> {
        let Some(row) = self.activity_row else {
            return Vec::new();
        };
        if self.activity.thinking_live() || self.activity.tools_running() {
            self.activity_shimmer(row)
        } else {
            Vec::new()
        }
    }

    fn activity_shimmer(&self, row: usize) -> Vec<usize> {
        let mut lines: Vec<usize> = self.header_line(row, &[]).into_iter().collect();
        if let Some(idx) = self.activity.live_thinking_index()
            && let Some(line) = self.header_line(row, &[idx])
        {
            lines.push(line);
        }
        lines
    }

    fn header_line(&self, row: usize, path: &[usize]) -> Option<usize> {
        self.rows.get(row).and_then(|row| {
            let pos = row
                .headers
                .binary_search_by(|header| header.path.as_slice().cmp(path))
                .ok()?;
            Some(row.headers[pos].line)
        })
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.streaming.is_empty() && self.archive_rows == 0
    }

    fn is_live_text(&self) -> bool {
        self.stream_kind == LineKind::Text && !self.streaming.is_empty()
    }

    pub(super) fn copy_at(&self, idx: usize) -> LineCopy {
        if idx < self.history_lines {
            self.row_at_line(idx)
                .and_then(|row| self.layout(row).copies.get(idx - self.row_offsets[row]))
                .cloned()
                .unwrap_or(LineCopy::Visual)
        } else {
            self.stream_copies
                .get(idx - self.history_lines)
                .cloned()
                .unwrap_or(LineCopy::Visual)
        }
    }

    pub(super) fn selected_text(&self) -> Option<String> {
        let (start, end) = self.normalized_sel()?;
        let mut buf = CopyBuf::new();
        let mut idx = start.line;
        while idx <= end.line {
            // A selection may cover the whole session. Rebuild cold rows one
            // at a time without bringing them all back into the display cache.
            let temporary;
            let (layout_start, lines, copies) = if let Some(row) = self.row_at_line(idx) {
                let layout = if let Some(cached) = self.layouts[row].get() {
                    cached
                } else {
                    temporary = self.build_layout(row).0;
                    &temporary
                };
                (self.row_offsets[row], &layout.lines, &layout.copies)
            } else {
                (
                    self.history_lines,
                    &self.wrapped_stream,
                    &self.stream_copies,
                )
            };
            let stop = (layout_start + lines.len()).min(end.line + 1);
            if stop <= idx {
                break;
            }
            for offset in idx - layout_start..stop - layout_start {
                let line = &lines[offset];
                let from = if idx == start.line { start.col } else { 0 };
                let to = if idx == end.line {
                    end.col
                } else {
                    line_display_width(line)
                };
                buf.push(&copies[offset], line, from, to, idx > start.line);
                idx += 1;
            }
        }
        buf.finish()
    }
}

impl Transcript {
    fn resume_following(&mut self) {
        self.reading_diff = false;
        self.follow_hint = None;
        self.top = None;
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent, _state: &State) -> KeyResult {
        match key.code {
            KeyCode::End if self.top.is_some() && key.modifiers.is_empty() => {
                self.resume_following();
                KeyResult::Handled
            }
            KeyCode::PageUp => {
                let page = u16::try_from(self.height().max(1)).unwrap_or(u16::MAX);
                self.scroll_up(page);
                KeyResult::Handled
            }
            KeyCode::PageDown => {
                let page = u16::try_from(self.height().max(1)).unwrap_or(u16::MAX);
                self.scroll_down(page);
                KeyResult::Handled
            }
            _ => KeyResult::Ignored,
        }
    }

    pub(crate) fn handle_mouse(&mut self, mouse: MouseEvent, _state: &State) -> KeyResult {
        let in_area = self.area.contains(ratatui::layout::Position {
            x: mouse.column,
            y: mouse.row,
        });
        match mouse.kind {
            MouseEventKind::ScrollUp if in_area => {
                if !self.scroll_prompt_at(mouse.column, mouse.row, -PROMPT_WHEEL_STEP) {
                    self.scroll_up(MOUSE_SCROLL_STEP);
                }
                self.update_hover(in_area, mouse.row);
                KeyResult::Handled
            }
            MouseEventKind::ScrollDown if in_area => {
                if !self.scroll_prompt_at(mouse.column, mouse.row, PROMPT_WHEEL_STEP) {
                    self.scroll_down(MOUSE_SCROLL_STEP);
                }
                self.update_hover(in_area, mouse.row);
                KeyResult::Handled
            }
            MouseEventKind::Down(MouseButton::Left)
                if in_area && self.follow_hint == Some(mouse.row) =>
            {
                self.last_click = None;
                self.resume_following();
                KeyResult::Handled
            }
            MouseEventKind::Down(MouseButton::Left) if in_area => {
                self.begin_selection(mouse.column, mouse.row);
                KeyResult::Handled
            }
            MouseEventKind::Drag(MouseButton::Left) | MouseEventKind::Moved if self.dragging => {
                self.update_selection(mouse.column, mouse.row);
                KeyResult::Handled
            }
            MouseEventKind::Moved => {
                if self.update_hover(in_area, mouse.row) {
                    KeyResult::Handled
                } else {
                    KeyResult::Ignored
                }
            }
            MouseEventKind::Up(MouseButton::Left) if in_area || self.dragging => {
                if self.dragging {
                    self.update_selection(mouse.column, mouse.row);
                }
                let selected = self.normalized_sel().is_some();
                let copied = self.end_selection();
                if copied || selected {
                    self.last_click = None;
                }
                if copied {
                    KeyResult::Action(Action::Notify("Copied!".into()))
                } else {
                    KeyResult::Handled
                }
            }
            _ => KeyResult::Ignored,
        }
    }

    pub(crate) fn on_event(&mut self, ev: &AppEvent) {
        match &ev.kind {
            AppEventKind::Agent(env) => match &env.event {
                AgentEvent::Stream(StreamEvent::ThinkingDelta { text }) => {
                    self.push_thinking(THINKING_LABEL, text, true);
                }
                AgentEvent::Stream(StreamEvent::ThinkingDone { duration_ms }) => {
                    self.report_thinking_done(*duration_ms);
                }
                AgentEvent::Stream(StreamEvent::TextDelta { text }) => {
                    self.stop_live_thinking();
                    // A newline or a run of spaces is not a row: flushing it
                    // later drops it. Sealing here would still close the
                    // activity, so the next tool call starts a second row.
                    if has_visible_text(&self.streaming) || has_visible_text(text) {
                        self.seal_activity();
                    }
                    self.push_stream(LineKind::Text, text);
                }
                AgentEvent::Tool(ToolEvent::ApprovalRequested { view, .. }) => {
                    self.stop_live_thinking();
                    self.flush_streaming();
                    // The call starts after the approval, so it belongs to a
                    // fresh activity below the notice.
                    self.seal_activity();
                    self.push_row(
                        LineKind::Approval,
                        &format!("approval required · {}", view.summary),
                    );
                }
                AgentEvent::Tool(ToolEvent::Started {
                    call_id,
                    name,
                    view,
                }) => {
                    self.stop_live_thinking();
                    self.flush_streaming();
                    self.note_tool_start(&call_id.0.to_string(), name, view);
                }
                AgentEvent::Tool(ToolEvent::Finished {
                    call_id,
                    name,
                    result,
                    detail,
                    ..
                }) => {
                    self.finish_tool(&call_id.0.to_string(), name, result, detail.as_deref());
                }
                AgentEvent::Turn(TurnEvent::StepFinished {
                    stop: StepStop::ContinuationRequested,
                    ..
                }) => self.flush_streaming(),
                AgentEvent::Turn(TurnEvent::StepFinished {
                    stop: StepStop::CandidateDiscarded,
                    ..
                }) => {
                    self.take_stream();
                }
                AgentEvent::Tool(ToolEvent::OutputDelta { .. })
                | AgentEvent::Tool(ToolEvent::QuestionAsked { .. })
                | AgentEvent::Turn(TurnEvent::Context { .. } | TurnEvent::Started)
                | AgentEvent::Turn(TurnEvent::ToolDiscovery { .. })
                | AgentEvent::Turn(TurnEvent::StepStarted { .. })
                | AgentEvent::Turn(TurnEvent::StepFinished { .. })
                | AgentEvent::Turn(TurnEvent::StepRejected { .. })
                | AgentEvent::Usage { .. }
                | AgentEvent::TodosChanged { .. } => {}
                AgentEvent::Turn(TurnEvent::UserAppended { text, .. }) => {
                    self.flush_streaming();
                    self.push_prompt(LineKind::User, text);
                }
                AgentEvent::Turn(TurnEvent::Prompt { text }) => {
                    self.flush_streaming();
                    self.start_user_turn(text);
                }
                AgentEvent::Turn(TurnEvent::NoticeAppended { text }) => {
                    self.flush_streaming();
                    self.push_row(LineKind::System, notice_body(text));
                }
                AgentEvent::Turn(TurnEvent::ProviderRetried {
                    retry, waited_ms, ..
                }) => {
                    // A wait that was short is the provider catching its
                    // breath; a wait that was long is what the user was
                    // waiting for, and says so.
                    if *waited_ms >= RETRY_NOTICE_MIN_WAIT_MS {
                        self.flush_streaming();
                        self.push_row(
                            LineKind::System,
                            &format!("{PROVIDER_RETRIED} (retry {retry}, waited {waited_ms}ms)"),
                        );
                    }
                }
                AgentEvent::Turn(TurnEvent::LoopLimitReached { max_iters, .. }) => {
                    self.stop_live_thinking();
                    self.flush_streaming();
                    self.seal_activity();
                    self.push_row(
                        LineKind::System,
                        &format!("{LOOP_LIMIT_REACHED} ({max_iters} iterations)"),
                    );
                }
                AgentEvent::Turn(TurnEvent::Completed { duration_ms, .. }) => {
                    self.end_turn(*duration_ms);
                }
                AgentEvent::Turn(TurnEvent::Cancelled { duration_ms, .. }) => {
                    self.settle_pending();
                    self.push_outcome(Outcome::Cancelled, *duration_ms);
                }
                AgentEvent::Turn(TurnEvent::Failed {
                    error, duration_ms, ..
                }) => {
                    self.settle_pending();
                    self.push_report(&Report::from_wire(error.code, &error.message));
                    self.push_outcome(Outcome::Failed, *duration_ms);
                }
            },
            AppEventKind::Shell(ev) => match ev {
                ShellEvent::Started { .. } => {}
                ShellEvent::Finished {
                    output, exit_code, ..
                } => self.push_shell_output(output, *exit_code == 0),
                ShellEvent::Failed { error, output, .. } => {
                    let body = if output.is_empty() { error } else { output };
                    self.push_shell_output(body, false);
                }
            },
            AppEventKind::Compaction(ev) => match ev {
                CompactionEvent::Completed { .. } if self.archive_rows == 0 => {
                    self.push_row(LineKind::System, "context compacted");
                    self.push_separator();
                }
                CompactionEvent::Cancelled => {
                    self.push_row(LineKind::System, COMPACTION_CANCELLED);
                    self.push_separator();
                }
                _ => {}
            },
            AppEventKind::HistoryChanged { .. }
            | AppEventKind::Exited
            | AppEventKind::Subagent(_)
            | AppEventKind::Plugin { .. }
            | AppEventKind::Notification { .. }
            | AppEventKind::InputStarted(_)
            | AppEventKind::RequestResolved { .. } => {}
            AppEventKind::ImagesRejected { report, .. } if report.code().is_unknown() => {
                self.finish_error(&Report::new(Code::AttachmentFailed, ""))
            }
            AppEventKind::ImagesRejected { report, .. } | AppEventKind::Error(report) => {
                self.finish_error(report)
            }
        }
    }

    pub(crate) fn draw(&mut self, f: &mut Frame<'_>, area: Rect, state: &State) {
        let resized = area.width != self.area.width;
        self.area = area;
        if resized {
            self.rewrap_all();
        } else if self.stream_dirty {
            self.rewrap_stream();
        }

        self.trim_layouts();
        let (prompt_range, content_start) = self.layout_viewport(area.height);
        self.sticky_prompt = None;
        let sel = self.normalized_sel();
        let mut content_area = area;
        if let Some((prompt_start, prompt_end)) = prompt_range {
            let frame_len = prompt_end.saturating_sub(prompt_start);
            let height = frame_len
                .min(MAX_STICKY_PROMPT_ROWS)
                .min(usize::from(area.height));
            if height > 0 {
                let row = self.row_at_line(prompt_start).expect("visible prompt");
                let offset = prompt_start - self.row_offsets[row];
                let mut window = sticky_prompt_window(&self.layout(row).lines[offset..], height);
                for (offset, line) in &mut window {
                    paint_selection(line, prompt_start + *offset, sel);
                }
                let lines: Vec<_> = window.into_iter().map(|(_, line)| line).collect();
                let height = u16::try_from(height).unwrap_or(area.height);
                let prompt_area = Rect::new(area.x, area.y, area.width, height);
                paint_visible(f, prompt_area, &lines);
                content_area.y = content_area.y.saturating_add(height);
                content_area.height = content_area.height.saturating_sub(height);
                self.sticky_prompt = Some((prompt_start, height));
            }
        }

        let height = content_area.height as usize;
        let total = self.total_lines();
        let start = content_start;
        self.render_start = start;
        let end = start.saturating_add(height).min(total);
        let mut visible: Vec<_> = (start..end)
            .filter_map(|i| self.line_at(i).map(Cow::Borrowed))
            .collect();
        let phase = shimmer_phase();
        for header in self.shimmer_lines() {
            if header >= start
                && let Some(line) = visible.get_mut(header - start)
            {
                *line = Cow::Owned(apply_shimmer(line, phase));
            }
        }
        if let Some(header) = &self.hovered_collapsible {
            for y in header.line.max(start)..(header.line + header.height).min(end) {
                if let Some(line) = visible.get_mut(y - start) {
                    *line = Cow::Owned(apply_hover(line, self.width()));
                }
            }
        }
        if self.is_live_text()
            && end == total
            && (state.frame / CARET_FRAMES).is_multiple_of(CARET_BLINK)
        {
            place_stream_caret(
                &mut visible,
                self.width(),
                height,
                !self.wrapped_stream.is_empty(),
            );
        }
        for (i, line) in visible.iter_mut().enumerate() {
            paint_selection(line, start + i, sel);
        }
        let mut follow_hint = None;
        if self.reading_diff
            && end < total
            && height > 1
            && sel.is_none()
            && let Some(last) = visible.last_mut()
        {
            follow_hint = Some(content_area.bottom() - 1);
            *last = Cow::Owned(Line::styled(
                format!(" ↓ {} lines below · End", total - end + 1),
                theme::dim(),
            ));
        }
        // Leave the last column unwritten. A glyph there arms pending wrap,
        // which opens a blank row and the caret lands under it.
        paint_rows(f, content_area, &visible, !self.is_live_text());
        self.follow_hint = follow_hint;
    }
}

#[cfg(test)]
fn timed_messages(messages: &[Message]) -> Vec<(Arc<Message>, u64, Option<u64>)> {
    messages
        .iter()
        .cloned()
        .map(|message| (Arc::new(message), 0, None))
        .collect()
}

/// Puts the caret on the last stream row when one column remains before the
/// screen edge, and on the following row when that line already ends there.
/// The extra row replaces the top of a full viewport so the caret is not
/// clipped, and nothing is inserted between the text and the caret.
fn place_stream_caret(
    visible: &mut Vec<Cow<'_, Line<'static>>>,
    width: usize,
    height: usize,
    on_tail: bool,
) {
    let on_last = on_tail
        && visible
            .last()
            .is_some_and(|line| fits_stream_caret(line, width, STREAM_CARET));
    if on_last {
        visible
            .last_mut()
            .expect("stream row")
            .to_mut()
            .spans
            .push(Span::styled(STREAM_CARET, theme::assistant()));
        return;
    }
    if visible.len() >= height && height > 0 {
        visible.remove(0);
    }
    visible.push(Cow::Owned(stream_caret_line(STREAM_CARET)));
}

/// Whether `text` survives as a transcript row. Newlines and other
/// whitespace are dropped before a row is kept.
fn has_visible_text(text: &str) -> bool {
    text.chars().any(|c| !c.is_whitespace())
}

/// A result body, or the placeholder the transcript shows for no output.
fn result_body(body: &str) -> &str {
    if body.is_empty() { NO_OUTPUT } else { body }
}

/// What a notice says, without the mark a persisted one carries. A live
/// notice arrives without it, so a notice reads the same whichever way it
/// reached the transcript. Only its tally line is drawn: the report it
/// carries is for the model, and the subagent's own view shows it.
fn notice_body(text: &str) -> &str {
    let body = oven_app::notice_body(text).unwrap_or(text).trim();
    body.lines().next().unwrap_or(body)
}

/// What a standalone call should append. A success with no output adds nothing.
fn standalone_output(ok: bool, output: &str) -> Option<String> {
    let body = trim_message(output);
    if ok && body.is_empty() {
        None
    } else {
        Some(result_body(&body).to_string())
    }
}

/// How far a wrapped line count moved, signed: lengths are bounded by memory,
/// so the impossible case saturates rather than wrapping around.
fn shift_of(before: usize, after: usize) -> isize {
    let before = isize::try_from(before).unwrap_or(isize::MAX);
    let after = isize::try_from(after).unwrap_or(isize::MAX);
    after.saturating_sub(before)
}

/// A selection end that moved with the row it sits in; the ones above the row
/// kept their lines.
fn shift_pos(pos: SelPos, edge: usize, delta: isize) -> SelPos {
    if pos.line < edge {
        return pos;
    }
    SelPos {
        line: pos.line.saturating_add_signed(delta),
        col: pos.col,
    }
}

fn paint_selection(line: &mut Cow<'_, Line<'static>>, idx: usize, sel: Option<(SelPos, SelPos)>) {
    let Some((start, end)) = sel else {
        return;
    };
    if idx < start.line || idx > end.line {
        return;
    }
    let width = line_display_width(line);
    let from = if idx == start.line { start.col } else { 0 };
    let to = if idx == end.line { end.col } else { width };
    *line = Cow::Owned(highlight_line(line, from, to));
}

fn result_text(content: &[ContentBlock]) -> String {
    content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Wall time a persisted turn took; `0` when the session predates timestamps.
fn turn_elapsed(started_at: Option<u64>, ended_at: u64) -> u64 {
    started_at
        .map(|start| ended_at.saturating_sub(start))
        .unwrap_or(0)
}

#[cfg(test)]
mod cache_tests {
    use super::{CACHE_MARGIN, LineKind, SelPos, Transcript};
    use crate::core::component::State;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn cold_rows_scroll_and_copy_like_warm_rows_across_resize() {
        let mut t = Transcript::new();
        for i in 0..200 {
            t.push_row(
                LineKind::Text,
                &format!("**第{i}行** 🦀 abcdefghijklmnop\n\n```rust\nlet x = {i};\n```"),
            );
        }
        for width in [32, 80, 18] {
            let mut terminal = Terminal::new(TestBackend::new(width, 16)).unwrap();
            let mut draw = |t: &mut Transcript| {
                terminal
                    .draw(|f| t.draw(f, f.area(), &State::new()))
                    .unwrap();
                terminal.backend().buffer().clone()
            };
            draw(&mut t);
            let lines = t.total_lines();
            let first = t.line_at(0).unwrap().clone();
            t.select_anchor = Some(SelPos { line: 0, col: 0 });
            t.select_head = Some(SelPos {
                line: lines - 1,
                col: width.into(),
            });
            let expected = t.wrapped();
            let text = t.selected_text().unwrap();
            assert!(text.contains("🦀") && text.contains("let x = 199;"));
            t.trim_layouts();
            let retained = t.resident.borrow().len();
            assert!(retained < CACHE_MARGIN);
            assert!(t.layouts[0].get().is_none());
            assert_eq!(t.selected_text().unwrap(), text);
            assert_eq!(t.resident.borrow().len(), retained);
            t.clear_selection();
            t.scroll_up(u16::MAX);
            let screen = draw(&mut t);
            assert_eq!(t.line_at(0), Some(&first));
            t.scroll_down(u16::MAX);
            draw(&mut t);
            assert!(t.layouts[0].get().is_none());
            t.scroll_up(u16::MAX);
            assert_eq!(draw(&mut t), screen);
            t.scroll_down(u16::MAX);
            draw(&mut t);
            assert_eq!(t.total_lines(), lines);
            assert_eq!(t.wrapped(), expected);
        }
    }
}
