use std::borrow::Cow;
use std::f32::consts::TAU;
use std::mem;
use std::time::{SystemTime, UNIX_EPOCH};

use ratatui::Frame;
use ratatui::buffer::CellDiffOption;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::collapsible::{Collapsible, Section};
use super::kinds::{
    COLLAPSED_MARKER, EXPANDED_MARKER, Header, LINE_INDENT, LineKind, MESSAGE_INDENT,
};
use super::markdown::{LineCopy, MdLine, layout_table, render_markdown};
use crate::core::shell;
use crate::core::theme;

pub(super) struct Buf<'a> {
    pub lines: &'a mut Vec<Line<'static>>,
    pub copies: &'a mut Vec<LineCopy>,
}

impl Buf<'_> {
    pub(super) fn push_visual(&mut self, line: Line<'static>) {
        self.lines.push(line);
        self.copies.push(LineCopy::Visual);
    }

    fn push_md(
        &mut self,
        line: Line<'static>,
        md: &MdLine,
        origin: usize,
        from: usize,
        to: usize,
        break_before: bool,
    ) {
        self.lines.push(line);
        self.copies.push(LineCopy::Markdown(md.copy_window(
            origin,
            from,
            to,
            break_before,
        )));
    }

    fn len(&self) -> usize {
        self.lines.len()
    }
}

pub(super) const MAX_SHELL_DISPLAY_LINES: usize = 100;
/// Rows a prompt frame may occupy, borders included. A longer prompt scrolls
/// inside this window, so the box stays this tall while it is pinned and while
/// a scroll draws it in the transcript.
pub(super) const MAX_STICKY_PROMPT_ROWS: usize = 8;
/// Body rows visible inside that window, once the top and bottom rules are set aside.
pub(super) const PROMPT_BODY_SLOTS: usize = MAX_STICKY_PROMPT_ROWS - 2;
pub(super) const THINKING_LABEL: &str = "Thinking...";
pub(super) const THOUGHT_LABEL: &str = "Thought";
pub(super) const RESULT_LABEL: &str = "Result";
const EARLIER_LINES: &str = "earlier lines";
const ELLIPSIS: &str = "…";
const MS_PER_SECOND: u64 = 1000;
const MS_PER_TENTH: u64 = 100;
const TENTHS_PER_SECOND: u64 = 10;
const MS_PER_MINUTE: u64 = 60_000;
const PERIOD_MS: u128 = 1400;
const PERIOD: f32 = 1400.0;
const SHADE_MIN: f32 = 88.0;
const SHADE_MAX: f32 = 220.0;
const WORKED_FOR: &str = "Worked for";
const THOUGHT_FOR: &str = "Thought for";
/// Border plus one padding column on each side of a framed prompt.
const PROMPT_FRAME_COLS: usize = 4;
const PROMPT_CORNER_COLS: usize = 2;

fn format_duration(ms: u64) -> String {
    let mins = ms / MS_PER_MINUTE;
    let rest = ms % MS_PER_MINUTE;
    let secs = if mins == 0 {
        let tenths = rest / MS_PER_TENTH;
        let whole = tenths / TENTHS_PER_SECOND;
        let frac = tenths % TENTHS_PER_SECOND;
        if frac == 0 {
            whole.to_string()
        } else {
            format!("{whole}.{frac}")
        }
    } else {
        (rest / MS_PER_SECOND).to_string()
    };
    if mins == 0 {
        format!("{secs}s")
    } else {
        format!("{mins}m {secs}s")
    }
}

/// Trailing line of a finished turn: how long the agent took, or nothing at all
/// when the duration is unknown.
pub(super) fn format_elapsed(ms: u64) -> String {
    format!("{WORKED_FOR} {}", format_duration(ms))
}

/// Trailing line of a turn that ended without an answer: how it ended, and how
/// long the turn ran.
pub(super) fn format_outcome(outcome: &str, ms: u64) -> String {
    format!("{outcome} after {}", format_duration(ms))
}

/// Header for a thinking row: the duration the agent reported, or a bare label
/// when the row carries no timed span.
pub(super) fn format_thought(ms: Option<u64>) -> String {
    match ms {
        Some(ms) => format!("{THOUGHT_FOR} {}", format_duration(ms)),
        None => THOUGHT_LABEL.to_string(),
    }
}

pub(crate) fn paint_visible(f: &mut Frame<'_>, area: Rect, lines: &[Cow<'_, Line<'static>>]) {
    paint_rows(f, area, lines, true);
}

/// Paints `lines`. `write_last_column` is false while a reply streams: a glyph
/// in that column arms pending wrap, so the next row — the caret — lands under
/// a blank one.
pub(crate) fn paint_rows(
    f: &mut Frame<'_>,
    area: Rect,
    lines: &[Cow<'_, Line<'static>>],
    write_last_column: bool,
) {
    let buf = f.buffer_mut();
    let area = area.intersection(*buf.area());
    if area.width == 0 {
        return;
    }
    for (y, line) in (area.top()..area.bottom()).zip(lines) {
        buf.set_line(area.left(), y, line, area.width);
    }
    let last = area.right() - 1;
    for y in area.top()..area.bottom() {
        // Wide CJK glyphs leave a stale trailing cell on Windows, so the cell
        // after each of them is forced to repaint. The rest of the area is
        // left to the diff, which skips the cells that did not change.
        for x in area.left()..last {
            if UnicodeWidthStr::width(buf[(x, y)].symbol()) > 1 {
                buf[(x + 1, y)].set_diff_option(CellDiffOption::AlwaysUpdate);
            }
        }
        let edge = &mut buf[(last, y)];
        edge.set_diff_option(if write_last_column {
            CellDiffOption::AlwaysUpdate
        } else {
            CellDiffOption::Skip
        });
    }
}

pub(super) fn collect_lines<'a>(
    history: &'a [Line<'static>],
    stream: &'a [Line<'static>],
    start: usize,
    end: usize,
) -> Vec<Cow<'a, Line<'static>>> {
    let n = history.len();
    let cut = start.min(n).min(end);
    let h = &history[cut..end.min(n)];
    let s = &stream[start.saturating_sub(n)..end.saturating_sub(n)];
    h.iter().chain(s).map(Cow::Borrowed).collect()
}

pub(super) fn trim_message(text: &str) -> String {
    text.trim_matches(|c: char| c == '\n' || c == '\r')
        .to_string()
}

/// Fraction of the shimmer period the current time sits at.
#[allow(
    clippy::cast_precision_loss,
    reason = "the offset is reduced modulo PERIOD_MS, which is exact in f32"
)]
pub(super) fn shimmer_phase() -> f32 {
    let phase_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() % PERIOD_MS);
    phase_ms as f32 / PERIOD
}

/// Waves a line's body through a grey gradient, brightest at the sweep's
/// peak. The leading gutter span keeps its own style, so the marker stays put.
pub(super) fn apply_shimmer(line: &Line<'static>, phase: f32) -> Line<'static> {
    match line.spans.as_slice() {
        [head, rest @ ..] => {
            let body: String = rest.iter().map(|s| s.content.as_ref()).collect();
            if body.is_empty() {
                return line.clone();
            }
            let mut spans = vec![head.clone()];
            spans.extend(shimmer_body(&body, phase));
            Line::from(spans)
        }
        _ => line.clone(),
    }
}

fn shimmer_body(text: &str, phase: f32) -> Vec<Span<'static>> {
    let n = to_f32(text.chars().count()).max(1.0);
    text.chars()
        .enumerate()
        .map(|(i, ch)| {
            let wave = ((to_f32(i) / n - phase) * TAU).cos() * 0.5 + 0.5;
            Span::styled(ch.to_string(), Style::default().fg(thinking_shade(wave)))
        })
        .collect()
}

/// Character offsets in `f32`; shimmer lines are far too short for the
/// saturation to be observable.
#[inline]
fn to_f32(n: usize) -> f32 {
    f32::from(u16::try_from(n).unwrap_or(u16::MAX))
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the clamped shade always lands inside the u8 range"
)]
fn thinking_shade(t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    let shade = (SHADE_MIN + (SHADE_MAX - SHADE_MIN) * t) as u8;
    Color::Rgb(shade, shade, shade)
}

fn earlier_lines(skipped: usize) -> String {
    format!("{ELLIPSIS} {skipped} {EARLIER_LINES}")
}

/// Left margin every row at nesting `depth` shares, so bodies line up.
fn indent(depth: usize) -> String {
    format!("{MESSAGE_INDENT}{}", LINE_INDENT.repeat(depth))
}

fn body_prefix(depth: usize) -> String {
    format!("{}{LINE_INDENT}", indent(depth))
}

fn marker_prefix(collapsible: &Collapsible, depth: usize) -> String {
    marker_with(collapsible.is_expanded(), depth)
}

/// The marker of a block, whether or not it shows its whole body.
fn marker_with(expanded: bool, depth: usize) -> String {
    let marker = if expanded {
        EXPANDED_MARKER
    } else {
        COLLAPSED_MARKER
    };
    format!("{}{marker}", indent(depth))
}

pub(super) fn tail_lines(text: &str, max: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= max {
        return text.to_string();
    }
    let skip = lines.len() - max;
    format!("{}\n{}", earlier_lines(skip), lines[skip..].join("\n"))
}

pub(super) fn wrap_row_into(
    buf: &mut Buf<'_>,
    kind: LineKind,
    text: &str,
    width: usize,
    separator: bool,
    prompt_scroll: usize,
) -> usize {
    if separator {
        buf.push_visual(Line::from(""));
    }
    if let Some(frame) = PromptFrame::of(kind)
        && width > PROMPT_FRAME_COLS + frame.marker.width()
    {
        return wrap_prompt_frame_into(buf, &frame, text, width, prompt_scroll);
    }
    if kind == LineKind::Separator {
        if text.is_empty() {
            buf.push_visual(Line::from(""));
        } else {
            wrap_body_into(buf, kind, text, width);
        }
        return 0;
    }
    wrap_body_into(buf, kind, text, width);
    0
}

pub(super) fn wrap_body_into(buf: &mut Buf<'_>, kind: LineKind, text: &str, width: usize) {
    if kind == LineKind::Text {
        wrap_markdown_into(buf, &render_markdown(text), width);
        return;
    }
    for line in format_lines(kind, text) {
        wrap_line_into(buf, &line, width, kind);
    }
}

/// How the composer looked when a prompt was submitted: its border, prompt
/// marker and text colors.
struct PromptFrame {
    border: Style,
    marker: &'static str,
    marker_style: Style,
    body: Style,
}

impl PromptFrame {
    fn of(kind: LineKind) -> Option<Self> {
        let (border, body) = match kind {
            LineKind::User => (theme::border_idle(), Style::default()),
            LineKind::Shell => (kind.style(), kind.style()),
            _ => return None,
        };
        Some(Self {
            border,
            marker: kind.gutter(),
            marker_style: kind.style(),
            body,
        })
    }
}

/// Frames a submitted prompt like the composer, so it reads as input rather
/// than an answer. Body lines are `[left edge, marker, text, padded right edge]`;
/// the marker stays on the first visible line. Returns how many body lines the
/// text wrapped to, including the ones the window scrolled off.
fn wrap_prompt_frame_into(
    buf: &mut Buf<'_>,
    frame: &PromptFrame,
    text: &str,
    width: usize,
    prompt_scroll: usize,
) -> usize {
    let style = frame.border;
    let set = theme::border_type().to_border_set();
    let rule = |left: &str, fill: &str, right: &str| {
        let fill = fill.repeat(width - PROMPT_CORNER_COLS);
        Line::from(Span::styled(format!("{left}{fill}{right}"), style))
    };
    let marker_width = frame.marker.width();
    let body_width = width - PROMPT_FRAME_COLS - marker_width;
    let left_edge = format!("{} ", set.vertical_left);
    let continuation = " ".repeat(marker_width);
    let mut chunks = Vec::new();
    for part in trim_message(text).split('\n') {
        let mut rest = part.strip_suffix('\r').unwrap_or(part);
        loop {
            let (chunk, next) = split_at_width(rest, body_width);
            chunks.push(chunk.to_string());
            if next.is_empty() {
                break;
            }
            rest = next;
        }
    }
    let body_rows = chunks.len();
    let scroll = prompt_scroll.min(body_rows.saturating_sub(PROMPT_BODY_SLOTS));
    buf.push_visual(rule(set.top_left, set.horizontal_top, set.top_right));
    let mut marker: &str = frame.marker;
    for chunk in chunks.into_iter().skip(scroll).take(PROMPT_BODY_SLOTS) {
        let pad = " ".repeat(body_width.saturating_sub(chunk.width()));
        buf.push_visual(Line::from(vec![
            Span::styled(left_edge.clone(), style),
            Span::styled(
                mem::replace(&mut marker, &continuation).to_string(),
                frame.marker_style,
            ),
            Span::styled(chunk, frame.body),
            Span::styled(format!("{pad} {}", set.vertical_right), style),
        ]));
    }
    buf.push_visual(rule(
        set.bottom_left,
        set.horizontal_bottom,
        set.bottom_right,
    ));
    body_rows
}

/// The pinned prompt inside `height` rows, still closed. Each entry is the
/// source offset in `lines` and the line itself: a short viewport keeps the
/// bottom rule, so the last screen row is not the next source line.
pub(super) fn sticky_prompt_window<'a>(
    lines: &'a [Line<'static>],
    height: usize,
) -> Vec<(usize, Cow<'a, Line<'static>>)> {
    let frame_len = lines.len();
    let rows = height.min(frame_len);
    (0..rows)
        .map(|rel| {
            let idx = sticky_row_index(frame_len, rows, rel);
            (idx, Cow::Borrowed(&lines[idx]))
        })
        .collect()
}

/// Source offset of screen row `rel_y` in a prompt frame of `frame_len` lines
/// drawn into `height` rows.
pub(super) fn sticky_row_index(frame_len: usize, height: usize, rel_y: usize) -> usize {
    if frame_len == 0 {
        return 0;
    }
    let last = frame_len - 1;
    let head = height.saturating_sub(1).min(last);
    if rel_y < head { rel_y } else { last }
}

pub(super) fn apply_hover(line: &Line<'static>, width: usize) -> Line<'static> {
    let hover = theme::hover();
    let mut spans: Vec<Span<'static>> = line
        .spans
        .iter()
        .map(|span| Span::styled(span.content.clone(), span.style.patch(hover)))
        .collect();
    let pad = width.saturating_sub(line_display_width(line));
    if pad > 0 {
        spans.push(Span::styled(" ".repeat(pad), hover));
    }
    Line::from(spans)
}

/// What a row that is still growing shows.
#[derive(Clone, Copy, Default)]
pub(super) struct Live {
    pub newest_only: bool,
    /// Earlier sections are already in the transcript's wrapped buffer.
    pub first_section: usize,
    /// The row is still being written to.
    pub growing: bool,
    /// The section that is still being written, if any.
    pub streaming: Option<usize>,
    /// The row's own text is a thought: it is written line by line, so only
    /// the line it is on shows.
    pub thought: bool,
}

impl Live {
    /// The same context one level down: nothing below the row's own sections
    /// can be the one being written.
    fn nested(self) -> Self {
        Self {
            streaming: None,
            first_section: 0,
            ..self
        }
    }
}

/// What a section of a growing row shows: a thought is a stream that shows
/// the line it is on, a diff the reader opened shows whole, a section the user
/// opened is theirs, and a finished one shows its title alone.
#[derive(Clone, Copy, PartialEq)]
enum Body {
    Whole,
    Line,
    None,
}

fn section_body(live: Live, index: usize, kind: LineKind, detail: &Collapsible) -> Body {
    if !live.growing {
        return if detail.is_expanded() {
            Body::Whole
        } else {
            Body::None
        };
    }
    // A thought is a stream: it shows the line it is on and never all of it,
    // not even once the user opens it and not even in a row the user opened.
    // The whole thought waits for the turn to end.
    if kind == LineKind::Thinking {
        return if live.streaming == Some(index) || detail.open_state().pinned {
            Body::Line
        } else {
            Body::None
        };
    }
    // A diff the reader opened shows whole: it is the work itself. It waits
    // folded until then.
    if kind == LineKind::Diff && detail.is_expanded() {
        return Body::Whole;
    }
    // A section the user opened is theirs.
    if detail.open_state().pinned {
        return Body::Whole;
    }
    Body::None
}

/// Whether the marker of a section reads as open: it does when the section
/// shows its whole body, and when the user opened it — a thought stays one row
/// either way.
fn marker_open(live: Live, body: Body, detail: &Collapsible) -> bool {
    if !live.growing {
        return detail.is_expanded();
    }
    body == Body::Whole || detail.open_state().pinned
}

/// Whether the user opened this section: its body is theirs to keep.
fn opened(section: &Section) -> bool {
    match section {
        Section::Item { detail, .. } => detail.open_state().pinned,
        Section::Text(_) => false,
    }
}

/// Whether the section a header points at shows its whole body right now.
pub(super) fn shows_whole(
    live: Live,
    path: &[usize],
    kind: LineKind,
    detail: &Collapsible,
) -> bool {
    // Only a section of the row itself can be the one being written.
    match path.first().copied().filter(|_| path.len() == 1) {
        Some(index) => section_body(live, index, kind, detail) == Body::Whole,
        None => detail.is_expanded(),
    }
}

/// Wraps a collapsible row and returns its markers: the row's own header
/// first, then one per nested item that is currently rendered.
pub(super) fn wrap_collapsible_into(
    buf: &mut Buf<'_>,
    kind: LineKind,
    title: &str,
    collapsible: &Collapsible,
    width: usize,
    live: Live,
    separator: bool,
) -> Vec<Header> {
    if separator {
        buf.push_visual(Line::from(""));
    }
    let mut headers = vec![wrap_title(buf, kind, title, collapsible, width)];
    if collapsible.is_expanded() {
        headers.extend(wrap_open_body(buf, collapsible, kind, width, live));
    }
    headers
}

pub(super) fn wrap_title(
    buf: &mut Buf<'_>,
    kind: LineKind,
    title: &str,
    collapsible: &Collapsible,
    width: usize,
) -> Header {
    let style = kind.style();
    let header = Line::from(vec![
        Span::styled(marker_prefix(collapsible, 0), style),
        Span::styled(title.to_string(), style),
    ]);
    let line = buf.len();
    wrap_marker(buf, header, width, kind);
    Header {
        line,
        height: buf.len() - line,
        body_lines: 0,
        path: Vec::new(),
    }
}

pub(super) fn wrap_open_body(
    buf: &mut Buf<'_>,
    collapsible: &Collapsible,
    kind: LineKind,
    width: usize,
    live: Live,
) -> Vec<Header> {
    if live.growing && !collapsible.open_state().pinned {
        wrap_live_body(buf, collapsible, kind, width, live)
    } else {
        wrap_sections_into(buf, collapsible, kind, width, 0, &[], live)
    }
}

/// The body of a row that is still growing: the sections the user opened and
/// the newest one, so a growing row cannot scroll older rows out of the view
/// and an opened section keeps its place as more arrives.
fn wrap_live_body(
    buf: &mut Buf<'_>,
    collapsible: &Collapsible,
    kind: LineKind,
    width: usize,
    live: Live,
) -> Vec<Header> {
    let sections = collapsible.sections();
    let newest = sections.len().saturating_sub(1);
    let mut headers = Vec::new();
    let first = if live.newest_only {
        newest
    } else {
        live.first_section
    };
    for (index, section) in sections.iter().enumerate().skip(first) {
        if index != newest && !opened(section) {
            continue;
        }
        match section {
            Section::Text(text) => {
                wrap_live_text_into(buf, live, text, kind, 0, width);
            }
            Section::Item {
                kind: item_kind,
                title,
                detail,
            } => {
                let style = item_kind.style();
                let body = section_body(live, index, *item_kind, detail);
                let marker = Line::from(vec![
                    Span::styled(marker_with(marker_open(live, body, detail), 1), style),
                    Span::styled(title.clone(), style),
                ]);
                let line = buf.len();
                wrap_marker(buf, marker, width, *item_kind);
                let path = vec![index];
                let marker_index = headers.len();
                headers.push(Header {
                    height: buf.len() - line,
                    body_lines: 0,
                    line,
                    path: path.clone(),
                });
                let body_start = buf.len();
                match body {
                    Body::Whole => headers.extend(wrap_sections_into(
                        buf,
                        detail,
                        *item_kind,
                        width,
                        1,
                        &path,
                        live.nested(),
                    )),
                    Body::Line => headers.extend(wrap_live_detail(
                        buf,
                        detail,
                        *item_kind,
                        width,
                        body_columns(width, 1),
                        &path,
                    )),
                    Body::None => {}
                }
                headers[marker_index].body_lines = buf.len() - body_start;
            }
        }
    }
    headers
}

/// The text of a section of a growing row: a thought shows the line it is
/// on, a call shows its label and the failure under it, one row each.
fn wrap_live_text_into(
    buf: &mut Buf<'_>,
    live: Live,
    text: &str,
    kind: LineKind,
    depth: usize,
    width: usize,
) {
    let columns = body_columns(width, depth);
    if live.thought {
        let line = clip_tail(live_line(text), columns);
        wrap_text_into(buf, std::iter::once(line.as_str()), kind, depth, width);
    } else {
        // The arguments of a call are one long line as often as not, and a
        // row that fills the screen hides the answer under it. A label shows
        // its front, where the action it names is.
        let lines: Vec<String> = text.lines().map(|line| clip_head(line, columns)).collect();
        wrap_text_into(buf, lines.iter().map(String::as_str), kind, depth, width);
    }
}

/// The body of a live item: one row of its text, the words it wrote last.
fn wrap_live_detail(
    buf: &mut Buf<'_>,
    detail: &Collapsible,
    kind: LineKind,
    width: usize,
    columns: usize,
    path: &[usize],
) -> Vec<Header> {
    match detail.single_text() {
        Some(text) => {
            let line = clip_tail(live_line(text), columns);
            wrap_text_into(buf, std::iter::once(line.as_str()), kind, 1, width);
            Vec::new()
        }
        None => wrap_sections_into(buf, detail, kind, width, 1, path, Live::default()),
    }
}

/// The line a stream is on: the last one it wrote.
fn live_line(text: &str) -> &str {
    text.lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default()
}

/// The tail of `text` that fits in `columns`, with an ellipsis where text was
/// cut: a stream shows its newest words.
fn clip_tail(text: &str, columns: usize) -> String {
    if columns == 0 || text.is_empty() {
        return text.to_string();
    }
    let budget = columns - 1;
    let mut width = 0;
    let mut tail = None;
    for (idx, ch) in text.char_indices().rev() {
        let char_width = ch.width().unwrap_or(0);
        if width + char_width > budget {
            break;
        }
        width += char_width;
        tail = Some(idx);
    }
    match tail {
        None => ELLIPSIS.to_string(),
        Some(0) => text.to_string(),
        Some(start) => format!("{ELLIPSIS}{}", &text[start..]),
    }
}

/// The head of `text` that fits in `columns`, with an ellipsis where text was
/// cut: a label shows the action it names, which sits at its front.
fn clip_head(text: &str, columns: usize) -> String {
    if columns == 0 || text.is_empty() {
        return text.to_string();
    }
    let budget = columns - 1;
    let mut width = 0;
    let mut end = 0;
    for (idx, ch) in text.char_indices() {
        let char_width = ch.width().unwrap_or(0);
        if width + char_width > budget {
            break;
        }
        width += char_width;
        end = idx + ch.len_utf8();
    }
    if end == text.len() {
        return text.to_string();
    }
    format!("{}{ELLIPSIS}", &text[..end])
}

/// Columns a body part may use. A zero width keeps a whole line on one row,
/// the way `wrap_line_into` does.
fn body_columns(width: usize, depth: usize) -> usize {
    if width == 0 {
        return 0;
    }
    width.saturating_sub(body_prefix(depth).width()).max(1)
}

fn wrap_text_into<'a>(
    buf: &mut Buf<'_>,
    parts: impl Iterator<Item = &'a str>,
    kind: LineKind,
    depth: usize,
    width: usize,
) {
    let prefix = body_prefix(depth);
    let style = kind.style();
    for part in parts {
        if kind == LineKind::Diff {
            wrap_diff_line(buf, &prefix, part, width, usize::MAX);
            continue;
        }
        let line = Line::from(vec![
            Span::styled(prefix.clone(), style),
            Span::styled(part.to_string(), style),
        ]);
        wrap_line_into(buf, &line, width, kind);
    }
}

/// Keep the sign and landed line number on the first row. Continuations
/// align with the source text and keep the original addition/removal style.
fn wrap_diff_line(buf: &mut Buf<'_>, prefix: &str, part: &str, width: usize, end: usize) -> bool {
    let style = LineKind::Diff.style();
    let highlight = diff_line_style(part, style, LineKind::Diff);
    let columns = if width == 0 {
        usize::MAX
    } else {
        width.saturating_sub(prefix.width()).max(1)
    };
    if part.len() <= columns.saturating_mul(4) && part.width() <= columns {
        buf.push_visual(Line::from(vec![
            Span::styled(prefix.to_owned(), style),
            Span::styled(part.to_owned(), highlight),
        ]));
        return false;
    }
    let mut rest = part;
    let mut gutter = prefix.to_owned();
    let mut room = columns;
    loop {
        let (chunk, next) = split_prefix(rest, room);
        buf.push_visual(Line::from(vec![
            Span::styled(gutter.clone(), style),
            Span::styled(chunk.to_owned(), highlight),
        ]));
        if next.is_empty() {
            return false;
        }
        if buf.len() >= end {
            return true;
        }
        if rest.len() == part.len()
            && let Some(code) = part.strip_prefix("+ ").or_else(|| part.strip_prefix("- "))
        {
            let digits = code.bytes().take_while(u8::is_ascii_digit).count();
            let indent = if digits > 0 && code.as_bytes().get(digits) == Some(&b':') {
                digits + 3
            } else {
                2
            };
            if columns >= indent + 2 {
                gutter.push_str(&" ".repeat(indent));
                room -= indent;
            }
        }
        rest = next;
    }
}

/// Bound previews by screen rows, including wrapped source lines.
fn wrap_preview(buf: &mut Buf<'_>, detail: &Collapsible, depth: usize, width: usize) {
    const PREVIEW_ROWS: usize = 8;
    let text = detail
        .single_text()
        .or_else(|| match detail.sections().last()? {
            Section::Item { detail, .. } => detail.single_text(),
            _ => None,
        });
    let Some(text) = text else { return };
    let end = buf.len() + PREVIEW_ROWS;
    let prefix = body_prefix(depth);
    for line in text.lines() {
        if buf.len() == end || wrap_diff_line(buf, &prefix, line, width, end) {
            let hint = clip_head("… more · double-click title", body_columns(width, depth));
            buf.push_visual(Line::styled(format!("{prefix}{hint}"), theme::dim()));
            break;
        }
    }
}

fn wrap_sections_into(
    buf: &mut Buf<'_>,
    collapsible: &Collapsible,
    kind: LineKind,
    width: usize,
    depth: usize,
    path: &[usize],
    live: Live,
) -> Vec<Header> {
    let mut headers = Vec::new();
    for (idx, section) in collapsible
        .sections()
        .iter()
        .enumerate()
        .skip(live.first_section)
    {
        let mut path = path.to_vec();
        path.push(idx);
        match section {
            Section::Text(text) => {
                if live.growing && depth == 0 {
                    wrap_live_text_into(buf, live, text, kind, depth, width);
                } else {
                    wrap_text_into(buf, text.lines(), kind, depth, width);
                }
            }
            Section::Item {
                kind: item_kind,
                title,
                detail,
            } => {
                let style = item_kind.style();
                let body = section_body(live, idx, *item_kind, detail);
                let marker = Line::from(vec![
                    Span::styled(
                        marker_with(marker_open(live, body, detail), depth + 1),
                        style,
                    ),
                    Span::styled(title.clone(), style),
                ]);
                let line = buf.len();
                wrap_marker(buf, marker, width, *item_kind);
                let marker_index = headers.len();
                headers.push(Header {
                    height: buf.len() - line,
                    body_lines: 0,
                    line,
                    path: path.clone(),
                });
                let body_start = buf.len();
                match body {
                    Body::Whole => headers.extend(wrap_sections_into(
                        buf,
                        detail,
                        *item_kind,
                        width,
                        depth + 1,
                        &path,
                        live.nested(),
                    )),
                    Body::Line => headers.extend(wrap_live_detail(
                        buf,
                        detail,
                        *item_kind,
                        width,
                        body_columns(width, depth + 1),
                        &path,
                    )),
                    Body::None if detail.preview => wrap_preview(buf, detail, depth + 1, width),
                    Body::None => {}
                }
                headers[marker_index].body_lines = buf.len() - body_start;
            }
        }
    }
    headers
}

pub(super) fn format_lines(kind: LineKind, text: &str) -> Vec<Line<'static>> {
    let first_prefix = line_prefix(kind);
    let rest_prefix = continuation_prefix(kind, &first_prefix);
    let style = kind.style();
    let output = match kind {
        LineKind::ShellResult(_) => Some(shell::output_lines(text)),
        _ => None,
    };
    let mut lines = Vec::new();
    let mut prev_blank = false;
    for (index, part) in text.lines().enumerate() {
        let blank = part.trim().is_empty();
        if blank && (prev_blank || lines.is_empty()) {
            continue;
        }
        prev_blank = blank;
        let head = if lines.is_empty() {
            &first_prefix
        } else {
            &rest_prefix
        };
        let line_style = diff_line_style(part, style, kind);
        let body_spans = if let Some(parsed) = &output {
            parsed.get(index).cloned().unwrap_or_default()
        } else {
            let body = if blank {
                String::new()
            } else {
                part.to_string()
            };
            match kind {
                LineKind::Diff
                | LineKind::Shell
                | LineKind::Separator
                | LineKind::Error
                | LineKind::Approval => {
                    vec![Span::styled(body, line_style)]
                }
                LineKind::Failed => failure_spans(&body),
                _ => vec![Span::raw(body)],
            }
        };
        let mut spans = vec![Span::styled(head.clone(), line_style)];
        spans.extend(body_spans);
        lines.push(Line::from(spans));
    }
    if lines.is_empty() {
        lines.push(Line::from(vec![
            Span::styled(first_prefix, style),
            Span::raw(String::new()),
        ]));
    }
    lines
}

/// A line's leading gutter span plus everything after it; `None` for a line
/// without one, which passes through untouched.
fn gutter_and_body(line: &Line<'static>) -> Option<(String, Style, Vec<Span<'static>>)> {
    let [head, rest @ ..] = line.spans.as_slice() else {
        return None;
    };
    Some((head.content.as_ref().to_string(), head.style, rest.to_vec()))
}

/// A failure line leads with what went wrong; the timing detail trails in the
/// muted colour, so the failure carries the line.
fn failure_spans(text: &str) -> Vec<Span<'static>> {
    let Some((label, detail)) = text.split_once(' ') else {
        return vec![Span::styled(text.to_string(), theme::fail_bold())];
    };
    vec![
        Span::styled(label.to_string(), theme::fail_bold()),
        Span::styled(format!(" {detail}"), theme::dim()),
    ]
}

/// Most headers fit on one row. Transfer their spans directly instead of
/// allocating a second gutter and copying the title during line breaking.
fn wrap_marker(buf: &mut Buf<'_>, marker: Line<'static>, width: usize, kind: LineKind) {
    if width == 0 || line_display_width(&marker) <= width {
        buf.push_visual(marker);
    } else {
        wrap_line_into(buf, &marker, width, kind);
    }
}

fn wrap_line_into(buf: &mut Buf<'_>, line: &Line<'static>, width: usize, kind: LineKind) {
    if width == 0 {
        buf.push_visual(line.clone());
        return;
    }
    let Some((prefix, style, body)) = gutter_and_body(line) else {
        buf.push_visual(line.clone());
        return;
    };
    let body_width = width.saturating_sub(prefix.width()).max(1);
    if body.iter().all(|span| span.content.is_empty()) {
        buf.push_visual(Line::from(vec![
            Span::styled(prefix, style),
            body_span(String::new(), None),
        ]));
        return;
    }
    let continuation = continuation_prefix(kind, &prefix);
    let mut spans = vec![Span::styled(prefix.clone(), style)];
    let mut used = 0usize;
    let mut holds_text = false;
    for span in body {
        let mut rest = span.content.as_ref();
        while !rest.is_empty() {
            let (chunk, next) = split_at_width(rest, body_width - used);
            spans.push(body_span(chunk.to_string(), Some(span.style)));
            used += chunk.width();
            holds_text = true;
            rest = next;
            if used >= body_width {
                buf.push_visual(Line::from(std::mem::replace(
                    &mut spans,
                    vec![Span::styled(continuation.clone(), style)],
                )));
                used = 0;
                holds_text = false;
            }
        }
    }
    if holds_text {
        buf.push_visual(Line::from(spans));
    }
}

struct Glyph {
    ch: char,
    style: Style,
    /// Columns in the copy map. Matches the markdown run, which is the cell
    /// the buffer (and a mouse click) uses.
    width: usize,
    /// Columns the terminal advances. Ambiguous glyphs such as `•` and `│`
    /// are one cell here and two on a CJK terminal.
    terminal: usize,
}

pub(super) fn wrap_markdown_into(buf: &mut Buf<'_>, md_lines: &[MdLine], width: usize) {
    let first = line_prefix(LineKind::Text);
    let rest = continuation_prefix(LineKind::Text, &first);
    let style = LineKind::Text.style();
    for (i, md) in md_lines.iter().enumerate() {
        let gutter = if i == 0 {
            first.as_str()
        } else {
            rest.as_str()
        };
        wrap_md_line(buf, gutter, style, md, width);
    }
}

fn wrap_md_line(buf: &mut Buf<'_>, gutter: &str, gutter_style: Style, md: &MdLine, width: usize) {
    let gutter_w = gutter.width();
    let body_cols = glyphs_of(&md.spans)
        .iter()
        .map(|glyph| glyph.width)
        .sum::<usize>();
    let avail = markdown_body_budget(width, gutter_w, body_cols);
    if let Some(lines) = layout_table(md, avail) {
        let continuation = " ".repeat(gutter_w);
        for (i, line) in lines.iter().enumerate() {
            let row_gutter = if i == 0 {
                gutter
            } else {
                continuation.as_str()
            };
            wrap_md_plain(buf, row_gutter, gutter_style, line, width, i == 0);
        }
        return;
    }
    wrap_md_plain(buf, gutter, gutter_style, md, width, true);
}

fn wrap_md_plain(
    buf: &mut Buf<'_>,
    gutter: &str,
    gutter_style: Style,
    md: &MdLine,
    width: usize,
    hard_break: bool,
) {
    let gutter_w = gutter.width();
    let glyphs = glyphs_of(&md.spans);
    let body_cols = glyphs.iter().map(|glyph| glyph.width).sum::<usize>();
    let avail = markdown_body_budget(width, gutter_w, body_cols);
    let hang = md.hang.min(avail.saturating_sub(1));
    let continuation = " ".repeat(gutter_w);
    if body_cols == 0 {
        buf.push_md(
            Line::from(vec![
                Span::styled(gutter.to_string(), gutter_style),
                Span::raw(""),
            ]),
            md,
            gutter_w,
            0,
            0,
            hard_break,
        );
        return;
    }
    let mut from = 0;
    let mut first = true;
    while from < body_cols {
        let room = if first { avail } else { avail - hang }.max(1);
        let to = take_cols(&glyphs, from, room);
        if to <= from {
            break;
        }
        let origin = if first { gutter_w } else { gutter_w + hang };
        let mut spans = vec![Span::styled(
            if first {
                gutter.to_string()
            } else {
                continuation.clone()
            },
            gutter_style,
        )];
        if !first && hang > 0 {
            spans.push(Span::raw(" ".repeat(hang)));
        }
        spans.extend(spans_between(&glyphs, from, to));
        buf.push_md(Line::from(spans), md, origin, from, to, first && hard_break);
        from = to;
        first = false;
    }
}

/// Terminal columns a markdown body may use.
///
/// The last screen column stays empty. A glyph there arms pending wrap, so
/// the cursor drops a row before the next move. While a reply streams, that
/// gap opens under the text and the caret jumps into it.
fn markdown_body_budget(width: usize, gutter_w: usize, unwrapped: usize) -> usize {
    if width == 0 {
        return unwrapped.max(1);
    }
    let limit = width.saturating_sub(1);
    limit.saturating_sub(gutter_w).max(1)
}

fn column_width(ch: char) -> usize {
    ch.width().unwrap_or(0)
}

fn terminal_width(ch: char) -> usize {
    ch.width_cjk().unwrap_or(0).max(column_width(ch))
}

fn glyphs_of(spans: &[Span<'static>]) -> Vec<Glyph> {
    spans
        .iter()
        .flat_map(|span| {
            span.content.chars().map(|ch| Glyph {
                ch,
                style: span.style,
                width: column_width(ch),
                terminal: terminal_width(ch),
            })
        })
        .collect()
}

fn take_cols(glyphs: &[Glyph], from_col: usize, room: usize) -> usize {
    let mut col = 0;
    let mut end = from_col;
    let mut taken = 0;
    for glyph in glyphs {
        let next = col + glyph.width;
        if glyph.width > 0 && next <= from_col {
            col = next;
            continue;
        }
        if glyph.width == 0 {
            continue;
        }
        if taken > 0 && taken + glyph.terminal > room {
            break;
        }
        taken += glyph.terminal;
        end = next;
        col = next;
        if taken >= room {
            break;
        }
    }
    end
}

fn spans_between(glyphs: &[Glyph], from: usize, to: usize) -> Vec<Span<'static>> {
    let mut col = 0;
    let mut spans = Vec::new();
    let mut text = String::new();
    let mut style = Style::default();
    let mut open = false;
    let flush = |spans: &mut Vec<Span<'static>>, text: &mut String, style: Style| {
        if text.is_empty() {
            return;
        }
        let taken = std::mem::take(text);
        spans.push(if style == Style::default() {
            Span::raw(taken)
        } else {
            Span::styled(taken, style)
        });
    };
    for glyph in glyphs {
        let next = col + glyph.width;
        // An invisible glyph rides along with its neighbours: the segment that
        // covers its position takes it, and one exactly at a break stays with
        // the visible glyph before it. Only position zero has no earlier
        // segment to do the taking.
        let inside = if glyph.width == 0 {
            col <= to && (from == 0 || col > from)
        } else {
            col < to && next > from
        };
        if inside {
            if open && style != glyph.style {
                flush(&mut spans, &mut text, style);
            }
            text.push(glyph.ch);
            style = glyph.style;
            open = true;
        }
        if glyph.width > 0 {
            col = next;
        }
    }
    flush(&mut spans, &mut text, style);
    spans
}

fn line_prefix(kind: LineKind) -> String {
    let indent = match kind {
        LineKind::User => "",
        _ => MESSAGE_INDENT,
    };
    format!("{indent}{}", kind.gutter())
}

fn continuation_prefix(kind: LineKind, first_prefix: &str) -> String {
    if kind.gutter_once() {
        " ".repeat(first_prefix.width())
    } else {
        first_prefix.to_string()
    }
}

/// A diff line wears its sign first: `+` for an added line, `-` for a removed
/// one. A line that starts with neither is plain text.
fn diff_line_style(part: &str, fallback: Style, kind: LineKind) -> Style {
    if kind != LineKind::Diff {
        return fallback;
    }
    match part.chars().next() {
        Some('+') => theme::diff_added(),
        Some('-') => theme::diff_removed(),
        _ => fallback,
    }
}

fn body_span(text: String, style: Option<Style>) -> Span<'static> {
    match style {
        Some(style) => Span::styled(text, style),
        None => Span::raw(text),
    }
}

pub(crate) fn split_at_width(s: &str, max_width: usize) -> (&str, &str) {
    if max_width == 0 {
        return ("", s);
    }
    if s.width() <= max_width {
        return (s, "");
    }
    split_prefix(s, max_width)
}

/// Consume one row without scanning the rest of a long line.
fn split_prefix(s: &str, max_width: usize) -> (&str, &str) {
    let mut width = 0;
    for (i, ch) in s.char_indices() {
        let cw = ch.width().unwrap_or(0);
        if width + cw > max_width {
            if i == 0 {
                let next = ch.len_utf8();
                return (&s[..next], &s[next..]);
            }
            return (&s[..i], &s[i..]);
        }
        width += cw;
    }
    (s, "")
}

pub(super) fn line_display_width(line: &Line<'_>) -> usize {
    line.spans.iter().map(|s| s.content.width()).sum()
}

pub(super) fn line_terminal_width(line: &Line<'_>) -> usize {
    line.spans
        .iter()
        .flat_map(|span| span.content.chars())
        .map(terminal_width)
        .sum()
}

/// Whether `caret` can sit on `line` and still leave the last column empty.
pub(super) fn fits_stream_caret(line: &Line<'_>, width: usize, caret: &str) -> bool {
    width > 0 && line_terminal_width(line) + caret.width_cjk() < width
}

pub(super) fn line_has_glyph(line: &Line<'_>) -> bool {
    line.spans
        .iter()
        .any(|span| span.content.chars().any(|ch| !ch.is_whitespace()))
}

/// The row under a stream line that already ends at the wrap width. The caret
/// is the first glyph; a blank row is not inserted above it.
pub(super) fn stream_caret_line(caret: &str) -> Line<'static> {
    let gutter = continuation_prefix(LineKind::Text, &line_prefix(LineKind::Text));
    Line::from(vec![
        Span::styled(gutter, LineKind::Text.style()),
        Span::styled(caret.to_string(), theme::assistant()),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTHS: [usize; 4] = [1, 7, 20, 80];
    const BODIES: [&str; 7] = [
        "",
        "short",
        "one\ntwo\nthree",
        "a\n\nb\n\n\nc\n\n\n\nd\ne\nf\ng\nh\ni\nj",
        "你好世界你好世界你好世界你好世界你好世界你好世界你好世界",
        "mixed 你好 line that wraps several times over a narrow column width",
        "first\nsome long line that wraps many many times over a narrow column\nlast",
    ];

    fn render_live(sections: Vec<Section>, width: usize, streaming: Option<usize>) -> Vec<String> {
        render_call_or_thought(sections, width, streaming, true)
    }

    fn render_call(sections: Vec<Section>, width: usize) -> Vec<String> {
        render_call_or_thought(sections, width, None, false)
    }

    fn render_call_or_thought(
        sections: Vec<Section>,
        width: usize,
        streaming: Option<usize>,
        thought: bool,
    ) -> Vec<String> {
        let mut lines = Vec::new();
        let mut copies = Vec::new();
        let mut buf = Buf {
            lines: &mut lines,
            copies: &mut copies,
        };
        let collapsible = Collapsible::from_sections(sections);
        let live = Live {
            first_section: 0,
            newest_only: false,
            growing: true,
            streaming,
            thought,
        };
        wrap_live_body(&mut buf, &collapsible, LineKind::Thinking, width, live);
        lines.iter().map(ToString::to_string).collect()
    }

    fn render_growing(
        sections: Vec<Section>,
        width: usize,
        streaming: Option<usize>,
    ) -> Vec<String> {
        let mut lines = Vec::new();
        let mut copies = Vec::new();
        let mut buf = Buf {
            lines: &mut lines,
            copies: &mut copies,
        };
        let collapsible = Collapsible::from_sections(sections);
        let live = Live {
            first_section: 0,
            newest_only: false,
            growing: true,
            streaming,
            thought: true,
        };
        wrap_sections_into(
            &mut buf,
            &collapsible,
            LineKind::Thinking,
            width,
            0,
            &[],
            live,
        );
        lines.iter().map(ToString::to_string).collect()
    }

    fn thought(title: &str, text: &str) -> Section {
        Section::Item {
            kind: LineKind::Thinking,
            title: title.to_string(),
            detail: Collapsible::new(text),
        }
    }

    fn wrapped_markdown(text: &str, width: usize) -> Vec<String> {
        let mut lines = Vec::new();
        let mut copies = Vec::new();
        let mut buf = Buf {
            lines: &mut lines,
            copies: &mut copies,
        };
        wrap_markdown_into(&mut buf, &render_markdown(text), width);
        lines.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn invisible_glyphs_ride_through_a_wrap() {
        const ACUTE: &str = "0123456789e\u{301}xy";
        const FAMILY: &str = "👨‍👩‍👧‍👦 family";
        const CLUSTER: &str = "👨‍👩‍👧‍👦";
        const ZWJ: char = '\u{200d}';
        // Width 15 breaks between `e` and its combining acute; the acute must
        // stay with its base instead of vanishing.
        let shown = wrapped_markdown(ACUTE, 15);
        assert_eq!(shown.len(), 2, "{shown:?}");
        assert!(shown[0].ends_with("e\u{301}"), "{shown:?}");
        assert_eq!(shown[1].trim_start(), "xy", "{shown:?}");
        let shown = wrapped_markdown("\u{301}abc", 20);
        assert!(shown[0].ends_with("\u{301}abc"), "{shown:?}");
        // Width 8 splits the family emoji across rows: a joiner lands on each
        // side of the break, and the rows still reassemble into the cluster.
        let shown = wrapped_markdown(FAMILY, 8);
        assert!(shown.len() > 1, "{shown:?}");
        assert!(
            shown[0].contains(ZWJ) && shown[1].contains(ZWJ),
            "{shown:?}"
        );
        let trimmed: String = shown.iter().map(|row| row.trim_start()).collect();
        assert!(trimmed.contains(CLUSTER), "{trimmed:?}");
    }

    #[test]
    fn a_live_body_is_one_row() {
        for body in BODIES {
            for width in WIDTHS {
                let rows = render_live(vec![Section::Text(body.to_string())], width, Some(0));
                assert_eq!(rows.len(), 1, "body {body:?} at width {width}: {rows:?}");
            }
        }
    }

    #[test]
    fn a_live_body_shows_the_line_it_is_on() {
        let rows = render_live(
            vec![Section::Text("first\nsecond\nthird".to_string())],
            40,
            Some(0),
        );
        assert!(rows[0].contains("third"), "{rows:?}");
        assert!(!rows[0].contains("first"), "{rows:?}");
    }

    #[test]
    fn a_live_body_clips_a_long_line() {
        let rows = render_live(vec![Section::Text("z".repeat(40))], 20, Some(0));
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!(rows[0].contains(ELLIPSIS), "{rows:?}");
    }

    #[test]
    fn a_live_call_shows_its_label_and_the_failure_under_it() {
        let rows = render_call(vec![Section::Text("Ran ls\nno such file".to_string())], 40);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(rows[0].contains("Ran ls"), "{rows:?}");
        assert!(rows[1].contains("no such file"), "{rows:?}");
    }

    #[test]
    fn a_call_whose_label_does_not_fit_stays_one_row() {
        let rows = render_call(vec![Section::Text(format!("Ran {}", "x".repeat(200)))], 40);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!(rows[0].contains("Ran xxx"), "{rows:?}");
        assert!(rows[0].contains(ELLIPSIS), "{rows:?}");
    }

    #[test]
    fn a_call_whose_label_does_not_fit_still_shows_its_failure() {
        let rows = render_call(
            vec![Section::Text(format!(
                "Ran {}\nno such file",
                "x".repeat(200)
            ))],
            40,
        );
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(rows[0].contains(ELLIPSIS), "{rows:?}");
        assert!(rows[1].contains("no such file"), "{rows:?}");
    }

    #[test]
    fn a_live_body_keeps_a_diff_whole() {
        let rows = render_live(
            vec![Section::Item {
                kind: LineKind::Diff,
                title: "Edited src/main.rs".to_string(),
                detail: Collapsible::new("- old\n+ new"),
            }],
            40,
            None,
        );
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert!(rows[0].contains("Edited src/main.rs"), "{rows:?}");
        assert!(rows[2].contains("+ new"), "{rows:?}");
    }

    #[test]
    fn a_live_body_folds_a_diff_until_it_is_opened() {
        let rows = render_live(
            vec![Section::Item {
                kind: LineKind::Diff,
                title: "Edited src/main.rs".to_string(),
                detail: Collapsible::collapsed("- old\n+ new"),
            }],
            40,
            None,
        );
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!(rows[0].contains("Edited src/main.rs"), "{rows:?}");
    }

    #[test]
    fn a_live_body_shows_only_its_newest_item() {
        let rows = render_live(
            vec![
                thought("older title", "older"),
                thought("newer title", "newer line"),
            ],
            40,
            Some(1),
        );
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(rows[0].contains("newer title"), "{rows:?}");
        assert!(rows[1].contains("newer line"), "{rows:?}");
        assert!(!rows.iter().any(|row| row.contains("older")), "{rows:?}");
    }

    #[test]
    fn a_growing_thought_is_never_shown_whole() {
        let rows = render_live(
            vec![thought("writing", "first\nsecond\nthird")],
            40,
            Some(0),
        );
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(rows[1].contains("third"), "{rows:?}");
        assert!(
            !rows.iter().any(|row| row.contains("first")),
            "a thought is never released in full: {rows:?}"
        );
    }

    #[test]
    fn an_opened_thought_is_never_shown_whole() {
        let mut detail = Collapsible::new("first\nsecond\nthird");
        detail.toggle_pinned();
        let rows = render_live(
            vec![Section::Item {
                kind: LineKind::Thinking,
                title: "writing".to_string(),
                detail,
            }],
            40,
            Some(0),
        );
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(rows[1].contains("third"), "{rows:?}");
        assert!(
            !rows.iter().any(|row| row.contains("first")),
            "an opened thought is still one row: {rows:?}"
        );
    }

    #[test]
    fn a_finished_section_shows_only_its_title() {
        let rows = render_live(vec![thought("done", "the whole thought")], 40, None);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!(rows[0].contains("done"), "{rows:?}");
    }

    #[test]
    fn a_growing_body_shows_finished_sections_by_their_title() {
        let rows = render_growing(
            vec![
                thought("done", "the whole thought"),
                thought("writing", "the line it is on"),
            ],
            40,
            Some(1),
        );
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert!(rows[0].contains("done"), "{rows:?}");
        assert!(
            !rows.iter().any(|row| row.contains("the whole thought")),
            "{rows:?}"
        );
        assert!(rows[2].contains("the line it is on"), "{rows:?}");
    }
}
