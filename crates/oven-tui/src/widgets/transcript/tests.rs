use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use oven_app::{
    AgentError, AgentEvent, AppEvent, AppEventKind, COMPACTION_CANCELLED, CompactionEvent,
    LocalShell, NOTICE_MARK, ShellEvent, StepStop, StreamEvent, ToolCallId, ToolEvent, ToolResult,
    ToolView, TurnEvent, UserRequestId, present_tool,
};
use oven_llm::{ContentBlock, Message, ToolUse};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::CellDiffOption;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::core::component::{Action, KeyResult, State};
use crate::core::theme;

use super::collapsible::Section;
use super::kinds::{
    COLLAPSED_MARKER, LINE_INDENT, LINE_PREFIX_WIDTH, LineKind, MESSAGE_INDENT, Row,
};
use super::selection::{extract_line_range, highlight_line, slice_cols};

use super::widget::{LOOP_LIMIT_REACHED, MAX_STICKY_PROMPT_ROWS, STREAM_CARET, Transcript};
use super::wrap::{
    MAX_SHELL_DISPLAY_LINES, RESULT_LABEL, THINKING_LABEL, THOUGHT_LABEL, apply_shimmer,
    format_elapsed, format_lines, format_thought, line_display_width, line_terminal_width,
    tail_lines,
};

const ELAPSED_0: &str = "Worked for 0s";
const ELAPSED_0_1S: &str = "Worked for 0.1s";
const ELAPSED_0_3S: &str = "Worked for 0.3s";
const ELAPSED_0_9S: &str = "Worked for 0.9s";
const ELAPSED_1S: &str = "Worked for 1s";
const ELAPSED_1_2S: &str = "Worked for 1.2s";
const ELAPSED_1_5S: &str = "Worked for 1.5s";
const ELAPSED_1M: &str = "Worked for 1m 0s";
const ELAPSED_1M_1S: &str = "Worked for 1m 1s";
const FAILED_1_5S: &str = "Failed after 1.5s";
const CANCELLED_1_5S: &str = "Cancelled after 1.5s";
const THOUGHT_0: &str = "Thought for 0s";
const THOUGHT_1_5S: &str = "Thought for 1.5s";
const THOUGHT_1M_1S: &str = "Thought for 1m 1s";
const TODO_SUMMARY: &str = "todo_write · 1 todos (0 in_progress, 0 completed)";
const BURST_SUMMARY: &str = "Ran 1 command";
const NOTICE: &str = "explore#1: done · 3 steps, 6 tool calls · 1040 tokens · 32.4s";
/// Column where a row's body starts: the message indent, then the gutter.
const BODY_COL: usize = MESSAGE_INDENT.len() + LINE_PREFIX_WIDTH;

fn wide(t: &mut Transcript) {
    t.area.width = 80;
    t.rewrap_all();
}

fn fill(t: &mut Transcript, n: usize) {
    for i in 0..n {
        t.push_row(LineKind::Text, &format!("line {i}"));
    }
}

fn row_texts(t: &Transcript) -> Vec<&str> {
    t.rows.iter().map(|r| r.text.as_str()).collect()
}

/// The view an approval carries: the call named before it runs.
fn request_view(summary: &str) -> ToolView {
    ToolView {
        summary: summary.to_string(),
        collapse: true,
        detail: None,
    }
}

/// The rows a transcript paints, top to bottom.
fn drawn_rows(t: &mut Transcript, width: u16, height: u16) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
        .collect()
}

#[test]
fn thinking_header_has_no_gutter() {
    let mut t = Transcript::new();
    t.on_event(&thinking("secret chain"));
    t.on_event(&text_delta("answer"));
    wide(&mut t);
    let header = line_text(&t.wrapped()[0]);
    let marker = format!("{MESSAGE_INDENT}{COLLAPSED_MARKER}");
    assert!(header.starts_with(&marker), "{header:?}");
}

#[test]
fn tool_shimmer_waves_its_body_and_keeps_the_summary() {
    let line = format_lines(LineKind::Tool, "Ran ls -la").pop().unwrap();
    let a = apply_shimmer(&line, 0.0);
    let b = apply_shimmer(&line, 0.5);
    let body: String = a.spans.iter().skip(1).map(|s| s.content.as_ref()).collect();
    assert_eq!(body, "Ran ls -la");
    assert_eq!(a.spans.len(), 1 + "Ran ls -la".chars().count());
    assert_ne!(a.spans[1].style.fg, b.spans[1].style.fg);
}

#[test]
fn all_gutters_are_two_wide() {
    let kinds = [
        LineKind::User,
        LineKind::Shell,
        LineKind::Thinking,
        LineKind::Activity,
        LineKind::Text,
        LineKind::Tool,
        LineKind::Diff,
        LineKind::ToolResult(true),
        LineKind::ToolResult(false),
        LineKind::ShellResult(true),
        LineKind::ShellResult(false),
        LineKind::Error,
        LineKind::Failed,
        LineKind::System,
        LineKind::Separator,
    ];
    for kind in kinds {
        assert_eq!(kind.gutter().width(), LINE_PREFIX_WIDTH);
        for ch in kind.gutter().chars() {
            assert_eq!(ch.width().unwrap_or(0), 1, "{ch:?} must be single-width");
        }
    }
}

#[test]
fn assistant_gutter_is_bullet() {
    let lines = format_lines(LineKind::Text, "hi");
    assert_eq!(lines[0].spans[0].content.as_ref(), " ∙ ");
}

#[test]
fn assistant_gutter_is_drawn_once() {
    let lines = format_lines(LineKind::Text, "first\nsecond");
    assert_eq!(lines[0].spans[0].content.as_ref(), " ∙ ");
    assert_eq!(lines[1].spans[0].content.as_ref(), "   ");
    assert_eq!(
        lines[0].spans[0].content.width(),
        lines[1].spans[0].content.width()
    );
}

#[test]
fn wrapped_assistant_gutter_is_drawn_once() {
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, "abcdefgh");
    ready(&mut t, Rect::new(0, 0, 7, 5));
    let rows: Vec<String> = t.wrapped().iter().map(line_text).collect();
    assert_eq!(rows, vec![" ∙ abc", "   def", "   gh"]);
}

#[test]
fn wrapped_streamed_assistant_gutter_is_drawn_once() {
    const WIDTH: u16 = 7;
    let mut t = Transcript::new();
    t.push_stream(LineKind::Text, "abcdefgh");
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, 4)).unwrap();
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();
    let buf = terminal.backend().buffer();
    let row = |y: u16| (0..WIDTH).map(|x| buf[(x, y)].symbol()).collect::<String>();
    assert!(row(0).starts_with(" ∙ abc"), "{:?}", row(0));
    assert!(row(1).starts_with("   def"), "{:?}", row(1));
    assert!(row(2).starts_with("   gh"), "{:?}", row(2));
}

#[test]
fn wrapped_shell_command_aligns_under_its_marker() {
    let mut t = Transcript::new();
    t.push_row(LineKind::Shell, "abcdefgh");
    ready(&mut t, Rect::new(0, 0, 10, 5));
    let rows: Vec<String> = t.wrapped().iter().map(line_text).collect();
    assert_eq!(
        rows,
        vec!["╭────────╮", "│ $ abcd │", "│   efgh │", "╰────────╯"]
    );
}

#[test]
fn non_prompt_rows_share_one_message_indent() {
    let mut t = Transcript::new();
    for (kind, text) in [
        (LineKind::Text, "assistant text that is long enough to wrap"),
        (LineKind::System, "system note"),
        (LineKind::Error, "failure note"),
        (LineKind::Tool, "tool summary"),
        (LineKind::ToolResult(false), "tool output"),
    ] {
        t.push_row(kind, text);
    }
    for row in &mut t.rows {
        if let Some(collapsible) = row.collapsible.as_mut() {
            collapsible.toggle();
        }
    }
    ready(&mut t, Rect::new(0, 0, 20, 40));
    let indent = MESSAGE_INDENT.width() + LINE_PREFIX_WIDTH;
    for line in &t.wrapped() {
        let text = line_text(line);
        if text.trim().is_empty() {
            continue;
        }
        let prefix = line.spans.first().map_or("", |s| s.content.as_ref());
        assert_eq!(
            prefix.width(),
            indent,
            "{:?} must indent every non-prompt row by {indent}",
            text
        );
    }
}

#[test]
fn shell_command_gutter_is_dollar() {
    let lines = format_lines(LineKind::Shell, "ls");
    assert_eq!(lines[0].spans[0].content.as_ref(), " $ ");
    assert_eq!(lines[0].spans[0].style.fg, theme::shell().fg);
    assert_eq!(lines[0].spans[1].content.as_ref(), "ls");
    assert_eq!(lines[0].spans[1].style.fg, theme::shell().fg);
}

#[test]
fn regular_text_keeps_default_body_style() {
    let lines = format_lines(LineKind::Text, "hello");
    assert_eq!(lines[0].spans[1].style, ratatui::style::Style::default());
}

#[test]
fn diff_lines_have_add_remove_backgrounds() {
    let lines = format_lines(LineKind::Diff, "Edited file.txt\n- old\n+ new");
    assert_eq!(lines[1].spans[1].style.bg, Some(Color::LightRed));
    assert_eq!(lines[2].spans[1].style.bg, Some(Color::LightGreen));
}

#[test]
fn tool_result_gutters() {
    let ok = format_lines(LineKind::ToolResult(true), "out");
    assert_eq!(ok[0].spans[0].content.as_ref(), "   ");
    let fail = format_lines(LineKind::ToolResult(false), "boom");
    assert_eq!(fail[0].spans[0].content.as_ref(), "   ");
}

#[test]
fn streaming_does_not_yank_scrolled_view() {
    let mut t = Transcript::new();
    wide(&mut t);
    t.area.height = 3;
    fill(&mut t, 10);
    t.scroll_up(2);
    let anchored = t.top;
    assert!(anchored.is_some());
    t.push_stream(LineKind::Text, "more");
    assert_eq!(t.top, anchored, "reading position must not move");
}

#[test]
fn streaming_follows_when_pinned() {
    let mut t = Transcript::new();
    wide(&mut t);
    t.area.height = 3;
    fill(&mut t, 10);
    assert!(t.top.is_none());
    t.push_stream(LineKind::Text, "more");
    assert!(t.top.is_none());
    t.rewrap_stream();
    assert_eq!(
        t.current_top(),
        t.total_lines().saturating_sub(t.area.height as usize)
    );
}

#[test]
fn scroll_down_returns_to_bottom() {
    let mut t = Transcript::new();
    wide(&mut t);
    t.area.height = 3;
    fill(&mut t, 10);
    t.scroll_up(5);
    assert!(t.top.is_some());
    t.scroll_down(5);
    assert!(t.top.is_none());
}

#[test]
fn starting_a_turn_pins_to_bottom_and_appends_its_prompt() {
    let mut t = Transcript::new();
    wide(&mut t);
    t.area.height = 3;
    fill(&mut t, 10);
    t.scroll_up(5);
    assert!(t.top.is_some());
    t.start_user_turn("hello");
    assert!(t.top.is_none());
    assert_eq!(t.rows.last().map(|row| row.kind), Some(LineKind::User));
    assert_eq!(t.rows.last().map(|row| row.text.as_str()), Some("hello"));
}

#[test]
fn tool_end_updates_summary_without_result_row() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(
        1,
        "bash",
        serde_json::json!({ "command": "ls" }),
    ));
    t.on_event(&tool_end(1, false, "boom\n"));
    let row = t.rows.last().unwrap();
    assert_eq!(row.kind, LineKind::Activity);
    assert_eq!(row.text, "1 failed");
    assert_eq!(t.rows.len(), 1);
}

#[test]
fn empty_ok_tool_end_renders_nothing() {
    let mut t = Transcript::new();
    let n = t.rows.len();
    t.on_event(&tool_end(1, true, ""));
    assert_eq!(t.rows.len(), n);
}

#[test]
fn seed_unknown_tool_failure_matches_the_live_burst() {
    const REASON: &str = "unknown tool: write";
    let mut t = Transcript::new();
    t.seed(&[
        Message::assistant(vec![ContentBlock::ToolUse(ToolUse::new(
            "c1",
            "write",
            serde_json::json!({}),
        ))]),
        Message::tool_result("c1", REASON, true),
    ]);
    assert_eq!(kinds_of(&t), vec![LineKind::Activity]);
    assert_eq!(t.rows[0].text, "1 failed");
    assert_eq!(
        t.rows[0].collapsible.as_ref().expect("burst detail").body(),
        format!("write\n{REASON}")
    );
}

#[test]
fn refused_tool_lands_on_its_burst_row() {
    const REASON: &str = "unknown tool: write";
    let mut t = Transcript::new();
    t.on_event(&tool_start(1, "write", serde_json::json!({})));
    t.on_event(&tool_end(1, false, REASON));
    assert_eq!(kinds_of(&t), vec![LineKind::Activity]);
    assert_eq!(t.rows[0].text, "1 failed");
    assert_eq!(
        t.rows[0].collapsible.as_ref().expect("burst detail").body(),
        format!("write\n{REASON}")
    );
}

#[test]
fn a_failed_tool_leaves_its_name_out_of_the_activity_title() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(
        1,
        "file_edit",
        serde_json::json!({ "path": "src/main.rs" }),
    ));
    t.on_event(&tool_start(
        2,
        "edit",
        serde_json::json!({ "path": "src/main.rs" }),
    ));
    t.on_event(&tool_end(2, false, "unknown tool: edit"));

    assert_eq!(t.rows[0].text, "Edited 1 file, 1 failed");
}

#[test]
fn rejected_tool_lands_on_its_burst_row() {
    const REASON: &str = "tool execution was not performed: the user declined permission";
    let mut t = Transcript::new();
    t.on_event(&tool_start(
        1,
        "bash",
        serde_json::json!({ "command": "rm -rf /" }),
    ));
    t.on_event(&finished(
        1,
        ToolResult::Rejected {
            reason: REASON.into(),
        },
        None,
    ));
    assert_eq!(kinds_of(&t), vec![LineKind::Activity]);
    assert_eq!(t.rows[0].text, "1 failed");
    assert_eq!(
        t.rows[0].collapsible.as_ref().expect("burst detail").body(),
        format!("Ran rm -rf /\n{REASON}")
    );
}

#[test]
fn seed_renders_persisted_messages() {
    let mut t = Transcript::new();
    let messages = vec![
        Message::user_text("hello"),
        Message::assistant(vec![
            ContentBlock::Thinking {
                thinking: "hmm".into(),
            },
            ContentBlock::Text {
                text: "hi there".into(),
            },
            ContentBlock::ToolUse(ToolUse::new(
                "c1",
                "bash",
                serde_json::json!({ "command": "ls" }),
            )),
        ]),
        Message::tool_result("c1", "done", false),
        Message::user(vec![
            ContentBlock::Text {
                text: "thanks".into(),
            },
            ContentBlock::ToolResult {
                tool_use_id: "c1".into(),
                images: Vec::new(),
                content: vec![ContentBlock::text("boom")],
                is_error: true,
            },
        ]),
    ];
    t.seed(&messages);

    let kinds: Vec<LineKind> = t.rows.iter().map(|r| r.kind).collect();
    assert_eq!(
        kinds,
        vec![
            LineKind::User,
            LineKind::Activity,
            LineKind::Text,
            LineKind::Activity,
            LineKind::User,
        ]
    );
    assert_eq!(t.rows[0].text, "hello");
    assert_eq!(t.rows[1].text, THOUGHT_LABEL);
    assert_eq!(t.rows[3].text, "Ran 1 command");
}

#[test]
fn seed_empty_history_is_empty() {
    let mut t = Transcript::new();
    t.seed(&[]);
    assert!(t.rows.is_empty());
}

#[test]
fn reply_event_does_not_append_to_transcript() {
    let mut t = Transcript::new();
    t.push_prompt(LineKind::User, "/model");
    let n = t.rows.len();
    t.on_event(&AppEvent::notification("current model: gpt-4o"));
    assert_eq!(t.rows.len(), n);
}

#[test]
fn seed_mirrors_empty_tool_result_handling() {
    let mut t = Transcript::new();
    t.seed(&[Message::tool_result("c1", "", false)]);
    assert!(t.rows.is_empty(), "orphan ok result is dropped");

    let mut t = Transcript::new();
    t.seed(&[Message::tool_result("c1", "", true)]);
    assert!(t.rows.is_empty(), "orphan error result is dropped");
}

fn agent(event: AgentEvent) -> AppEvent {
    crate::core::component::app_event(event)
}

fn tool_start(call_id: u64, name: &str, input: serde_json::Value) -> AppEvent {
    agent(AgentEvent::Tool(ToolEvent::Started {
        call_id: ToolCallId(call_id),
        name: name.into(),
        view: present_tool(name, &input),
    }))
}

fn tool_end(call_id: u64, ok: bool, output: &str) -> AppEvent {
    finished(
        call_id,
        if ok {
            ToolResult::Success {
                output: output.into(),
            }
        } else {
            ToolResult::Failed {
                error: output.into(),
                output: Some(output.into()),
            }
        },
        None,
    )
}

fn finished(call_id: u64, result: ToolResult, detail: Option<&str>) -> AppEvent {
    agent(AgentEvent::Tool(ToolEvent::Finished {
        call_id: ToolCallId(call_id),
        name: "file_read".into(),
        result,
        detail: detail.map(str::to_string),
        duration_ms: 1,
    }))
}

fn text_delta(text: &str) -> AppEvent {
    agent(AgentEvent::Stream(StreamEvent::TextDelta {
        text: text.into(),
    }))
}

fn thinking(text: &str) -> AppEvent {
    agent(AgentEvent::Stream(StreamEvent::ThinkingDelta {
        text: text.into(),
    }))
}

fn thinking_done(duration_ms: u64) -> AppEvent {
    agent(AgentEvent::Stream(StreamEvent::ThinkingDone {
        duration_ms,
    }))
}

fn stream_thinking(t: &mut Transcript, lines: usize) {
    for i in 1..=lines {
        let delta = format!("t{i:02}\n");
        t.on_event(&thinking(&delta));
    }
}

fn started() -> AppEvent {
    agent(AgentEvent::Turn(TurnEvent::Started))
}

fn prompt(text: &str) -> AppEvent {
    agent(AgentEvent::Turn(TurnEvent::Prompt { text: text.into() }))
}

fn completed() -> AppEvent {
    completed_in(0)
}

fn completed_in(duration_ms: u64) -> AppEvent {
    agent(AgentEvent::Turn(TurnEvent::Completed {
        usage: oven_llm::Usage::default(),
        duration_ms,
    }))
}

fn failed(message: &str, duration_ms: u64) -> AppEvent {
    agent(AgentEvent::Turn(TurnEvent::Failed {
        error: AgentError::new(message),
        duration_ms,
    }))
}

fn cancelled() -> AppEvent {
    cancelled_in(0)
}

fn cancelled_in(duration_ms: u64) -> AppEvent {
    agent(AgentEvent::Turn(TurnEvent::Cancelled { duration_ms }))
}

fn loop_limit_reached(max_iters: usize) -> AppEvent {
    agent(AgentEvent::Turn(TurnEvent::LoopLimitReached {
        request_id: UserRequestId(1),
        max_iters,
    }))
}

fn kinds_of(t: &Transcript) -> Vec<LineKind> {
    t.rows.iter().map(|r| r.kind).collect()
}

fn all_details_collapsed(t: &Transcript) -> bool {
    t.rows
        .iter()
        .filter_map(|row| row.collapsible.as_ref())
        .all(|detail| detail.is_fully_collapsed())
}

#[test]
fn tool_end_adds_no_extra_row() {
    let mut t = Transcript::new();
    t.push_prompt(LineKind::User, "q");
    t.on_event(&tool_start(
        1,
        "bash",
        serde_json::json!({ "command": "ls" }),
    ));
    t.on_event(&tool_end(1, true, "done"));
    assert_eq!(kinds_of(&t), vec![LineKind::User, LineKind::Activity]);
    assert_eq!(t.rows[1].text, "Ran 1 command");
}

#[test]
fn done_appends_elapsed_after_answer() {
    let mut t = Transcript::new();
    t.push_prompt(LineKind::User, "q");
    t.on_event(&text_delta("a"));
    t.on_event(&completed_in(1_500));
    assert_eq!(
        kinds_of(&t),
        vec![LineKind::User, LineKind::Text, LineKind::Separator]
    );
    assert_eq!(t.rows.last().map(|r| r.text.as_str()), Some(ELAPSED_1_5S));
}

#[test]
fn separator_comes_after_tool_followup_not_between() {
    let mut t = Transcript::new();
    t.push_prompt(LineKind::User, "q");
    t.on_event(&tool_start(
        1,
        "bash",
        serde_json::json!({ "command": "ls" }),
    ));
    t.on_event(&tool_end(1, true, "done"));
    t.on_event(&text_delta("ok"));
    t.on_event(&completed());
    assert_eq!(
        kinds_of(&t),
        vec![
            LineKind::User,
            LineKind::Activity,
            LineKind::Text,
            LineKind::Separator,
        ]
    );
}

#[test]
fn loop_limit_reached_appends_system_line() {
    let mut t = Transcript::new();
    t.push_prompt(LineKind::User, "q");
    t.on_event(&loop_limit_reached(100));
    assert_eq!(kinds_of(&t), vec![LineKind::User, LineKind::System]);
    let expected = format!("{LOOP_LIMIT_REACHED} (100 iterations)");
    assert_eq!(t.rows.last().unwrap().text, expected);
}

/// A subagent's task is its first user message: the runtime raises it, so
/// the transcript opens with the question the subagent was asked.
#[test]
fn a_raised_prompt_is_the_first_user_row() {
    let mut t = Transcript::new();
    t.on_event(&prompt("read note.txt and report what it says"));
    t.on_event(&text_delta("the file says hello"));
    t.on_event(&tool_start(
        1,
        "read",
        serde_json::json!({ "path": "note.txt" }),
    ));

    assert_eq!(
        kinds_of(&t),
        vec![LineKind::User, LineKind::Text, LineKind::Activity]
    );
    assert_eq!(
        t.rows[0].text.as_str(),
        "read note.txt and report what it says"
    );
}

/// A prompt lands after whatever was streaming: the text is flushed first, so
/// the question is never answered before it is asked.
#[test]
fn a_raised_prompt_lands_after_the_streamed_text() {
    let mut t = Transcript::new();
    t.on_event(&text_delta("the file says hello"));
    t.on_event(&prompt("read note.txt"));

    assert_eq!(kinds_of(&t), vec![LineKind::Text, LineKind::User]);
    assert_eq!(t.rows[0].text.as_str(), "the file says hello");
    assert_eq!(t.rows[1].text.as_str(), "read note.txt");
}

#[test]
fn a_subagent_notice_appends_system_line() {
    let mut t = Transcript::new();
    t.push_prompt(LineKind::User, "q");
    t.on_event(&agent(AgentEvent::Turn(TurnEvent::NoticeAppended {
        text: NOTICE.into(),
    })));
    assert_eq!(kinds_of(&t), vec![LineKind::User, LineKind::System]);
    assert_eq!(t.rows.last().unwrap().text, NOTICE);
}

#[test]
fn a_notice_draws_its_tally_not_its_report() {
    let mut t = Transcript::new();
    t.push_prompt(LineKind::User, "q");
    t.on_event(&agent(AgentEvent::Turn(TurnEvent::NoticeAppended {
        text: format!("{NOTICE}\n\nthe file says hello"),
    })));
    assert_eq!(t.rows.last().unwrap().text, NOTICE);
}

#[test]
fn a_seeded_notice_is_a_system_line_not_a_prompt() {
    let mut t = Transcript::new();
    t.seed(&[
        Message::user_text("delegate it"),
        Message::user_text(format!("{NOTICE_MARK} {NOTICE}")),
        Message::assistant_text("all done"),
    ]);
    assert_eq!(
        kinds_of(&t),
        vec![
            LineKind::User,
            LineKind::System,
            LineKind::Text,
            LineKind::Separator
        ]
    );
    assert_eq!(
        t.rows[1].text, NOTICE,
        "the mark is a wire detail, not text"
    );
    assert_eq!(
        t.rewind_text().as_deref(),
        Some("delegate it"),
        "a notice is never the row a rewind puts back"
    );
}

#[test]
fn a_notice_reads_the_same_live_and_reloaded() {
    let mut live = Transcript::new();
    live.push_prompt(LineKind::User, "delegate it");
    live.on_event(&agent(AgentEvent::Turn(TurnEvent::NoticeAppended {
        text: NOTICE.into(),
    })));

    let mut reloaded = Transcript::new();
    reloaded.seed(&[
        Message::user_text("delegate it"),
        Message::user_text(format!("{NOTICE_MARK} {NOTICE}")),
    ]);

    assert_eq!(kinds_of(&live), kinds_of(&reloaded));
    assert_eq!(
        live.rows.last().unwrap().text,
        reloaded.rows.last().unwrap().text,
        "a notice a session reloaded is drawn the way the live one was"
    );
}

#[test]
fn compaction_cancelled_appends_system_line() {
    let mut t = Transcript::new();
    t.push_prompt(LineKind::User, "q");
    t.on_event(&AppEvent::compaction(CompactionEvent::Cancelled));
    assert_eq!(
        kinds_of(&t),
        vec![LineKind::User, LineKind::System, LineKind::Separator]
    );
    assert_eq!(t.rows[1].text.as_str(), COMPACTION_CANCELLED);
}

#[test]
fn cancellation_without_a_duration_still_has_one_visible_label() {
    let mut t = Transcript::new();
    t.push_prompt(LineKind::User, "q");
    t.on_event(&cancelled());
    assert_eq!(kinds_of(&t), vec![LineKind::User, LineKind::Separator]);
    assert_eq!(t.rows[1].text.as_str(), "Cancelled");
}

#[test]
fn an_error_seals_the_activity_before_the_next_tool() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(
        1,
        "bash",
        serde_json::json!({ "command": "ls" }),
    ));
    t.on_event(&tool_end(1, true, "ok"));
    t.on_event(&AppEvent::reported(oven_errors::Report::new(
        oven_errors::Code::RequestFailed,
        "boom",
    )));
    t.on_event(&tool_start(
        2,
        "bash",
        serde_json::json!({ "command": "pwd" }),
    ));

    assert_eq!(
        kinds_of(&t),
        vec![
            LineKind::Activity,
            LineKind::Error,
            LineKind::Separator,
            LineKind::Activity,
        ]
    );
    assert_eq!(
        row_texts(&t),
        vec![
            "Ran 1 command",
            crate::errors::message(oven_errors::Code::RequestFailed),
            "",
            "Ran 1 command"
        ]
    );
    assert_eq!(t.rows[1].collapsible.as_ref().unwrap().body(), "boom");
}

#[test]
fn a_folded_diff_stays_folded_when_thinking_continues() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(1, "file_edit", file_edit_input()));
    t.on_event(&tool_end(1, true, EDIT_SUCCESS));
    ready(&mut t, Rect::new(0, 0, 80, 16));

    let has = |t: &Transcript, needle: &str| {
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains(needle))
    };
    assert!(has(&t, "Edited src/main.rs"), "the row says what it edited");
    assert!(has(&t, "- old"), "the latest edit previews automatically");
    let diff_row = item_row_of(&t, 0, "Edited src/main.rs");
    double_click(&mut t, 2, diff_row);
    assert!(has(&t, "- old"), "the user opens the diff");

    double_click(&mut t, 2, diff_row);
    assert!(!has(&t, "- old"), "the user folds the diff");

    t.on_event(&thinking("more"));
    assert!(!has(&t, "- old"), "a folded diff stays folded");

    t.on_event(&completed());

    assert!(
        has(&t, "Edited src/main.rs"),
        "the folded diff is still there"
    );
    assert!(!has(&t, "- old"), "and it is still folded");
}

#[test]
fn edits_across_steps_share_one_change_list() {
    let mut t = Transcript::new();
    t.on_event(&thinking("first"));
    t.on_event(&thinking_done(1_000));
    t.on_event(&tool_start(1, "file_edit", file_edit_input()));
    t.on_event(&tool_end(1, true, EDIT_SUCCESS));
    t.on_event(&thinking("second"));
    t.on_event(&thinking_done(500));
    t.on_event(&tool_start(
        2,
        "file_edit",
        file_edit_input_at("src/lib.rs"),
    ));
    t.on_event(&tool_end(2, true, EDIT_SUCCESS));

    assert_eq!(
        kinds_of(&t),
        vec![LineKind::Activity, LineKind::Changes, LineKind::Activity]
    );
    assert_eq!(t.rows[0].text, "Thought for 1s");
    assert_eq!(t.rows[2].text, "Thought for 0.5s");
    assert_eq!(t.rows[1].text, "Edited 2 files  +2 -2");
    assert_eq!(
        item_titles(&t, 1),
        ["Edited src/main.rs  +1 -1", "Edited src/lib.rs  +1 -1"]
    );
}

/// Two edit steps with thinking off: the agent emits step boundaries and, on
/// some providers, a whitespace text delta. Neither may open a second row.
fn two_edits_without_thinking(between: &[AppEvent]) -> Transcript {
    let mut t = Transcript::new();
    t.push_prompt(LineKind::User, "fix it");
    t.on_event(&agent(AgentEvent::Turn(TurnEvent::Started)));
    t.on_event(&agent(AgentEvent::Turn(TurnEvent::StepStarted {
        index: 1,
        model: None,
    })));
    t.on_event(&tool_start(1, "file_edit", file_edit_input()));
    t.on_event(&tool_end(1, true, EDIT_SUCCESS));
    t.on_event(&agent(AgentEvent::Turn(TurnEvent::StepFinished {
        index: 1,
        stop: StepStop::ToolUse,
        sources: Vec::new(),
        provider_ms: 10,
    })));
    t.on_event(&agent(AgentEvent::Turn(TurnEvent::StepStarted {
        index: 2,
        model: None,
    })));
    for event in between {
        t.on_event(event);
    }
    t.on_event(&tool_start(
        2,
        "file_edit",
        file_edit_input_at("src\\lib.rs"),
    ));
    t.on_event(&tool_end(2, true, EDIT_SUCCESS));
    t.on_event(&text_delta("done"));
    t.on_event(&completed());
    t
}

#[test]
fn tool_steps_without_thinking_share_one_change_list() {
    let t = two_edits_without_thinking(&[]);
    assert_eq!(
        kinds_of(&t),
        vec![
            LineKind::User,
            LineKind::Changes,
            LineKind::Text,
            LineKind::Separator
        ]
    );
    assert_eq!(t.rows[1].text, "Edited 2 files  +2 -2");
    assert_eq!(
        item_titles(&t, 1),
        vec![
            "Edited src/main.rs  +1 -1".to_string(),
            "Edited src\\lib.rs  +1 -1".to_string()
        ]
    );
}

#[test]
fn blank_text_between_tool_steps_does_not_split_the_activity() {
    const GAPS: &[&str] = &["\n", "\r\n", "\r", " \n\t"];
    for gap in GAPS {
        let t = two_edits_without_thinking(&[text_delta(gap)]);
        assert_eq!(
            kinds_of(&t),
            vec![
                LineKind::User,
                LineKind::Changes,
                LineKind::Text,
                LineKind::Separator
            ],
            "gap {gap:?}"
        );
        assert_eq!(t.rows[1].text, "Edited 2 files  +2 -2", "gap {gap:?}");
        assert_eq!(t.rows[2].text, "done", "gap {gap:?}");
    }
}

#[test]
fn visible_text_between_tool_steps_keeps_the_turn_change_list() {
    let t = two_edits_without_thinking(&[text_delta("checking")]);
    assert_eq!(
        kinds_of(&t),
        [
            LineKind::User,
            LineKind::Changes,
            LineKind::Text,
            LineKind::Text,
            LineKind::Separator
        ]
    );
    assert_eq!(
        row_texts(&t),
        ["fix it", "Edited 2 files  +2 -2", "checking", "done", ""]
    );
}

#[test]
fn seeded_blank_text_between_edits_stays_one_activity() {
    let mut t = Transcript::new();
    t.seed(&[
        Message::user_text("fix it"),
        Message::assistant(vec![ContentBlock::ToolUse(ToolUse::new(
            "e1",
            "file_edit",
            file_edit_input(),
        ))]),
        Message::tool_result("e1", EDIT_SUCCESS, false),
        Message::assistant(vec![
            ContentBlock::Text {
                text: "\r\n".into(),
            },
            ContentBlock::ToolUse(ToolUse::new(
                "e2",
                "file_edit",
                file_edit_input_at("src\\lib.rs"),
            )),
        ]),
        Message::tool_result("e2", EDIT_SUCCESS, false),
        Message::assistant_text("done"),
    ]);
    assert_eq!(
        kinds_of(&t),
        vec![
            LineKind::User,
            LineKind::Changes,
            LineKind::Text,
            LineKind::Separator
        ]
    );
    assert_eq!(t.rows[1].text, "Edited 2 files  +2 -2");
}

#[test]
fn interleaved_work_keeps_changes_separate_from_folded_tools() {
    let mut t = Transcript::new();
    t.push_prompt(LineKind::User, "fix it");
    t.on_event(&thinking("look around"));
    t.on_event(&thinking_done(1_500));
    t.on_event(&tool_start(
        1,
        "bash",
        serde_json::json!({ "command": "ls" }),
    ));
    t.on_event(&tool_end(1, true, "src"));
    t.on_event(&thinking("now edit"));
    t.on_event(&thinking_done(300));
    t.on_event(&tool_start(2, "file_edit", file_edit_input()));
    t.on_event(&tool_end(2, true, EDIT_SUCCESS));
    t.on_event(&text_delta("done"));
    t.on_event(&completed());
    ready(&mut t, Rect::new(0, 0, 80, 24));

    assert_eq!(
        kinds_of(&t),
        vec![
            LineKind::User,
            LineKind::Activity,
            LineKind::Changes,
            LineKind::Text,
            LineKind::Separator
        ]
    );
    assert!(
        !t.rows[1].collapsible.as_ref().unwrap().is_expanded(),
        "thinking and tools share one folded row"
    );
    assert!(
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains("fix it"))
    );
    assert!(
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains("done"))
    );
    assert!(
        t.wrapped()
            .iter()
            .all(|line| !line_text(line).contains("look around")
                && !line_text(line).contains("Ran ls")
                && !line_text(line).contains("- old"))
    );

    toggle_row(&mut t, 1);
    assert!(item_titles(&t, 1).len() >= 2);
    assert!(
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains(THOUGHT_1_5S))
    );
    assert!(
        t.wrapped()
            .iter()
            .all(|line| !line_text(line).contains("look around")),
        "opening the activity shows the inner headers, not every body"
    );
}

#[test]
fn thinking_delta_shows_label_not_content() {
    let mut t = Transcript::new();
    t.on_event(&thinking("secret chain of thought"));
    t.on_event(&thinking(" more secrets"));
    t.on_event(&text_delta("answer"));
    t.on_event(&completed());
    assert_eq!(
        kinds_of(&t),
        vec![LineKind::Activity, LineKind::Text, LineKind::Separator]
    );
    assert_eq!(t.rows[0].text, THOUGHT_LABEL);
    assert_eq!(t.rows[1].text, "answer");
    assert!(t.rows.iter().all(|r| !r.text.contains("secret")));
}

#[test]
fn thinking_label_until_the_agent_reports_the_duration() {
    let mut t = Transcript::new();
    t.on_event(&thinking("planning"));
    assert_eq!(t.rows[0].text, THINKING_LABEL);

    t.on_event(&thinking_done(1_500));
    assert_eq!(t.rows[0].text, THOUGHT_1_5S);
    assert_eq!(t.rows[0].collapsible.as_ref().unwrap().body(), "planning");
}

#[test]
fn thinking_duration_lands_on_its_own_row() {
    const NOTICE: &str = "approval required";
    let mut t = Transcript::new();
    t.on_event(&thinking("planning"));
    t.push_row(LineKind::System, NOTICE);
    t.on_event(&thinking_done(1_500));

    assert_eq!(t.rows[0].text, THOUGHT_1_5S);
    assert_eq!(t.rows[1].text, NOTICE);
}

#[test]
fn reported_thinking_duration_survives_the_answer() {
    let mut t = Transcript::new();
    t.push_prompt(LineKind::User, "q");
    t.on_event(&thinking("planning"));
    t.on_event(&thinking_done(1_500));
    t.on_event(&text_delta("answer"));
    t.on_event(&completed());

    assert_eq!(
        kinds_of(&t),
        vec![
            LineKind::User,
            LineKind::Activity,
            LineKind::Text,
            LineKind::Separator
        ]
    );
    assert_eq!(t.rows[1].text, THOUGHT_1_5S);
}

#[test]
fn reported_thinking_duration_survives_the_tool_it_led_to() {
    let mut t = Transcript::new();
    t.on_event(&thinking("planning"));
    t.on_event(&thinking_done(1_500));
    t.on_event(&tool_start(
        1,
        "bash",
        serde_json::json!({ "command": "ls" }),
    ));

    assert_eq!(kinds_of(&t), vec![LineKind::Activity]);
    assert_eq!(t.rows[0].text, BURST_SUMMARY);
    let Section::Item { title, detail, .. } =
        &t.rows[0].collapsible.as_ref().unwrap().sections()[0]
    else {
        panic!("thinking stays a nested item");
    };
    assert_eq!(title, THOUGHT_1_5S);
    assert_eq!(detail.body(), "planning");
}

#[test]
fn seeded_reasoning_renders_before_the_answer_it_precedes() {
    let mut t = Transcript::new();
    t.seed_timed(&[
        (Arc::new(Message::user_text("q")), 0, None),
        (
            Arc::new(Message::assistant(vec![
                ContentBlock::Text {
                    text: "answer".into(),
                },
                ContentBlock::Thinking {
                    thinking: "reasoning".into(),
                },
            ])),
            1_000,
            Some(1_500),
        ),
    ]);

    assert_eq!(
        kinds_of(&t),
        vec![
            LineKind::User,
            LineKind::Activity,
            LineKind::Text,
            LineKind::Separator
        ]
    );
    assert_eq!(t.rows[1].text, THOUGHT_1_5S);
    assert_eq!(t.rows[2].text, "answer");
    assert_eq!(t.rows[3].text, ELAPSED_1S);
}

#[test]
fn tool_result_double_click_toggles_detail() {
    const OUTPUT: &str = "updated\nmore lines of output";

    let mut t = Transcript::new();
    t.on_event(&tool_start(10, "todo_write", todo_input()));
    t.on_event(&tool_end(10, true, OUTPUT));
    ready(&mut t, Rect::new(0, 0, 80, 10));

    let detail = result_detail(&t, 0);
    assert_eq!(detail.body(), OUTPUT);
    let has = |t: &Transcript| {
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains("more lines of output"))
    };
    assert!(
        !has(&t),
        "a finished result shows its title alone while the turn runs"
    );

    let header_y = t
        .wrapped()
        .iter()
        .position(|line| line_text(line).contains(RESULT_LABEL))
        .expect("result header") as u16;
    double_click(&mut t, 2, header_y);
    assert!(has(&t), "the user opens the result: its output shows");

    double_click(&mut t, 2, header_y);
    assert!(!has(&t), "and closes it again");
}

#[test]
fn thinking_double_click_toggles_detail() {
    const THINKING: &str = "inspect the implementation";

    let mut t = Transcript::new();
    t.on_event(&thinking(THINKING));
    t.on_event(&completed());
    ready(&mut t, Rect::new(0, 0, 80, 8));

    let detail = t.rows[0].collapsible.as_ref().expect("thinking detail");
    assert_eq!(detail.body(), THINKING);
    assert!(!detail.is_expanded());
    assert!(t.wrapped().iter().all(|line| {
        !line
            .spans
            .iter()
            .any(|span| span.content.contains(THINKING))
    }));

    double_click(&mut t, 2, 0);

    assert!(
        t.rows[0]
            .collapsible
            .as_ref()
            .expect("thinking detail")
            .is_expanded()
    );
    assert!(t.wrapped().iter().any(|line| {
        line.spans
            .iter()
            .any(|span| span.content.contains(THINKING))
    }));

    t.handle_mouse(
        mouse(MouseEventKind::Up(MouseButton::Left), 2, 0),
        &State::new(),
    );
    double_click(&mut t, 2, 0);
    assert!(
        !t.rows[0]
            .collapsible
            .as_ref()
            .expect("thinking detail")
            .is_expanded()
    );
}

#[test]
fn expanding_a_block_grows_downward_and_keeps_its_header() {
    const DETAIL: &str = "body one\nbody two\nbody three";

    let mut t = Transcript::new();
    for i in 0..8 {
        t.push_row(LineKind::Text, &format!("line {i}"));
    }
    t.push_row(LineKind::ToolResult(true), DETAIL);
    for i in 0..2 {
        t.push_row(LineKind::Text, &format!("tail {i}"));
    }
    ready(&mut t, Rect::new(0, 0, 80, 6));
    let detail = t.rows[8].collapsible.as_ref().expect("result detail");
    assert!(!detail.is_expanded(), "a later row collapsed it");

    let header = t.rows[8].headers[0].line;
    let top = t.current_top();
    assert!(t.top.is_none(), "the view follows the bottom");
    assert!(top <= header && header < top + 6, "header is on screen");

    double_click(&mut t, 2, u16::try_from(header - top).expect("screen row"));

    assert!(
        t.rows[8]
            .collapsible
            .as_ref()
            .expect("result detail")
            .is_expanded()
    );
    assert_eq!(
        t.current_top(),
        top,
        "the header must stay where it was clicked"
    );
    assert!(t.top.is_some(), "the anchor pins the view");
    let start = t.current_top();
    assert!(start <= header && header < start + 6);
    assert!(
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains("body two"))
    );
}

#[test]
fn answer_folds_thinking_and_keeps_the_file_list() {
    let mut t = Transcript::new();
    t.on_event(&thinking("plan"));
    assert!(
        t.rows[0].collapsible.as_ref().unwrap().is_expanded(),
        "the row opens while its turn runs"
    );

    t.on_event(&tool_start(1, "file_edit", file_edit_input()));
    t.on_event(&tool_end(1, true, "edited"));
    assert_eq!(kinds_of(&t), vec![LineKind::Activity, LineKind::Changes]);
    assert!(t.rows[1].collapsible.as_ref().unwrap().is_expanded());
    assert_eq!(t.rows[1].text, "Edited 1 file  +1 -1");

    t.on_event(&text_delta("done"));
    t.on_event(&completed());
    assert!(!t.rows[0].collapsible.as_ref().unwrap().is_expanded());
    assert_eq!(t.rows[2].text, "done");
}

#[test]
fn a_row_the_user_closed_stays_closed() {
    let mut t = Transcript::new();
    t.on_event(&thinking("plan"));
    t.rows[0]
        .collapsible
        .as_mut()
        .expect("activity body")
        .toggle();

    t.on_event(&tool_start(1, "file_edit", file_edit_input()));
    t.on_event(&tool_end(1, true, "edited"));
    t.on_event(&thinking("more"));
    assert!(
        !t.rows[0].collapsible.as_ref().unwrap().is_expanded(),
        "a closed row is not reopened by the next event"
    );

    t.on_event(&completed());
    assert!(!t.rows[0].collapsible.as_ref().unwrap().is_expanded());
}

#[test]
fn a_row_the_user_opened_survives_the_end_of_the_turn() {
    let mut t = Transcript::new();
    t.on_event(&thinking("plan"));
    let body = t.rows[0].collapsible.as_mut().expect("activity body");
    body.toggle();
    body.toggle();

    t.on_event(&tool_start(1, "file_edit", file_edit_input()));
    t.on_event(&completed());
    assert!(
        t.rows[0].collapsible.as_ref().unwrap().is_expanded(),
        "a row the user opened stays open once the turn moves on"
    );
}

#[test]
fn ended_stream_collapses_its_details() {
    let mut t = Transcript::new();
    t.on_event(&thinking("plan"));
    t.on_event(&thinking_done(1_500));
    assert!(
        t.rows[0].collapsible.as_ref().unwrap().is_expanded(),
        "the row stays open while its turn runs"
    );

    t.on_event(&started());
    t.push_prompt(LineKind::User, "next");
    assert!(
        !t.rows[0].collapsible.as_ref().unwrap().is_expanded(),
        "the next prompt folds it"
    );
}

#[test]
fn seed_collapsibles_stay_collapsed() {
    let mut t = Transcript::new();
    t.seed(&[
        Message::assistant(vec![
            ContentBlock::Thinking {
                thinking: "one".into(),
            },
            ContentBlock::ToolUse(ToolUse::new("e1", "file_edit", file_edit_input())),
        ]),
        Message::tool_result(
            "e1",
            "edited src/main.rs: replaced 1 occurrence(s), 3 bytes -> 3 bytes",
            false,
        ),
    ]);
    assert!(all_details_collapsed(&t));
}

#[test]
fn thinking_hover_paints_gray_background() {
    let hover_bg = theme::hover().bg.expect("hover bg");

    let mut t = Transcript::new();
    t.push_prompt(LineKind::User, "q");
    t.on_event(&thinking("secret"));
    t.on_event(&completed());
    let area = Rect::new(0, 0, 40, 8);
    ready(&mut t, area);

    let header_y = 4;
    let backend = TestBackend::new(area.width, area.height);
    let mut terminal = Terminal::new(backend).unwrap();

    t.handle_mouse(mouse(MouseEventKind::Moved, 3, header_y), &State::new());
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();
    let buf = terminal.backend().buffer();
    assert_eq!(buf[(3, header_y)].style().bg, Some(hover_bg));
    assert_eq!(
        buf[(area.width - 1, header_y)].style().bg,
        Some(hover_bg),
        "hover must cover trailing blank cells"
    );
    assert_ne!(buf[(3, 0)].style().bg, Some(hover_bg));

    t.handle_mouse(mouse(MouseEventKind::Moved, 3, 0), &State::new());
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();
    let buf = terminal.backend().buffer();
    assert_ne!(buf[(3, header_y)].style().bg, Some(hover_bg));
}

#[test]
fn seed_collapses_consecutive_thinking() {
    let mut t = Transcript::new();
    t.seed(&[Message::assistant(vec![
        ContentBlock::Thinking {
            thinking: "one".into(),
        },
        ContentBlock::Thinking {
            thinking: "two".into(),
        },
        ContentBlock::Text { text: "hi".into() },
    ])]);
    assert_eq!(
        kinds_of(&t),
        vec![LineKind::Activity, LineKind::Text, LineKind::Separator]
    );
    assert_eq!(t.rows[0].text, THOUGHT_LABEL);
    assert_eq!(
        t.rows[0]
            .collapsible
            .as_ref()
            .expect("thinking detail")
            .body(),
        "onetwo"
    );
    assert_eq!(
        t.rows.last().map(|r| r.text.as_str()),
        Some(""),
        "legacy sessions without timestamps keep a plain separator"
    );
}

#[test]
fn seed_without_thinking_record_keeps_thought_label() {
    let mut t = Transcript::new();
    t.seed_timed(&[(
        Arc::new(Message::assistant(vec![ContentBlock::Thinking {
            thinking: "plan".into(),
        }])),
        1_000,
        None,
    )]);
    assert_eq!(t.rows[0].text, THOUGHT_LABEL);
}

#[test]
fn seed_timed_shows_thought_duration() {
    let mut t = Transcript::new();
    t.seed_timed(&[(
        Arc::new(Message::assistant(vec![
            ContentBlock::Thinking {
                thinking: "plan".into(),
            },
            ContentBlock::Text { text: "ok".into() },
        ])),
        2_500,
        Some(1_500),
    )]);
    assert_eq!(t.rows[0].kind, LineKind::Activity);
    assert_eq!(t.rows[0].text, THOUGHT_1_5S);
}

#[test]
fn live_tools_aggregate_counts_and_failures() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(
        1,
        "bash",
        serde_json::json!({ "command": "ls" }),
    ));
    t.on_event(&tool_end(1, true, "ok"));
    t.on_event(&tool_start(
        2,
        "bash",
        serde_json::json!({ "command": "pwd" }),
    ));
    t.on_event(&tool_end(2, false, "boom"));
    t.on_event(&tool_start(
        3,
        "file_read",
        serde_json::json!({ "path": "a" }),
    ));
    t.on_event(&tool_end(3, true, "hi"));
    assert_eq!(kinds_of(&t), vec![LineKind::Activity]);
    assert_eq!(t.rows[0].text, "Ran 1 command, Read 1 file, 1 failed");
    assert_eq!(
        t.rows[0].collapsible.as_ref().expect("burst detail").body(),
        "Ran ls\nRan pwd\nboom\nRead a"
    );
}

#[test]
fn live_tool_end_rewrites_same_summary_row() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(
        1,
        "bash",
        serde_json::json!({ "command": "ls" }),
    ));
    assert_eq!(t.rows.len(), 1);
    assert_eq!(t.rows[0].text, "Ran 1 command");
    t.on_event(&tool_end(1, false, "boom"));
    assert_eq!(t.rows.len(), 1);
    assert_eq!(t.rows[0].kind, LineKind::Activity);
    assert_eq!(t.rows[0].text, "1 failed");
}

#[test]
fn an_approval_starts_a_new_activity_below_the_notice() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(
        1,
        "bash",
        serde_json::json!({ "command": "ls" }),
    ));
    t.on_event(&tool_end(1, true, "ok"));
    t.on_event(&agent(AgentEvent::Tool(ToolEvent::ApprovalRequested {
        spec: None,
        request_id: UserRequestId(1),
        call_id: ToolCallId(2),
        name: "bash".into(),
        view: request_view("run rm -rf /"),
    })));
    t.on_event(&tool_start(
        2,
        "bash",
        serde_json::json!({ "command": "pwd" }),
    ));
    t.on_event(&tool_end(2, true, "ok"));

    assert_eq!(
        kinds_of(&t),
        vec![LineKind::Activity, LineKind::Approval, LineKind::Activity]
    );
    assert_eq!(t.rows[0].text, "Ran 1 command");
    assert_eq!(t.rows[1].text, "approval required · run rm -rf /");
    assert_eq!(t.rows[2].text, "Ran 1 command");
    assert_eq!(
        t.rows[2].collapsible.as_ref().expect("burst detail").body(),
        "Ran pwd"
    );
}

#[test]
fn an_approval_notice_is_drawn_above_the_call_it_asks_about() {
    const WIDTH: u16 = 80;
    const HEIGHT: u16 = 20;
    let mut t = Transcript::new();
    wide(&mut t);
    t.start_user_turn("run it");
    t.on_event(&thinking("the shell needs a hand"));
    t.on_event(&agent(AgentEvent::Tool(ToolEvent::ApprovalRequested {
        spec: None,
        request_id: UserRequestId(1),
        call_id: ToolCallId(2),
        name: "bash".into(),
        view: request_view("run ls"),
    })));
    t.on_event(&tool_start(
        2,
        "bash",
        serde_json::json!({ "command": "ls" }),
    ));
    t.on_event(&tool_end(2, true, "ok"));

    let rows = drawn_rows(&mut t, WIDTH, HEIGHT);
    let notice = rows
        .iter()
        .position(|row| row.contains("approval required"))
        .expect("the notice is drawn");
    let call = rows
        .iter()
        .position(|row| row.contains(BURST_SUMMARY))
        .expect("the call is drawn");

    assert!(
        notice < call,
        "the notice lands above the call it asks about"
    );
}

#[test]
fn an_approval_notice_wears_its_own_colour() {
    const WIDTH: u16 = 80;
    const HEIGHT: u16 = 10;
    let mut t = Transcript::new();
    wide(&mut t);
    t.start_user_turn("run it");
    t.on_event(&agent(AgentEvent::Tool(ToolEvent::ApprovalRequested {
        spec: None,
        request_id: UserRequestId(1),
        call_id: ToolCallId(2),
        name: "bash".into(),
        view: request_view("run ls"),
    })));

    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let row = (0..HEIGHT)
        .find(|y| {
            (0..WIDTH)
                .map(|x| buffer[(x, *y)].symbol())
                .collect::<String>()
                .contains("approval required")
        })
        .expect("the notice is drawn");

    assert_eq!(buffer[(3, row)].style().fg, theme::approval().fg);
}

#[test]
fn a_loop_limit_notice_starts_a_new_activity_below_it() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(
        1,
        "bash",
        serde_json::json!({ "command": "ls" }),
    ));
    t.on_event(&tool_end(1, true, "ok"));
    t.on_event(&loop_limit_reached(5));
    t.on_event(&tool_start(
        2,
        "bash",
        serde_json::json!({ "command": "pwd" }),
    ));
    t.on_event(&tool_end(2, true, "ok"));

    assert_eq!(
        kinds_of(&t),
        vec![LineKind::Activity, LineKind::System, LineKind::Activity]
    );
    assert_eq!(t.rows[0].text, "Ran 1 command");
    assert_eq!(
        t.rows[1].text,
        format!("{LOOP_LIMIT_REACHED} (5 iterations)")
    );
    assert_eq!(t.rows[2].text, "Ran 1 command");
    assert_eq!(
        t.rows[2].collapsible.as_ref().expect("burst detail").body(),
        "Ran pwd"
    );
}

#[test]
fn a_loop_limit_notice_is_drawn_above_the_work_it_asks_about() {
    const WIDTH: u16 = 80;
    const HEIGHT: u16 = 20;
    let mut t = Transcript::new();
    wide(&mut t);
    t.start_user_turn("run it");
    t.on_event(&thinking("the shell needs a hand"));
    t.on_event(&loop_limit_reached(5));
    t.on_event(&tool_start(
        2,
        "bash",
        serde_json::json!({ "command": "ls" }),
    ));
    t.on_event(&tool_end(2, true, "ok"));

    let rows = drawn_rows(&mut t, WIDTH, HEIGHT);
    let notice = rows
        .iter()
        .position(|row| row.contains(LOOP_LIMIT_REACHED))
        .expect("the notice is drawn");
    let call = rows
        .iter()
        .position(|row| row.contains(BURST_SUMMARY))
        .expect("the call is drawn");

    assert!(
        notice < call,
        "the notice lands above the work it asks about"
    );
}

#[test]
fn burst_collapses_once_the_next_row_arrives() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(
        1,
        "grep",
        serde_json::json!({ "pattern": "todo", "path": "src" }),
    ));
    t.on_event(&tool_end(1, true, "src/main.rs:1:todo"));
    assert!(
        t.rows[0]
            .collapsible
            .as_ref()
            .expect("burst detail")
            .is_expanded(),
        "a tool run opens while its turn runs"
    );

    t.on_event(&text_delta("done"));
    assert!(
        !t.rows[0]
            .collapsible
            .as_ref()
            .expect("burst detail")
            .is_expanded()
    );
}

#[test]
fn burst_double_click_toggles_call_list() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(
        1,
        "file_read",
        serde_json::json!({ "path": "src/main.rs" }),
    ));
    t.on_event(&tool_end(1, true, "hi"));
    t.on_event(&text_delta("done"));
    ready(&mut t, Rect::new(0, 0, 80, 10));

    assert!(
        t.wrapped()
            .iter()
            .all(|line| !line_text(line).contains("Read src/main.rs"))
    );
    let header_y = t
        .wrapped()
        .iter()
        .position(|line| line_text(line).contains("Read 1 file"))
        .expect("burst header") as u16;
    double_click(&mut t, 2, header_y);

    assert!(
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains("Read src/main.rs"))
    );
}

#[test]
fn live_thinking_body_shows_only_the_line_it_is_on() {
    let mut t = Transcript::new();
    stream_thinking(&mut t, 12);
    ready(&mut t, Rect::new(0, 0, 80, 24));
    let has = |t: &Transcript, needle: &str| {
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains(needle))
    };

    assert_eq!(
        t.wrapped().len(),
        2,
        "the row and its line: {:?}",
        t.wrapped()
    );
    assert!(
        has(&t, "t12"),
        "the open row shows the line the thought is on"
    );
    assert!(!has(&t, "t11"), "the lines before it are not drawn");

    toggle_row(&mut t, 0);
    assert!(!has(&t, "t12"), "the user closes the row");

    t.on_event(&thinking_done(1_500));
    assert!(!has(&t, "t12"), "a closed row stays closed");

    t.on_event(&completed());
    assert!(!has(&t, "t12"), "the row folds once the turn moves on");

    toggle_row(&mut t, 0);
    let has = |needle: &str| {
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains(needle))
    };
    assert!(has("t01"), "the whole thought shows once the turn is over");
    assert!(has("t12"));
}

/// A row the user opened shows its whole body, even while the turn runs.
#[test]
fn an_opened_activity_row_shows_the_line_the_thought_is_on() {
    let mut t = Transcript::new();
    stream_thinking(&mut t, 6);
    ready(&mut t, Rect::new(0, 0, 80, 24));
    let has = |t: &Transcript, needle: &str| {
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains(needle))
    };
    assert!(!has(&t, "t01"), "the live row shows one line");

    toggle_row(&mut t, 0);
    toggle_row(&mut t, 0);

    assert!(
        has(&t, "t06"),
        "the user opened the row: the thought shows the line it is on"
    );
    assert!(
        !has(&t, "t01"),
        "a thought is never released in full while the turn runs"
    );
}

#[test]
fn open_tool_burst_body_shows_only_the_newest_call() {
    let mut t = Transcript::new();
    for i in 1..=10 {
        t.on_event(&tool_start(
            i as u64,
            "bash",
            serde_json::json!({ "command": format!("c{i:02}") }),
        ));
    }
    ready(&mut t, Rect::new(0, 0, 80, 24));
    let has = |t: &Transcript, needle: &str| {
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains(needle))
    };

    assert!(has(&t, "c10"), "the open row shows the newest call");
    assert!(!has(&t, "c01"), "the calls before it are not drawn");

    t.on_event(&completed());
    let has = |needle: &str| {
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains(needle))
    };
    assert!(!has("c10"), "the burst closes once the turn moves on");

    let header = t
        .wrapped()
        .iter()
        .position(|line| line_text(line).contains("Ran 10 commands"))
        .expect("burst header") as u16;
    double_click(&mut t, 2, header);
    let has = |needle: &str| {
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains(needle))
    };
    assert!(has("c01"));
    assert!(has("c10"));
}

#[test]
fn turn_end_keeps_the_file_list_and_closes_the_preview() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(1, "file_edit", file_edit_input()));
    t.on_event(&tool_end(1, true, EDIT_SUCCESS));
    ready(&mut t, Rect::new(0, 0, 80, 24));
    let has = |t: &Transcript, needle: &str| {
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains(needle))
    };
    assert!(
        has(&t, "Edited src/main.rs"),
        "the running turn says what it edited"
    );
    assert!(has(&t, "- old"), "the latest edit previews automatically");

    t.on_event(&completed());
    assert_eq!(t.rows[0].headers.len(), 2, "the file list remains");

    assert!(!has(&t, "- old"));
    let item = item_row_of(&t, 0, "Edited src/main.rs");
    double_click(&mut t, 2, item);
    assert!(has(&t, "- old"), "the user opens it again");
}

/// A call that already reported a result keeps the row on its newest call: the
/// body shows one thing for the whole turn, not only while a call is in flight.
#[test]
fn a_settled_burst_shows_only_its_newest_call() {
    let mut t = Transcript::new();
    for i in 1..=10 {
        t.on_event(&tool_start(
            i as u64,
            "bash",
            serde_json::json!({ "command": format!("c{i:02}") }),
        ));
        t.on_event(&tool_end(i as u64, true, "ok"));
    }
    ready(&mut t, Rect::new(0, 0, 80, 24));

    assert_eq!(t.wrapped().len(), 2, "{:?}", t.wrapped());
    assert!(
        line_text(t.wrapped().last().unwrap()).contains("c10"),
        "the newest call is the one still on screen"
    );

    t.on_event(&completed());
    toggle_row(&mut t, 0);
    assert!(
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains("c01")),
        "the whole body renders once the turn is over"
    );
}

/// A failed call names the command that failed: the label leads, the reason
/// follows it.
#[test]
fn a_live_failed_call_shows_the_command_it_ran() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(
        1,
        "bash",
        serde_json::json!({ "command": "ls" }),
    ));
    t.on_event(&tool_end(1, false, "no such file"));
    ready(&mut t, Rect::new(0, 0, 80, 24));

    let has = |t: &Transcript, needle: &str| {
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains(needle))
    };
    assert!(has(&t, "ls"), "the call names itself: {:?}", t.wrapped());
    assert!(has(&t, "no such file"), "and says why it failed");
}

/// The marker of a live section opens it for good: the thought keeps the line
/// it is on while the turn runs, and shows its whole text once it ends.
#[test]
fn a_live_section_opens_for_good() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(
        1,
        "bash",
        serde_json::json!({ "command": "ls" }),
    ));
    t.on_event(&thinking("first\n"));
    ready(&mut t, Rect::new(0, 0, 80, 24));
    let has = |t: &Transcript, needle: &str| {
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains(needle))
    };
    assert!(
        has(&t, "first"),
        "the live row shows the line the thought is on"
    );

    let thought_row = wrapped_row_of(&t, THINKING_LABEL);
    double_click(&mut t, 2, thought_row);
    ready(&mut t, Rect::new(0, 0, 80, 24));
    assert!(has(&t, "first"), "the opened thought keeps its line");

    t.on_event(&thinking("second\n"));
    ready(&mut t, Rect::new(0, 0, 80, 24));
    assert!(
        has(&t, "second"),
        "the opened thought keeps what arrives after it"
    );

    t.on_event(&completed());
    ready(&mut t, Rect::new(0, 0, 80, 24));
    assert!(
        has(&t, "first"),
        "the turn is over: the thought shows its whole text"
    );
}

/// An opened section keeps its place while the turn runs: a call that lands
/// after it does not push it out of the row.
#[test]
fn an_opened_live_section_keeps_its_place_as_more_arrives() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(
        1,
        "bash",
        serde_json::json!({ "command": "ls" }),
    ));
    t.on_event(&thinking("first\nsecond\n"));
    ready(&mut t, Rect::new(0, 0, 80, 24));
    let has = |t: &Transcript, needle: &str| {
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains(needle))
    };

    let thought_row = wrapped_row_of(&t, THINKING_LABEL);
    double_click(&mut t, 2, thought_row);
    ready(&mut t, Rect::new(0, 0, 80, 24));
    assert!(has(&t, "second"), "the thought shows the line it is on");
    assert!(
        !has(&t, "first"),
        "an opened thought is never released in full"
    );

    t.on_event(&tool_start(
        2,
        "bash",
        serde_json::json!({ "command": "pwd" }),
    ));
    ready(&mut t, Rect::new(0, 0, 80, 24));
    assert!(
        has(&t, "second"),
        "the opened thought stays while the next call lands"
    );
    assert!(has(&t, "pwd"), "and the new call shows its own title");
}

/// The live row grows as the thought runs: the view keeps following the tail,
/// so the newest line stays on screen.
#[test]
fn a_live_row_keeps_following_the_tail_when_a_section_opens() {
    let mut t = Transcript::new();
    for i in 0..30 {
        t.push_row(LineKind::Text, &format!("line {i}"));
    }
    t.on_event(&thinking("first\n"));
    let area = Rect::new(0, 0, 80, 10);
    ready(&mut t, area);

    let open_row = |t: &mut Transcript| {
        let row = row_with(t, area, THINKING_LABEL);
        double_click(t, 2, row);
    };
    open_row(&mut t);
    open_row(&mut t);
    ready(&mut t, area);
    assert!(t.top.is_none(), "the view keeps following the tail");

    t.on_event(&thinking("second\n"));
    ready(&mut t, area);
    assert!(t.top.is_none(), "the view keeps following the tail");
    let newest = row_with(&mut t, area, "second");
    assert!(newest < area.height, "the newest line is on screen");
}

/// A section the user opened is theirs: the row stays open when the turn ends,
/// so the body they are reading does not vanish under them.
#[test]
fn an_opened_section_survives_the_end_of_the_turn() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(
        1,
        "bash",
        serde_json::json!({ "command": "ls" }),
    ));
    t.on_event(&thinking("first\n"));
    ready(&mut t, Rect::new(0, 0, 80, 24));
    let has = |t: &Transcript, needle: &str| {
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains(needle))
    };

    let thought_row = wrapped_row_of(&t, THINKING_LABEL);
    double_click(&mut t, 2, thought_row);
    ready(&mut t, Rect::new(0, 0, 80, 24));

    t.on_event(&completed());
    ready(&mut t, Rect::new(0, 0, 80, 24));
    assert!(
        has(&t, "first"),
        "the thought the user opened stays when the turn ends"
    );
}

/// A preview can be pinned and then folded by the reader.
#[test]
fn a_live_diff_folds_and_opens_again() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(1, "file_edit", file_edit_input()));
    t.on_event(&tool_end(1, true, EDIT_SUCCESS));
    ready(&mut t, Rect::new(0, 0, 80, 24));
    let has = |t: &Transcript, needle: &str| {
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains(needle))
    };
    assert!(has(&t, "Edited src/main.rs"), "the live row names the file");
    assert!(has(&t, "- old"), "the latest edit previews automatically");

    let diff_row = item_row_of(&t, 0, "Edited src/main.rs");
    double_click(&mut t, 2, diff_row);
    ready(&mut t, Rect::new(0, 0, 80, 24));
    assert!(has(&t, "- old"), "the user opens the diff");

    double_click(&mut t, 2, diff_row);
    ready(&mut t, Rect::new(0, 0, 80, 24));
    assert!(!has(&t, "- old"), "the user folds it again");
}

#[test]
fn live_diff_burst_shows_all_titles_and_only_the_newest_preview() {
    let mut t = Transcript::new();
    for i in 1..=10 {
        t.on_event(&tool_start(
            i as u64,
            "file_edit",
            serde_json::json!({
                "path": format!("src/f{i:02}.rs"),
                "edit": [{ "old_string": "old", "new_string": "new" }]
            }),
        ));
        t.on_event(&tool_end(i as u64, true, EDIT_SUCCESS));
    }
    ready(&mut t, Rect::new(0, 0, 80, 40));
    let has = |t: &Transcript, needle: &str| {
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains(needle))
    };

    assert!(
        has(&t, "Edited src/f10.rs"),
        "the open row shows the newest edit"
    );
    assert_eq!(t.rows[0].headers.len(), 11);
    assert_eq!(
        t.wrapped()
            .iter()
            .filter(|line| line_text(line).contains("- old"))
            .count(),
        1
    );
    t.on_event(&completed());
    assert!(has(&t, "Edited src/f01.rs") && has(&t, "Edited src/f10.rs"));
    assert!(!has(&t, "- old"));
    t.push_prompt(LineKind::User, "next");
    assert!(has(&t, "Edited 10 files"));
    assert!(!has(&t, "Edited src/f10.rs"));
}

/// Columns an 80-wide body has under its 3-column prefix.
const WRAP_COLUMNS: usize = 77;

#[test]
fn a_live_body_is_one_row() {
    let mut t = Transcript::new();
    let long = "z".repeat(WRAP_COLUMNS * 2);
    t.on_event(&thinking(&format!("{long}\n")));
    ready(&mut t, Rect::new(0, 0, 80, 24));
    assert_eq!(
        t.wrapped().len(),
        2,
        "the row and the line it is on: {:?}",
        t.wrapped()
    );
    assert!(
        line_text(&t.wrapped()[1]).contains('…'),
        "a long line is clipped to one row: {:?}",
        t.wrapped()
    );

    toggle_row(&mut t, 0);
    assert_eq!(t.wrapped().len(), 1, "the user closes the row");

    t.on_event(&thinking_done(1_500));
    assert_eq!(t.wrapped().len(), 1, "a closed row stays closed");

    t.finish_response();
    toggle_row(&mut t, 0);
    assert!(
        t.wrapped().len() > 2,
        "the whole body renders once the turn stops streaming"
    );
}

fn todo_input() -> serde_json::Value {
    serde_json::json!({
        "todos": [{"id": "a", "content": "one", "status": "pending"}]
    })
}

fn file_edit_input() -> serde_json::Value {
    serde_json::json!({
        "path": "src/main.rs",
        "edit": [{ "old_string": "old", "new_string": "new" }]
    })
}

fn file_edit_input_at(path: &str) -> serde_json::Value {
    serde_json::json!({
        "path": path,
        "edit": [{ "old_string": "libold", "new_string": "libnew" }]
    })
}

fn file_write_input() -> serde_json::Value {
    serde_json::json!({
        "path": "out.txt",
        "content": "line one\nline two"
    })
}

fn item_titles(t: &Transcript, row: usize) -> Vec<String> {
    t.rows[row]
        .collapsible
        .as_ref()
        .expect("activity body")
        .sections()
        .iter()
        .filter_map(|section| match section {
            Section::Item { title, .. } => Some(title.clone()),
            Section::Text(_) => None,
        })
        .collect()
}

fn result_detail(t: &Transcript, row: usize) -> &super::collapsible::Collapsible {
    t.rows[row]
        .collapsible
        .as_ref()
        .expect("activity body")
        .sections()
        .iter()
        .find_map(|section| match section {
            Section::Item {
                kind: LineKind::ToolResult(_),
                detail,
                ..
            } => Some(detail),
            _ => None,
        })
        .expect("result detail")
}

/// Diff calls of a burst row as `(item title, item body)` pairs.
fn diff_items(t: &Transcript) -> Vec<(String, String)> {
    t.rows[0]
        .collapsible
        .as_ref()
        .expect("burst detail")
        .sections()
        .iter()
        .filter_map(|section| match section {
            Section::Item { title, detail, .. } => Some((title.clone(), detail.body())),
            Section::Text(_) => None,
        })
        .collect()
}

fn wrapped_row_of(t: &Transcript, needle: &str) -> u16 {
    t.wrapped()
        .iter()
        .position(|line| line_text(line).contains(needle))
        .map(|idx| u16::try_from(idx).expect("screen row"))
        .expect("wrapped line")
}

/// The screen row of a nested item, past the row's own header: an item title
/// repeats the file the row title names, so the first match is the header.
fn item_row_of(t: &Transcript, row: usize, needle: &str) -> u16 {
    let header = t.rows[row].headers[0].line;
    t.wrapped()
        .iter()
        .skip(header + 1)
        .position(|line| line_text(line).contains(needle))
        .map(|idx| u16::try_from(header + 1 + idx).expect("screen row"))
        .expect("wrapped line")
}

const EDIT_SUCCESS: &str = "edited src/main.rs: 1 edit(s), 3 bytes -> 3 bytes";
const EDIT_LANDED: &str = "- 2:old\n+ 2:new";
const EDIT_ERROR: &str = "old_string not found";

#[test]
fn a_landed_edit_diff_wears_its_sign_first() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(1, "file_edit", file_edit_input()));
    t.on_event(&finished(
        1,
        ToolResult::Success {
            output: EDIT_SUCCESS.into(),
        },
        Some(EDIT_LANDED),
    ));
    ready(&mut t, Rect::new(0, 0, 80, 10));
    let item = item_row_of(&t, 0, "Edited src/main.rs");
    double_click(&mut t, 2, item);

    let wrapped = t.wrapped();
    let removal = wrapped
        .iter()
        .find(|line| line_text(line).contains("old"))
        .expect("the removed line");
    let addition = wrapped
        .iter()
        .find(|line| line_text(line).contains("new"))
        .expect("the added line");
    assert_eq!(removal.spans[1].style.bg, Some(Color::LightRed));
    assert_eq!(addition.spans[1].style.bg, Some(Color::LightGreen));
}

#[test]
fn file_edit_aggregates_with_a_nested_diff() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(1, "file_edit", file_edit_input()));
    t.on_event(&tool_end(1, true, EDIT_SUCCESS));

    assert_eq!(kinds_of(&t), vec![LineKind::Changes]);
    assert_eq!(t.rows[0].text, "Edited 1 file  +1 -1");
    let burst = t.rows[0].collapsible.as_ref().expect("burst detail");
    assert!(burst.is_expanded(), "the edit shows while its turn runs");
    assert_eq!(burst.body(), "");
    assert_eq!(
        diff_items(&t),
        [(
            "Edited src/main.rs  +1 -1".to_string(),
            "- old\n+ new".to_string()
        )]
    );
    assert!(
        t.wrapped()
            .iter()
            .all(|line| !line_text(line).contains("replaced 1 occurrence"))
    );
}

#[test]
fn file_edit_with_broken_arguments_still_reads_as_an_edit() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(
        1,
        "file_edit",
        serde_json::json!({ "path": "src/main.rs" }),
    ));
    t.on_event(&tool_start(
        2,
        "file_edit",
        serde_json::json!({ "edit": [{ "old_string": "old", "new_string": "new" }] }),
    ));
    t.on_event(&tool_end(1, false, EDIT_ERROR));
    t.on_event(&tool_end(2, false, EDIT_ERROR));

    assert_eq!(t.rows[0].text, "2 failed");
    assert_eq!(
        t.rows[0].collapsible.as_ref().expect("burst detail").body(),
        format!("Edited src/main.rs\n{EDIT_ERROR}")
    );
    assert_eq!(
        diff_items(&t),
        [("Edited".to_string(), format!("- old\n+ new\n{EDIT_ERROR}"))]
    );
}

#[test]
fn file_write_aggregates_with_a_nested_diff() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(2, "file_write", file_write_input()));
    t.on_event(&tool_end(2, true, "wrote 17 bytes to out.txt"));

    assert_eq!(kinds_of(&t), vec![LineKind::Changes]);
    assert_eq!(t.rows[0].text, "Wrote 1 file  +2 -0");
    assert_eq!(
        diff_items(&t),
        [(
            "Wrote out.txt  +2 -0".to_string(),
            "+ line one\n+ line two".to_string()
        )]
    );
}

#[test]
fn a_command_after_an_edit_gets_its_own_activity() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(1, "file_edit", file_edit_input()));
    t.on_event(&tool_start(
        2,
        "bash",
        serde_json::json!({ "command": "cargo test" }),
    ));
    t.on_event(&tool_end(1, true, EDIT_SUCCESS));
    t.on_event(&tool_end(2, true, "ok"));

    assert_eq!(t.rows[0].text, "Edited 1 file  +1 -1");
    assert_eq!(
        diff_items(&t),
        [(
            "Edited src/main.rs  +1 -1".to_string(),
            "- old\n+ new".to_string()
        )]
    );
    assert_eq!(
        t.rows[1].collapsible.as_ref().expect("burst detail").body(),
        "Ran cargo test"
    );
}

#[test]
fn failed_edit_counts_and_explains_itself() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(1, "file_edit", file_edit_input()));
    t.on_event(&tool_end(1, false, EDIT_ERROR));

    assert_eq!(kinds_of(&t), vec![LineKind::Changes]);
    assert_eq!(t.rows[0].text, "Changes · 1 failed");
    assert_eq!(
        diff_items(&t),
        [(
            "Edited src/main.rs · 1 failed".to_string(),
            format!("- old\n+ new\n{EDIT_ERROR}")
        )]
    );
}

#[test]
fn seed_file_edit_aggregates_with_a_nested_diff() {
    let mut t = Transcript::new();
    t.seed(&[
        Message::assistant(vec![ContentBlock::ToolUse(ToolUse::new(
            "e1",
            "file_edit",
            file_edit_input(),
        ))]),
        Message::tool_result("e1", EDIT_SUCCESS, false),
    ]);
    assert_eq!(kinds_of(&t), vec![LineKind::Changes]);
    assert_eq!(t.rows[0].text, "Edited 1 file  +1 -1");
    assert_eq!(
        diff_items(&t),
        [(
            "Edited src/main.rs  +1 -1".to_string(),
            "- old\n+ new".to_string()
        )]
    );
    assert!(!t.rows[0].collapsible.as_ref().unwrap().is_expanded());
}

#[test]
fn diff_double_click_toggles_burst_detail() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(1, "file_edit", file_edit_input()));
    t.on_event(&tool_end(1, true, EDIT_SUCCESS));
    t.on_event(&text_delta("done"));
    ready(&mut t, Rect::new(0, 0, 80, 10));
    let has = |t: &Transcript| {
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains("- old"))
    };
    assert!(has(&t), "preview persists while the answer streams");
    t.on_event(&completed());
    assert!(!has(&t));
    toggle_row(&mut t, 0);

    let row = wrapped_row_of(&t, "Edited 1 file");
    double_click(&mut t, 2, row);
    assert!(
        t.rows[0]
            .collapsible
            .as_ref()
            .expect("burst detail")
            .is_expanded()
    );
    assert!(
        !has(&t),
        "a reopened burst lists its diffs as titles, not their contents"
    );
    assert!(
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains("Edited src/main.rs"))
    );

    let row = item_row_of(&t, 0, "Edited src/main.rs");
    double_click(&mut t, 2, row);
    assert!(has(&t));

    let row = item_row_of(&t, 0, "Edited src/main.rs");
    double_click(&mut t, 2, row);
    assert!(!has(&t));
    assert!(
        t.rows[0]
            .collapsible
            .as_ref()
            .expect("burst detail")
            .is_expanded(),
        "the burst itself stays expanded"
    );
}

#[test]
fn nested_item_double_click_toggles_only_its_own_diff() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(1, "file_edit", file_edit_input()));
    t.on_event(&tool_start(
        2,
        "file_edit",
        file_edit_input_at("src/lib.rs"),
    ));
    t.on_event(&tool_end(1, true, EDIT_SUCCESS));
    t.on_event(&tool_end(2, true, EDIT_SUCCESS));
    t.on_event(&text_delta("done"));
    t.on_event(&completed());
    ready(&mut t, Rect::new(0, 0, 80, 12));
    let has = |needle: &str, t: &Transcript| {
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains(needle))
    };
    assert!(!has("- old", &t) && !has("- libold", &t));

    toggle_row(&mut t, 0);
    let row = wrapped_row_of(&t, "Edited 2 files");
    double_click(&mut t, 2, row);
    assert!(
        !has("- old", &t) && !has("- libold", &t),
        "items stay folded"
    );
    assert!(has("Edited src/main.rs", &t) && has("Edited src/lib.rs", &t));

    let row = item_row_of(&t, 0, "Edited src/main.rs");
    double_click(&mut t, 2, row);
    assert!(has("- old", &t), "the clicked item expands");
    assert!(!has("- libold", &t), "its sibling keeps its own state");
    assert!(
        t.rows[0]
            .collapsible
            .as_ref()
            .expect("burst detail")
            .is_expanded(),
        "the burst itself stays expanded"
    );

    let row = item_row_of(&t, 0, "Edited src/lib.rs");
    double_click(&mut t, 2, row);
    assert!(has("- old", &t) && has("- libold", &t));

    let row = wrapped_row_of(&t, "Edited 2 files");
    double_click(&mut t, 2, row);
    assert!(!has("- old", &t) && !has("- libold", &t), "the burst folds");
    assert_eq!(t.rows[0].headers.len(), 1, "the items are gone");
}

#[test]
fn nested_diff_lines_are_indented_past_their_item_title() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(1, "file_edit", file_edit_input()));
    t.on_event(&tool_end(1, true, EDIT_SUCCESS));
    ready(&mut t, Rect::new(0, 0, 80, 10));
    let item = item_row_of(&t, 0, "Edited src/main.rs");
    double_click(&mut t, 2, item);

    let wrapped = t.wrapped();
    let removed = wrapped
        .iter()
        .find(|line| line_text(line).contains("- old"))
        .expect("removed line");
    let added = wrapped
        .iter()
        .find(|line| line_text(line).contains("+ new"))
        .expect("added line");
    let item_indent = format!("{MESSAGE_INDENT}{}{LINE_INDENT}", LINE_INDENT);
    assert_eq!(removed.spans[0].content.as_ref(), item_indent);
    assert_eq!(added.spans[0].content.as_ref(), item_indent);
    assert_eq!(removed.spans[1].content.as_ref(), "- old");
    assert_eq!(added.spans[1].content.as_ref(), "+ new");
    assert_eq!(removed.spans[1].style.bg, Some(Color::LightRed));
    assert_eq!(added.spans[1].style.bg, Some(Color::LightGreen));
}

#[test]
fn todo_write_keeps_detail_and_result() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(10, "todo_write", todo_input()));
    t.on_event(&tool_end(10, true, "updated"));
    assert_eq!(kinds_of(&t), vec![LineKind::Activity]);
    assert_eq!(t.rows[0].text, TODO_SUMMARY);
    let result = result_detail(&t, 0);
    assert_eq!(result.body(), "updated");
    assert!(result.is_expanded());
}

#[test]
fn an_answer_row_ends_on_the_answer_the_user_picked() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(
        1,
        "answer",
        serde_json::json!({
            "question": "which database?",
            "options": [{ "label": "postgres" }, { "label": "sqlite" }]
        }),
    ));
    t.on_event(&finished(
        1,
        ToolResult::Success {
            output: "the user answered: postgres".into(),
        },
        Some("postgres"),
    ));

    assert_eq!(kinds_of(&t), vec![LineKind::Question, LineKind::Answer]);
    assert_eq!(row_texts(&t), vec!["which database?", "postgres"]);
    assert!(t.rewind_text().is_none());

    let mut restored = Transcript::new();
    restored.seed(&[
        Message::assistant(vec![ContentBlock::ToolUse(ToolUse::new(
            "c1",
            "answer",
            serde_json::json!({"question": "which database?"}),
        ))]),
        Message::tool_result("c1", "the user answered: postgres", false),
    ]);
    assert_eq!(kinds_of(&restored), kinds_of(&t));
    assert_eq!(row_texts(&restored), row_texts(&t));
}

#[test]
fn questions_in_one_history_message_keep_their_own_replies() {
    let mut t = Transcript::new();
    t.seed(&[
        Message::assistant(vec![
            ContentBlock::ToolUse(ToolUse::new(
                "a",
                "answer",
                serde_json::json!({"question": "First?"}),
            )),
            ContentBlock::ToolUse(ToolUse::new(
                "b",
                "answer",
                serde_json::json!({"question": "Second?"}),
            )),
        ]),
        Message::tool_result("a", "the user answered: one", false),
        Message::tool_result("b", "the user answered: two", false),
    ]);
    assert_eq!(row_texts(&t), vec!["First?", "one", "Second?", "two"]);
}

#[test]
fn an_edit_row_ends_on_the_lines_the_edit_moved() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(1, "file_edit", file_edit_input()));
    t.on_event(&finished(
        1,
        ToolResult::Success {
            output: EDIT_SUCCESS.into(),
        },
        Some(EDIT_LANDED),
    ));

    assert_eq!(
        diff_items(&t),
        vec![(
            "Edited src/main.rs  +1 -1".to_string(),
            EDIT_LANDED.to_string()
        )],
        "the row ends on where the edit landed, not on the diff it asked for"
    );
}

#[test]
fn a_running_tool_row_shimmers_and_settles_on_its_result() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(1, "todo_write", todo_input()));
    let area = Rect::new(0, 0, 60, 6);
    ready(&mut t, area);
    assert_shimmer_then_settles(&mut t, area, TODO_SUMMARY);
}

#[test]
fn a_running_tool_burst_shimmers_and_settles_on_its_result() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(
        1,
        "bash",
        serde_json::json!({ "command": "ls" }),
    ));
    let area = Rect::new(0, 0, 40, 6);
    ready(&mut t, area);
    assert_shimmer_then_settles(&mut t, area, BURST_SUMMARY);
}

#[test]
fn the_activity_title_waves_beside_a_live_thought() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(
        1,
        "bash",
        serde_json::json!({ "command": "ls" }),
    ));
    t.on_event(&thinking("planning"));
    let area = Rect::new(0, 0, 40, 6);
    ready(&mut t, area);
    let activity = t
        .rows
        .iter()
        .find(|row| row.kind == LineKind::Activity)
        .expect("the activity row");
    assert_eq!(activity.text, BURST_SUMMARY);

    let title_row = row_with(&mut t, area, BURST_SUMMARY);
    let title = row_shades(
        &mut t,
        area,
        title_row,
        BODY_COL..BODY_COL + BURST_SUMMARY.chars().count(),
    );
    assert!(
        title.iter().collect::<HashSet<_>>().len() > 1,
        "the activity title waves while a thought streams: {title:?}"
    );
    assert!(
        title.iter().any(|fg| matches!(fg, Some(Color::Rgb(..)))),
        "the wave paints a gradient: {title:?}"
    );

    let thought_row = row_with(&mut t, area, THINKING_LABEL);
    let indent = BODY_COL + LINE_INDENT.len();
    let thought = row_shades(
        &mut t,
        area,
        thought_row,
        indent..indent + THINKING_LABEL.chars().count(),
    );
    assert!(
        thought.iter().collect::<HashSet<_>>().len() > 1,
        "the live thought still waves beside it: {thought:?}"
    );
}

#[test]
fn todo_write_splits_tool_bursts() {
    let mut t = Transcript::new();
    t.on_event(&tool_start(
        1,
        "bash",
        serde_json::json!({ "command": "ls" }),
    ));
    t.on_event(&tool_end(1, true, "ok"));
    t.on_event(&tool_start(10, "todo_write", todo_input()));
    t.on_event(&tool_end(10, true, "updated"));
    t.on_event(&tool_start(
        2,
        "bash",
        serde_json::json!({ "command": "pwd" }),
    ));
    t.on_event(&tool_end(2, true, "ok"));
    assert_eq!(kinds_of(&t), vec![LineKind::Activity]);
    assert_eq!(t.rows[0].text, format!("Ran 2 commands, {TODO_SUMMARY}"));
    assert_eq!(
        t.rows[0].collapsible.as_ref().unwrap().body(),
        "Ran ls\nRan pwd"
    );
    assert_eq!(
        item_titles(&t, 0),
        vec![TODO_SUMMARY.to_string(), RESULT_LABEL.to_string()]
    );
}

#[test]
fn restored_tool_trajectory_matches_live_presentation() {
    let grep = serde_json::json!({
        "pattern": "ToolEvent",
        "path": "crates",
        "include": "*.rs"
    });
    let glob = serde_json::json!({ "pattern": "**/*.rs", "path": "crates" });

    let mut live = Transcript::new();
    live.on_event(&tool_start(1, "grep", grep.clone()));
    live.on_event(&tool_end(1, true, "event.rs:1:ToolEvent"));
    live.on_event(&tool_start(2, "glob", glob.clone()));
    live.on_event(&tool_end(2, true, "crates/oven-agent/src/agent.rs"));

    let mut restored = Transcript::new();
    restored.seed(&[
        Message::assistant(vec![
            ContentBlock::ToolUse(ToolUse::new("c1", "grep", grep)),
            ContentBlock::ToolUse(ToolUse::new("c2", "glob", glob)),
        ]),
        Message::tool_result("c1", "event.rs:1:ToolEvent", false),
        Message::tool_result("c2", "crates/oven-agent/src/agent.rs", false),
    ]);

    assert_eq!(kinds_of(&live), kinds_of(&restored));
    let live_rows: Vec<_> = live.rows.iter().map(|row| row.text.as_str()).collect();
    let restored_rows: Vec<_> = restored.rows.iter().map(|row| row.text.as_str()).collect();
    assert_eq!(live_rows, restored_rows);
    assert_eq!(live_rows, vec!["Searched 2 patterns"]);
    assert_eq!(
        live.rows[0]
            .collapsible
            .as_ref()
            .expect("burst detail")
            .body(),
        restored.rows[0]
            .collapsible
            .as_ref()
            .expect("burst detail")
            .body()
    );
}

#[test]
fn seed_todo_write_keeps_result() {
    let mut t = Transcript::new();
    t.seed(&[
        Message::assistant(vec![ContentBlock::ToolUse(ToolUse::new(
            "t1",
            "todo_write",
            todo_input(),
        ))]),
        Message::tool_result("t1", "updated", false),
    ]);
    assert_eq!(kinds_of(&t), vec![LineKind::Activity]);
    assert_eq!(t.rows[0].text, TODO_SUMMARY);
    let result = result_detail(&t, 0);
    assert_eq!(result.body(), "updated");
    assert!(!result.is_expanded());
}

#[test]
fn seed_failed_tool_counts_without_result() {
    let mut t = Transcript::new();
    t.seed(&[
        Message::assistant(vec![
            ContentBlock::ToolUse(ToolUse::new(
                "c1",
                "bash",
                serde_json::json!({ "command": "ls" }),
            )),
            ContentBlock::ToolUse(ToolUse::new(
                "c2",
                "bash",
                serde_json::json!({ "command": "pwd" }),
            )),
            ContentBlock::ToolUse(ToolUse::new(
                "c3",
                "file_read",
                serde_json::json!({ "path": "a" }),
            )),
        ]),
        Message::tool_result("c1", "ok", false),
        Message::tool_result("c2", "boom", true),
        Message::tool_result("c3", "hi", false),
    ]);
    assert_eq!(kinds_of(&t), vec![LineKind::Activity]);
    assert_eq!(t.rows[0].text, "Ran 1 command, Read 1 file, 1 failed");
}

#[test]
fn elapsed_renders_duration_text() {
    let mut t = Transcript::new();
    wide(&mut t);
    t.push_prompt(LineKind::User, "q");
    t.on_event(&text_delta("a"));
    t.on_event(&completed_in(1_500));
    let wrapped = t.wrapped();
    let last = wrapped.last().expect("wrapped elapsed");
    let text: String = last.spans.iter().map(|s| s.content.as_ref()).collect();
    assert!(text.contains(ELAPSED_1_5S), "{text:?}");
    assert_eq!(last.spans[1].style.fg, theme::dim().fg);
}

#[test]
fn textless_separator_is_a_blank_line() {
    let mut t = Transcript::new();
    wide(&mut t);
    t.push_row(LineKind::System, "context compacted");
    t.push_row(LineKind::Separator, "");
    let wrapped = t.wrapped();
    let last = wrapped.last().expect("wrapped separator");
    assert_eq!(line_text(last), "");
    assert_eq!(
        t.wrapped().len(),
        3,
        "the separator adds its own break after the shared one"
    );
}

#[test]
fn seed_separates_complete_turns_not_tool_followup() {
    let mut t = Transcript::new();
    t.seed(&[
        Message::user_text("one"),
        Message::assistant(vec![ContentBlock::Text {
            text: "first".into(),
        }]),
        Message::user_text("two"),
        Message::assistant(vec![
            ContentBlock::Text {
                text: "checking".into(),
            },
            ContentBlock::ToolUse(ToolUse::new(
                "c1",
                "bash".to_string(),
                serde_json::json!({ "command": "ls" }),
            )),
        ]),
        Message::tool_result("c1", "out", false),
        Message::assistant(vec![ContentBlock::Text {
            text: "second".into(),
        }]),
    ]);
    assert_eq!(
        kinds_of(&t),
        vec![
            LineKind::User,
            LineKind::Text,
            LineKind::Separator,
            LineKind::User,
            LineKind::Text,
            LineKind::Activity,
            LineKind::Text,
            LineKind::Separator,
        ]
    );
}

#[test]
fn seed_timed_shows_turn_elapsed_from_timestamps() {
    let mut t = Transcript::new();
    t.seed_timed(&[
        (Arc::new(Message::user_text("one")), 1_000, None),
        (
            Arc::new(Message::assistant(vec![ContentBlock::Text {
                text: "first".into(),
            }])),
            2_500,
            None,
        ),
        (Arc::new(Message::user_text("two")), 3_000, None),
        (
            Arc::new(Message::assistant(vec![ContentBlock::Text {
                text: "second".into(),
            }])),
            4_200,
            None,
        ),
    ]);
    let elapsed: Vec<&str> = t
        .rows
        .iter()
        .filter(|r| r.kind == LineKind::Separator)
        .map(|r| r.text.as_str())
        .collect();
    assert_eq!(elapsed, vec![ELAPSED_1_5S, ELAPSED_1_2S]);
}

#[test]
fn format_thought_units() {
    assert_eq!(format_thought(None), THOUGHT_LABEL);
    assert_eq!(format_thought(Some(0)), THOUGHT_0);
    assert_eq!(format_thought(Some(99)), THOUGHT_0);
    assert_eq!(format_thought(Some(1_500)), THOUGHT_1_5S);
    assert_eq!(format_thought(Some(61_000)), THOUGHT_1M_1S);
}

#[test]
fn format_elapsed_units() {
    assert_eq!(format_elapsed(0), ELAPSED_0);
    assert_eq!(format_elapsed(99), ELAPSED_0);
    assert_eq!(format_elapsed(100), ELAPSED_0_1S);
    assert_eq!(format_elapsed(342), ELAPSED_0_3S);
    assert_eq!(format_elapsed(999), ELAPSED_0_9S);
    assert_eq!(format_elapsed(1_000), ELAPSED_1S);
    assert_eq!(format_elapsed(1_500), ELAPSED_1_5S);
    assert_eq!(format_elapsed(60_000), ELAPSED_1M);
    assert_eq!(format_elapsed(61_000), ELAPSED_1M_1S);
}

#[test]
fn rewind_text_returns_most_recent_user_row() {
    let mut t = Transcript::new();
    t.push_prompt(LineKind::User, "first");
    t.push_row(LineKind::Text, "one");
    t.push_prompt(LineKind::User, "second");
    assert_eq!(t.rewind_text(), Some("second".into()));
}

#[test]
fn persisted_history_keeps_user_messages_in_the_transcript() {
    let mut t = Transcript::new();
    t.seed(&[
        Message::user_text("question one"),
        Message::assistant_text("answer one"),
    ]);
    assert_eq!(
        kinds_of(&t),
        vec![LineKind::User, LineKind::Text, LineKind::Separator]
    );
    assert_eq!(row_texts(&t), vec!["question one", "answer one", ""]);
}

#[test]
fn turn_prompt_precedes_its_response() {
    let mut t = Transcript::new();
    wide(&mut t);
    t.start_user_turn("first");
    t.on_event(&text_delta("answer one"));
    t.on_event(&completed());
    t.start_user_turn("second");
    t.on_event(&text_delta("answer two"));
    t.on_event(&completed());
    assert_eq!(
        kinds_of(&t),
        vec![
            LineKind::User,
            LineKind::Text,
            LineKind::Separator,
            LineKind::User,
            LineKind::Text,
            LineKind::Separator,
        ]
    );
    assert_eq!(
        row_texts(&t),
        vec!["first", "answer one", "", "second", "answer two", ""]
    );
}

#[test]
fn active_turn_projects_its_prompt_inside_the_transcript() {
    let mut t = Transcript::new();
    t.start_user_turn("question");
    t.on_event(&text_delta("answer"));
    let mut terminal = Terminal::new(TestBackend::new(40, 4)).unwrap();
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let row = |y| (0..40).map(|x| buffer[(x, y)].symbol()).collect::<String>();
    assert!(row(0).starts_with('╭'));
    assert!(row(1).contains("question"));
    assert!(t.has_sticky_prompt());

    t.on_event(&completed());
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let row = |y| (0..40).map(|x| buffer[(x, y)].symbol()).collect::<String>();
    assert!(row(1).contains("question"));
    assert!(t.has_sticky_prompt());
}

#[test]
fn scrolling_between_turns_swaps_the_pinned_prompt() {
    let mut t = Transcript::new();
    wide(&mut t);
    t.start_user_turn("first question");
    fill(&mut t, 12);
    t.start_user_turn("second question");
    fill(&mut t, 12);

    let mut terminal = Terminal::new(TestBackend::new(80, 10)).unwrap();
    let row = |terminal: &Terminal<TestBackend>, y| {
        let buffer = terminal.backend().buffer();
        (0..80).map(|x| buffer[(x, y)].symbol()).collect::<String>()
    };
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();
    assert!(row(&terminal, 1).contains("second question"));
    assert!(!row(&terminal, 1).contains("first question"));

    // Stay inside the second turn: its prompt remains the header.
    t.scroll_up(1);
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();
    assert!(row(&terminal, 1).contains("second question"));

    // Cross into the first turn: that prompt takes the header.
    t.scroll_up(30);
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();
    assert!(row(&terminal, 1).contains("first question"));
    assert!(!row(&terminal, 1).contains("second question"));
}

#[test]
fn wheel_up_while_thinking_is_shorter_than_the_viewport_sticks() {
    const WIDTH: u16 = 80;
    const HEIGHT: u16 = 24;
    let mut t = Transcript::new();
    wide(&mut t);
    t.start_user_turn("earlier question");
    fill(&mut t, 30);
    t.on_event(&completed());
    t.start_user_turn("current question");
    stream_thinking(&mut t, 3);

    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
    let row = |terminal: &Terminal<TestBackend>, y| {
        let buffer = terminal.backend().buffer();
        (0..WIDTH)
            .map(|x| buffer[(x, y)].symbol())
            .collect::<String>()
    };
    let paint = |t: &mut Transcript, terminal: &mut Terminal<TestBackend>| {
        terminal
            .draw(|f| t.draw(f, f.area(), &State::new()))
            .unwrap();
    };
    paint(&mut t, &mut terminal);
    assert!(row(&terminal, 1).contains("current question"));

    let thinking_row = (0..HEIGHT)
        .find(|y| row(&terminal, *y).contains(THINKING_LABEL))
        .expect("thinking header on screen");
    t.handle_mouse(
        mouse(MouseEventKind::ScrollUp, 4, thinking_row),
        &State::new(),
    );
    let scrolled = t.top;
    paint(&mut t, &mut terminal);

    assert_eq!(t.top, scrolled, "the redraw must keep the wheel step");
    assert!(t.top.is_some());
    assert!(
        row(&terminal, 1).contains("earlier question"),
        "scrolling off the short turn pins the turn above it: {:?}",
        row(&terminal, 1)
    );

    t.scroll_down(u16::MAX);
    paint(&mut t, &mut terminal);
    assert!(t.top.is_none(), "scrolling down returns to the tail");
    assert!(row(&terminal, 1).contains("current question"));
    assert!(
        (0..HEIGHT).any(|y| row(&terminal, y).contains(THINKING_LABEL)),
        "the thinking row is back on screen"
    );
}

#[test]
fn wheel_up_with_nothing_above_the_turn_keeps_following_the_tail() {
    const WIDTH: u16 = 80;
    const HEIGHT: u16 = 24;
    let mut t = Transcript::new();
    wide(&mut t);
    t.area.height = HEIGHT;
    t.start_user_turn("only question");
    stream_thinking(&mut t, 3);

    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
    let screen = |terminal: &Terminal<TestBackend>| -> Vec<String> {
        let buffer = terminal.backend().buffer();
        (0..HEIGHT)
            .map(|y| {
                (0..WIDTH)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect()
    };
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();
    let before = screen(&terminal);
    t.handle_mouse(mouse(MouseEventKind::ScrollUp, 4, 4), &State::new());
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();

    assert!(t.top.is_none(), "a no-op wheel must not freeze the tail");
    assert_eq!(screen(&terminal), before);

    t.on_event(&thinking("still going\n"));
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();
    assert!(t.top.is_none());
    assert!(
        screen(&terminal)
            .iter()
            .any(|row| row.contains(THINKING_LABEL)),
        "the header stays on screen"
    );
    assert!(
        screen(&terminal)
            .iter()
            .any(|row| row.contains("still going")),
        "the open row draws the newest thinking under it"
    );
}

#[test]
fn shell_turn_uses_shell_row_and_rewinds_with_bang_prefix() {
    let mut t = Transcript::new();
    wide(&mut t);
    t.start_shell_turn("ls -la");
    assert_eq!(kinds_of(&t), vec![LineKind::Shell]);
    assert_eq!(t.rewind_text(), Some("! ls -la".into()));
}

#[test]
fn rewind_uses_the_latest_user_or_shell_row() {
    let mut t = Transcript::new();
    wide(&mut t);
    t.push_prompt(LineKind::User, "first");
    t.start_shell_turn("pwd");
    t.push_row(LineKind::Text, "/tmp");
    assert_eq!(t.rewind_text(), Some("! pwd".into()));
    t.push_prompt(LineKind::User, "second");
    assert_eq!(t.rewind_text(), Some("second".into()));
}

#[test]
fn finish_response_settles_thinking_and_stream() {
    let mut t = Transcript::new();
    wide(&mut t);
    t.on_event(&thinking("secret plan"));
    t.on_event(&text_delta("half an answer"));
    t.finish_response();
    assert!(t.wrapped_stream.is_empty());
    assert_eq!(t.rows[0].text, THOUGHT_LABEL);
    assert_eq!(t.rows.last().unwrap().kind, LineKind::Text);
}

#[test]
fn finish_response_matches_a_completed_turn() {
    let mut completed_turn = Transcript::new();
    completed_turn.on_event(&thinking("secret plan"));
    completed_turn.on_event(&text_delta("half an answer"));
    completed_turn.on_event(&completed());
    let mut closed = Transcript::new();
    closed.on_event(&thinking("secret plan"));
    closed.on_event(&text_delta("half an answer"));
    closed.finish_response();
    let answers = |rows: &[Row]| {
        rows.iter()
            .filter(|row| row.kind != LineKind::Separator)
            .map(|row| (row.kind, row.text.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(answers(&completed_turn.rows), answers(&closed.rows));
}

#[test]
fn replace_from_rebuilds_rows() {
    let mut t = Transcript::new();
    t.push_prompt(LineKind::User, "old");
    t.replace_from(&[Message::user_text("resumed")]);
    assert_eq!(t.rows[0].text, "resumed");
    assert_eq!(t.rows.len(), 1);
}

#[test]
fn page_keys_scroll_by_viewport() {
    use crossterm::event::KeyModifiers;

    let mut t = Transcript::new();
    wide(&mut t);
    t.area.height = 5;
    fill(&mut t, 20);
    let bottom = t.total_lines().saturating_sub(5);
    let page = KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE);
    t.handle_key(page, &State::new());
    assert_eq!(t.top, Some(bottom.saturating_sub(5)));
    t.handle_key(
        KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE),
        &State::new(),
    );
    assert!(t.top.is_none());
}

fn ready(t: &mut Transcript, area: Rect) {
    t.area = area;
    t.rewrap_all();
}

/// Foreground colors drawn in `cols` of one screen row.
fn row_shades(t: &mut Transcript, area: Rect, row: u16, cols: Range<usize>) -> Vec<Option<Color>> {
    let mut terminal = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
    terminal.draw(|f| t.draw(f, area, &State::new())).unwrap();
    let buf = terminal.backend().buffer();
    cols.map(|x| buf[(x as u16, row)].style().fg).collect()
}

/// The screen row that holds `text`, in the transcript as drawn.
fn row_with(t: &mut Transcript, area: Rect, text: &str) -> u16 {
    let mut terminal = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
    terminal.draw(|f| t.draw(f, area, &State::new())).unwrap();
    let buf = terminal.backend().buffer();
    (0..area.height)
        .find(|row| {
            (0..area.width)
                .map(|col| buf[(col, *row)].symbol())
                .collect::<String>()
                .contains(text)
        })
        .expect("the row is drawn")
}

/// A live row's cells wave through a gradient, then flatten once the call's
/// result lands.
fn assert_shimmer_then_settles(t: &mut Transcript, area: Rect, title: &str) {
    let cols = BODY_COL..BODY_COL + title.chars().count();
    let running = row_shades(t, area, 0, cols.clone());
    assert!(
        running.iter().collect::<HashSet<_>>().len() > 1,
        "an in-flight call waves across '{title}': {running:?}"
    );
    assert!(
        running.iter().any(|fg| matches!(fg, Some(Color::Rgb(..)))),
        "the wave paints a gradient: {running:?}"
    );

    t.on_event(&tool_end(1, true, "ok"));
    ready(t, area);
    let settled = row_shades(t, area, 0, cols);
    assert!(
        settled.iter().collect::<HashSet<_>>().len() == 1,
        "the finished row is one flat color: {settled:?}"
    );
}

fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: crossterm::event::KeyModifiers::NONE,
    }
}

fn line_text(line: &Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

fn toggle_row(t: &mut Transcript, row: usize) {
    let line = u16::try_from(t.rows[row].headers[0].line).expect("header line");
    double_click(t, 2, line);
}

fn double_click(t: &mut Transcript, column: u16, row: u16) {
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
        MouseEventKind::Down(MouseButton::Left),
    ] {
        assert!(matches!(
            t.handle_mouse(mouse(kind, column, row), &State::new()),
            KeyResult::Handled
        ));
    }
}

#[test]
fn slice_cols_by_display_width() {
    assert_eq!(slice_cols("hello", 1, 4), "ell");
    assert_eq!(slice_cols("hello", 3, 3), "");
    assert_eq!(slice_cols("你好", 0, 2), "你");
    assert_eq!(slice_cols("你好", 2, 4), "好");
    assert_eq!(slice_cols("你好", 1, 2), "你");
    assert_eq!(slice_cols("你好", 1, 3), "你好");
    assert_eq!(slice_cols("한글", 1, 2), "한");
    assert_eq!(slice_cols("한글", 1, 3), "한글");
    assert_eq!(slice_cols("こんにちは", 1, 3), "こん");
}

#[test]
fn extract_skips_gutter() {
    let line = format_lines(LineKind::Text, "hello").pop().unwrap();
    assert_eq!(extract_line_range(&line, 0, 8), "hello");
    assert_eq!(extract_line_range(&line, 3, 8), "hello");
    assert_eq!(extract_line_range(&line, 3, 6), "hel");
    assert_eq!(extract_line_range(&line, 0, 3), "");
}

#[test]
fn mouse_drag_selects_body_without_gutter() {
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, "hello");
    ready(&mut t, Rect::new(0, 0, 80, 5));
    t.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 3, 0),
        &State::new(),
    );
    t.handle_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), 8, 0),
        &State::new(),
    );
    assert_eq!(t.selected_text().as_deref(), Some("hello"));
}

#[test]
fn user_prompt_is_framed_like_the_composer() {
    const PROMPT: &str = "hello";
    let mut t = Transcript::new();
    t.push_prompt(LineKind::User, PROMPT);
    ready(&mut t, Rect::new(0, 0, 20, 5));
    let text = |idx: usize| -> String {
        t.wrapped()[idx]
            .spans
            .iter()
            .map(|s| s.content.as_ref())
            .collect()
    };
    assert_eq!(t.wrapped().len(), 3);
    assert_eq!(text(0), format!("╭{}╮", "─".repeat(18)));
    assert_eq!(text(1), format!("│ › {PROMPT:<14} │"));
    assert_eq!(t.wrapped()[1].spans[1].style, theme::user());
    assert_eq!(text(2), format!("╰{}╯", "─".repeat(18)));
    assert_eq!(extract_line_range(&t.wrapped()[1], 0, 20), PROMPT);
}

#[test]
fn framed_prompt_wraps_inside_its_border() {
    let mut t = Transcript::new();
    t.push_prompt(LineKind::User, "abcdefgh");
    ready(&mut t, Rect::new(0, 0, 8, 5));
    let bodies: Vec<String> = t.wrapped()[1..t.wrapped().len() - 1]
        .iter()
        .map(|line| extract_line_range(line, 0, 8))
        .collect();
    assert_eq!(bodies, vec!["ab", "cd", "ef", "gh"]);
    assert!(t.wrapped().iter().all(|line| line_display_width(line) == 8));
}

#[test]
fn shell_command_is_framed_with_its_marker() {
    const COMMAND: &str = "ls";
    let mut t = Transcript::new();
    t.push_prompt(LineKind::Shell, COMMAND);
    ready(&mut t, Rect::new(0, 0, 20, 5));
    let body = &t.wrapped()[1];
    let text: String = body.spans.iter().map(|s| s.content.as_ref()).collect();
    assert_eq!(t.wrapped().len(), 3);
    assert_eq!(text, format!("│ $ {COMMAND:<14} │"));
    assert!(body.spans.iter().all(|s| s.style == theme::shell()));
    assert_eq!(extract_line_range(body, 0, 20), COMMAND);
}

#[test]
fn mouse_drag_reverse_selects_same_text() {
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, "hello");
    ready(&mut t, Rect::new(0, 0, 80, 5));
    t.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 8, 0),
        &State::new(),
    );
    t.handle_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), 3, 0),
        &State::new(),
    );
    assert_eq!(t.selected_text().as_deref(), Some("hello"));
}

#[test]
fn mouse_drag_selects_across_rows() {
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, "hello");
    t.push_row(LineKind::Text, "world");
    ready(&mut t, Rect::new(0, 0, 80, 5));
    t.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 3, 0),
        &State::new(),
    );
    t.handle_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), 8, 2),
        &State::new(),
    );
    assert_eq!(t.selected_text().as_deref(), Some("hello\n\nworld"));
}

#[test]
fn mouse_click_without_drag_is_empty() {
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, "hello");
    ready(&mut t, Rect::new(0, 0, 80, 5));
    t.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 3, 0),
        &State::new(),
    );
    assert_eq!(t.selected_text(), None);
    let up = t.handle_mouse(
        mouse(MouseEventKind::Up(MouseButton::Left), 3, 0),
        &State::new(),
    );
    assert!(matches!(up, KeyResult::Handled));
    assert!(t.select_anchor.is_none());
    assert!(!t.dragging);
}

#[test]
fn drag_survives_events_that_rewrap_the_transcript() {
    let mut t = Transcript::new();
    t.on_event(&text_delta("first answer"));
    t.on_event(&completed());
    t.on_event(&tool_start(1, "todo_write", todo_input()));
    t.on_event(&tool_end(1, true, "ok"));
    ready(&mut t, Rect::new(0, 0, 80, 10));

    t.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 3, 0),
        &State::new(),
    );
    t.handle_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), 12, 0),
        &State::new(),
    );
    let selected = t.selected_text();
    assert!(selected.is_some());

    t.on_event(&tool_start(2, "todo_write", todo_input()));
    t.on_event(&tool_end(2, true, "ok"));
    assert!(t.dragging);
    assert_eq!(t.selected_text(), selected);

    let up = t.handle_mouse(
        mouse(MouseEventKind::Up(MouseButton::Left), 12, 0),
        &State::new(),
    );
    assert!(matches!(up, KeyResult::Action(Action::Notify(text)) if text == "Copied!"));
}

#[test]
fn up_copies_when_drag_state_was_lost() {
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, "hello");
    ready(&mut t, Rect::new(0, 0, 80, 5));
    t.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 3, 0),
        &State::new(),
    );
    t.handle_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), 8, 0),
        &State::new(),
    );
    t.dragging = false;
    let up = t.handle_mouse(
        mouse(MouseEventKind::Up(MouseButton::Left), 8, 0),
        &State::new(),
    );
    assert!(matches!(up, KeyResult::Action(Action::Notify(text)) if text == "Copied!"));
}

#[test]
fn mouse_up_after_selection_emits_copied_reply() {
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, "hello");
    ready(&mut t, Rect::new(0, 0, 80, 5));
    t.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 3, 0),
        &State::new(),
    );
    t.handle_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), 8, 0),
        &State::new(),
    );
    let up = t.handle_mouse(
        mouse(MouseEventKind::Up(MouseButton::Left), 8, 0),
        &State::new(),
    );
    assert!(matches!(up, KeyResult::Action(Action::Notify(text)) if text == "Copied!"));
    assert_eq!(t.selected_text().as_deref(), Some("hello"));
}

#[test]
fn selection_maps_coordinates_below_an_offset_transcript_area() {
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, "hello world");
    // The transcript may begin below another top-level region; a drag inside
    // it must still select the row it shows.
    ready(&mut t, Rect::new(0, 1, 80, 5));
    t.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 3, 1),
        &State::new(),
    );
    t.handle_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), 8, 1),
        &State::new(),
    );
    assert_eq!(t.selected_text().as_deref(), Some("hello"));
}

#[test]
fn scroll_outside_the_transcript_does_not_scroll_it() {
    let mut t = Transcript::new();
    ready(&mut t, Rect::new(0, 1, 80, 3));
    fill(&mut t, 20);
    t.scroll_up(5);
    let top = t.top;

    for kind in [MouseEventKind::ScrollUp, MouseEventKind::ScrollDown] {
        assert!(matches!(
            t.handle_mouse(mouse(kind, 3, 0), &State::new()),
            KeyResult::Ignored
        ));
    }
    assert_eq!(t.top, top);
}

#[test]
fn drag_released_above_the_transcript_still_copies() {
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, "hello world");
    ready(&mut t, Rect::new(0, 1, 80, 5));
    t.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 3, 1),
        &State::new(),
    );
    t.handle_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), 8, 1),
        &State::new(),
    );
    // The pointer leaves the transcript into another region above it.
    let up = t.handle_mouse(
        mouse(MouseEventKind::Up(MouseButton::Left), 8, 0),
        &State::new(),
    );
    assert!(matches!(up, KeyResult::Action(Action::Notify(text)) if text == "Copied!"));
    assert!(!t.dragging);
}

#[test]
fn collapsible_header_in_an_offset_transcript_toggles() {
    const THINKING: &str = "inspect the implementation";

    let mut t = Transcript::new();
    t.on_event(&thinking(THINKING));
    t.on_event(&completed());
    ready(&mut t, Rect::new(0, 1, 80, 8));

    assert!(
        !t.rows[0]
            .collapsible
            .as_ref()
            .expect("thinking detail")
            .is_expanded()
    );

    double_click(&mut t, 2, 1);

    assert!(
        t.rows[0]
            .collapsible
            .as_ref()
            .expect("thinking detail")
            .is_expanded()
    );
    assert!(
        t.wrapped()
            .iter()
            .any(|line| line.spans.iter().any(|s| s.content.contains(THINKING)))
    );
}

#[test]
fn mouse_selects_wide_chars() {
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, "你好");
    ready(&mut t, Rect::new(0, 0, 80, 5));
    t.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 2, 0),
        &State::new(),
    );
    t.handle_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), 4, 0),
        &State::new(),
    );
    assert_eq!(t.selected_text().as_deref(), Some("你"));
}

#[test]
fn mouse_selects_wide_chars_from_trailing_cell() {
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, "你好");
    ready(&mut t, Rect::new(0, 0, 80, 5));
    t.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 3, 0),
        &State::new(),
    );
    t.handle_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), 4, 0),
        &State::new(),
    );
    assert_eq!(t.selected_text().as_deref(), Some("你"));
}

#[test]
fn selecting_cjk_does_not_expand_drawn_line() {
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, "你好世界");
    ready(&mut t, Rect::new(0, 0, 20, 3));
    let mut terminal = Terminal::new(TestBackend::new(20, 3)).unwrap();
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();
    let glyphs = |row: String| {
        row.chars()
            .filter(|c| !c.is_whitespace() && *c != '∙')
            .collect::<String>()
    };
    let before = {
        let buf = terminal.backend().buffer();
        glyphs((0..20).map(|x| buf[(x, 0)].symbol().to_string()).collect())
    };
    t.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 3, 0),
        &State::new(),
    );
    t.handle_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), 8, 0),
        &State::new(),
    );
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();
    let after = {
        let buf = terminal.backend().buffer();
        glyphs((0..20).map(|x| buf[(x, 0)].symbol().to_string()).collect())
    };
    assert_eq!(after, before, "selection must not duplicate CJK glyphs");
    assert_eq!(after, "你好世界");
}

#[test]
fn mouse_selects_wrapped_lines() {
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, "abcdefgh");
    ready(&mut t, Rect::new(0, 0, 7, 5));
    let last = u16::try_from(t.wrapped().len() - 1).unwrap();
    t.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 3, 0),
        &State::new(),
    );
    t.handle_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), 7, last),
        &State::new(),
    );
    assert_eq!(t.selected_text().as_deref(), Some("abcdefgh"));
}

#[test]
fn mouse_down_outside_is_ignored() {
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, "hello");
    ready(&mut t, Rect::new(0, 0, 80, 5));
    let r = t.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 0, 20),
        &State::new(),
    );
    assert!(matches!(r, KeyResult::Ignored));
    assert!(t.select_anchor.is_none());
}

#[test]
fn mouse_drag_outside_extends_to_end() {
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, "hello");
    ready(&mut t, Rect::new(0, 0, 80, 5));
    t.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 2, 0),
        &State::new(),
    );
    let r = t.handle_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), 0, 20),
        &State::new(),
    );
    assert!(matches!(r, KeyResult::Handled));
    assert_eq!(t.selected_text().as_deref(), Some("hello"));
}

#[test]
fn highlight_line_marks_range() {
    let line = format_lines(LineKind::Text, "hello").pop().unwrap();
    let hi = highlight_line(&line, 3, 8);
    assert_eq!(hi.spans.len(), 2);
    assert_eq!(hi.spans[0].content.as_ref(), " ∙ ");
    assert_eq!(hi.spans[1].content.as_ref(), "hello");
    assert_eq!(hi.spans[1].style, theme::selection());
}

#[test]
fn highlight_wide_chars_are_not_duplicated() {
    let line = format_lines(LineKind::Text, "한글中文").pop().unwrap();
    let original = line_text(&line);
    let width = line_display_width(&line);
    for from in 0..width {
        for to in from + 1..=width {
            let hi = highlight_line(&line, from, to);
            assert_eq!(line_text(&hi), original, "from={from} to={to}");
            assert_eq!(line_display_width(&hi), width, "from={from} to={to}");
        }
    }
}

#[test]
fn highlight_mid_cjk_cell_keeps_whole_glyph() {
    let line = format_lines(LineKind::Text, "你好").pop().unwrap();
    let hi = highlight_line(&line, 3, 4);
    assert_eq!(line_text(&hi), line_text(&line));
    assert_eq!(hi.spans[1].content.as_ref(), "你");
    assert_eq!(hi.spans[1].style, theme::selection());
    assert_eq!(hi.spans[2].content.as_ref(), "好");
    assert_eq!(hi.spans[2].style, ratatui::style::Style::default());
}

#[test]
fn stream_text_caret_blinks() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let mut t = Transcript::new();
    t.push_stream(LineKind::Text, "hello");
    let mut state = State::new();
    let backend = TestBackend::new(20, 2);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| t.draw(f, f.area(), &state)).unwrap();
    let on: String = {
        let buf = terminal.backend().buffer();
        (0..20).map(|x| buf[(x, 0)].symbol().to_string()).collect()
    };
    assert!(on.contains("hello"), "{on:?}");
    assert!(on.contains("▊"), "caret on at frame 0: {on:?}");

    state.frame = 5;
    terminal.draw(|f| t.draw(f, f.area(), &state)).unwrap();
    let off: String = {
        let buf = terminal.backend().buffer();
        (0..20).map(|x| buf[(x, 0)].symbol().to_string()).collect()
    };
    assert!(off.contains("hello"), "{off:?}");
    assert!(!off.contains("▊"), "caret off at frame 5: {off:?}");
}

#[test]
fn scrolled_stream_does_not_draw_caret_on_history() {
    let mut t = Transcript::new();
    for i in 0..10 {
        t.push_row(LineKind::Text, &format!("line {i}"));
    }
    t.push_stream(LineKind::Text, "hello");
    let backend = TestBackend::new(20, 3);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();
    t.scroll_up(2);
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();

    let visible: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(
        !visible.contains("▊"),
        "history must not show stream caret: {visible:?}"
    );
}

#[test]
fn thinking_stream_does_not_draw_text_caret() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let mut t = Transcript::new();
    t.push_stream(LineKind::Thinking, THINKING_LABEL);
    let backend = TestBackend::new(20, 2);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();
    let row: String = {
        let buf = terminal.backend().buffer();
        (0..20).map(|x| buf[(x, 0)].symbol().to_string()).collect()
    };
    assert!(!row.contains("▊"), "{row:?}");
}

#[test]
fn draw_repaints_every_cell_after_shorter_cjk_line() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let mut t = Transcript::new();
    t.push_row(LineKind::Text, "你好世界你好世界");
    let backend = TestBackend::new(20, 3);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();

    let mut t = Transcript::new();
    t.push_row(LineKind::Text, "好");
    let frame = terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();
    let row: String = (0..20).map(|x| frame.buffer[(x, 0)].symbol()).collect();
    assert!(row.starts_with(" ∙ 好"), "{row:?}");
    assert!(
        row[row.find('好').unwrap() + '好'.len_utf8()..]
            .chars()
            .all(|c| c == ' '),
        "shorter CJK line must not leave previous glyphs: {row:?}"
    );
    // The cell after the wide glyph is forced to repaint, and so is the edge.
    // Every other cell is left to the diff, which skips what did not change.
    let forced: Vec<usize> = (0..20u16)
        .filter(|x| frame.buffer[(*x, 0)].diff_option == CellDiffOption::AlwaysUpdate)
        .map(|x| x as usize)
        .collect();
    assert!(
        forced.contains(&4),
        "wide glyph must repaint its trailing cell: {forced:?}"
    );
    assert!(forced.contains(&19), "the edge must repaint: {forced:?}");
    assert_eq!(
        forced.len(),
        2,
        "only the wide glyph and the edge: {forced:?}"
    );
}

#[test]
fn replace_from_clears_selection() {
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, "hello");
    ready(&mut t, Rect::new(0, 0, 80, 5));
    t.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 2, 0),
        &State::new(),
    );
    t.handle_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), 7, 0),
        &State::new(),
    );
    assert!(t.selected_text().is_some());
    t.replace_from(&[Message::user_text("resumed")]);
    assert!(t.select_anchor.is_none());
    assert!(!t.dragging);
}

#[test]
fn tail_lines_keeps_last_max() {
    let text = (0..150)
        .map(|i| format!("l{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let out = tail_lines(&text, MAX_SHELL_DISPLAY_LINES);
    assert!(out.starts_with("… 50 earlier lines"));
    assert!(out.contains("l50"));
    assert!(out.ends_with("l149"));
    assert!(!out.contains("l0\n"));
    assert_eq!(out.lines().count(), MAX_SHELL_DISPLAY_LINES + 1);
}

#[test]
fn seed_shell_envelope_renders_command_and_output() {
    let mut t = Transcript::new();
    let msg = LocalShell {
        command: "ls".into(),
        exit_code: Some(0),
        output: "a.rs\nb.rs".into(),
        error: None,
    }
    .to_string();
    t.seed(&[Message::user_text(msg)]);
    assert_eq!(t.rows[0].kind, LineKind::Shell);
    assert_eq!(t.rows[0].text, "ls");
    assert_eq!(t.rows[1].kind, LineKind::ShellResult(true));
    assert_eq!(t.rows[1].text, "a.rs\nb.rs");
    assert_eq!(
        kinds_of(&t),
        vec![LineKind::Shell, LineKind::ShellResult(true)]
    );
}

#[test]
fn a_shell_result_shows_its_colour_codes_as_colours() {
    let mut t = Transcript::new();
    t.push_shell_output("\x1b[31mred\x1b[0m plain", true);
    ready(&mut t, Rect::new(0, 0, 40, 5));
    let body = &t.wrapped()[0];
    let text: String = body.spans.iter().map(|s| s.content.as_ref()).collect();
    assert_eq!(text, "   red plain");
    assert_eq!(body.spans[1].style.fg, Some(Color::Red));
    assert!(body.spans.iter().all(|s| !s.content.contains('\x1b')));
}

#[test]
fn a_shell_result_without_colour_codes_stays_plain() {
    let mut t = Transcript::new();
    t.push_shell_output("a.rs", true);
    ready(&mut t, Rect::new(0, 0, 40, 5));
    let body = &t.wrapped()[0];
    let text: String = body.spans.iter().map(|s| s.content.as_ref()).collect();
    assert_eq!(text, "   a.rs");
    assert_eq!(body.spans[1].style, Style::default());
}

#[test]
fn seed_does_not_treat_bang_user_text_as_shell() {
    let mut t = Transcript::new();
    t.seed(&[Message::user_text("! ls")]);
    assert_eq!(t.rows[0].kind, LineKind::User);
    assert_eq!(t.rows[0].text, "! ls");
    assert_eq!(t.rows.len(), 1);
}

#[test]
fn seed_nonzero_exit_is_failed_result() {
    let mut t = Transcript::new();
    let msg = LocalShell {
        command: "false".into(),
        exit_code: Some(1),
        output: "[exit code: 1]".into(),
        error: None,
    }
    .to_string();
    t.seed(&[Message::user_text(msg)]);
    assert_eq!(t.rows[0].kind, LineKind::Shell);
    assert_eq!(t.rows[1].kind, LineKind::ShellResult(false));
    assert_eq!(t.rows[1].text, "[exit code: 1]");
}

#[test]
fn seed_shell_envelope_does_not_show_raw_xml() {
    let mut t = Transcript::new();
    let msg = LocalShell {
        command: "echo hi".into(),
        exit_code: Some(0),
        output: "hi".into(),
        error: None,
    }
    .to_string();
    t.seed(&[Message::user_text(msg)]);
    assert!(!t.rows.iter().any(|r| r.text.contains("<local-shell>")));
}

#[test]
fn shell_finished_event_appends_tailed_output() {
    let mut t = Transcript::new();
    t.push_prompt(LineKind::Shell, "ls");
    let output = (0..150)
        .map(|i| format!("l{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    t.on_event(&AppEvent::shell(ShellEvent::Finished {
        command: "ls".into(),
        output,
        exit_code: 0,
    }));
    assert_eq!(t.rows[0].kind, LineKind::Shell);
    assert_eq!(t.rows[1].kind, LineKind::ShellResult(true));
    assert!(t.rows[1].text.starts_with("… 50 earlier lines"));
    assert!(t.rows[1].text.ends_with("l149"));
}

#[test]
fn shell_failed_event_is_error_result() {
    let mut t = Transcript::new();
    t.push_prompt(LineKind::Shell, "sleep 60");
    t.on_event(&AppEvent::shell(ShellEvent::Failed {
        command: "sleep 60".into(),
        error: "cancelled".into(),
        output: String::new(),
    }));
    assert_eq!(t.rows[0].kind, LineKind::Shell);
    assert_eq!(t.rows[1].kind, LineKind::ShellResult(false));
    assert_eq!(t.rows[1].text, "cancelled");
}

#[test]
fn expanding_a_block_in_a_pinned_turn_keeps_its_screen_row() {
    const BODY: &str = "body one\nbody two\nbody three";

    let mut t = Transcript::new();
    t.start_user_turn("first question");
    fill(&mut t, 6);
    t.push_row(LineKind::Separator, "");
    t.start_user_turn("second question");
    t.push_row(LineKind::ToolResult(true), BODY);
    t.push_row(LineKind::Text, "the answer");

    let mut terminal = Terminal::new(TestBackend::new(80, 14)).unwrap();
    let rows = |terminal: &Terminal<TestBackend>| -> Vec<String> {
        let buffer = terminal.backend().buffer();
        (0..14)
            .map(|y| (0..80).map(|x| buffer[(x, y)].symbol()).collect::<String>())
            .collect()
    };
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();
    let before = rows(&terminal);
    assert!(before[1].contains("second question"));
    let clicked = before
        .iter()
        .position(|row| row.contains(RESULT_LABEL))
        .expect("result header on screen");

    double_click(&mut t, 2, u16::try_from(clicked).expect("screen row"));
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();
    let after = rows(&terminal);

    assert_eq!(after[1], before[1], "the pinned prompt stays on top");
    assert_eq!(
        after[clicked].find(RESULT_LABEL),
        before[clicked].find(RESULT_LABEL),
        "the clicked header stays on the row it was clicked on"
    );
    assert!(
        after[clicked + 1].contains("body one"),
        "the body grows below its header"
    );
    assert!(
        after.iter().any(|row| row.contains("the answer")),
        "the tail stays in view"
    );
}

/// A burst that ended on a failed call.
const FAILED_BURST: &str = "1 failed";

fn line_texts(lines: &[Line<'_>]) -> Vec<String> {
    lines.iter().map(line_text).collect()
}

/// Wrapped line of every marker of every row, in order: what a full rewrap
/// recomputes and a row rewrapped in place must agree on.
fn marker_lines(t: &Transcript) -> Vec<Vec<usize>> {
    t.rows
        .iter()
        .map(|row| row.headers.iter().map(|header| header.line).collect())
        .collect()
}

#[test]
fn a_tool_event_leaves_the_rows_above_the_burst_wrapped() {
    let mut t = Transcript::new();
    fill(&mut t, 6);
    t.on_event(&tool_start(
        1,
        "bash",
        serde_json::json!({ "command": "ls" }),
    ));
    ready(&mut t, Rect::new(0, 0, 80, 10));
    let header = t.rows.last().expect("burst row").headers[0].line;
    let above = line_texts(&t.wrapped()[..header]);

    t.on_event(&tool_end(1, false, "boom"));

    assert_eq!(
        line_texts(&t.wrapped()[..header]),
        above,
        "the rows above the burst keep their wrapped lines"
    );
    assert_eq!(t.rows.last().expect("burst row").text, FAILED_BURST);
}

#[test]
fn a_row_rewrapped_in_place_wraps_like_the_whole_transcript() {
    let mut t = Transcript::new();
    fill(&mut t, 4);
    t.on_event(&thinking("reasoning\n"));
    t.on_event(&tool_start(
        1,
        "bash",
        serde_json::json!({ "command": "ls" }),
    ));
    ready(&mut t, Rect::new(0, 0, 80, 24));

    let matches_a_full_rewrap = |t: &mut Transcript| {
        let incremental = (line_texts(&t.wrapped()), marker_lines(t));
        t.rewrap_all();
        assert_eq!(incremental, (line_texts(&t.wrapped()), marker_lines(t)));
    };

    t.on_event(&tool_end(1, false, "boom"));
    matches_a_full_rewrap(&mut t);

    t.on_event(&thinking("still reasoning\n"));
    matches_a_full_rewrap(&mut t);

    t.on_event(&thinking_done(1_500));
    matches_a_full_rewrap(&mut t);

    t.on_event(&tool_start(
        2,
        "file_read",
        serde_json::json!({ "path": "a" }),
    ));
    matches_a_full_rewrap(&mut t);

    t.push_row(LineKind::Text, "the answer");
    matches_a_full_rewrap(&mut t);
}

#[test]
fn a_streaming_body_keeps_one_row_without_a_full_rewrap() {
    let mut t = Transcript::new();
    let long = "z".repeat(WRAP_COLUMNS * 2);
    t.on_event(&thinking(&format!("{long}\n")));
    ready(&mut t, Rect::new(0, 0, 80, 24));
    assert_eq!(t.wrapped().len(), 2);

    t.on_event(&thinking("a delta arrives\n"));

    assert_eq!(t.wrapped().len(), 2, "{:?}", t.wrapped());
}

/// A burst retitled by a call that failed still shows only its newest call.
#[test]
fn a_retitled_burst_keeps_its_newest_call() {
    let mut t = Transcript::new();
    for i in 1..=10 {
        t.on_event(&tool_start(
            i as u64,
            "bash",
            serde_json::json!({ "command": format!("c{i:02}") }),
        ));
    }
    ready(&mut t, Rect::new(0, 0, 80, 24));

    t.on_event(&tool_end(1, false, "boom"));

    let has = |needle: &str| {
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains(needle))
    };
    assert!(
        has("c10"),
        "the newest call is the one on screen: {:?}",
        t.wrapped()
    );
    assert!(!has("c01"));
    assert!(!has("boom"), "the failed call is not the newest one");
}

#[test]
fn a_drag_survives_a_row_that_grows_under_it() {
    let mut t = Transcript::new();
    for i in 1..=3 {
        t.on_event(&tool_start(
            i,
            "bash",
            serde_json::json!({ "command": format!("c{i}") }),
        ));
    }
    t.push_row(LineKind::Text, "the answer");
    ready(&mut t, Rect::new(0, 0, 80, 24));

    let top = t.current_top();
    let header = t.rows[0].headers[0].line;
    let screen_row = u16::try_from(header - top).expect("screen row");
    double_click(&mut t, 2, screen_row);

    let answer = t
        .wrapped()
        .iter()
        .position(|line| line_text(line).contains("the answer"))
        .expect("the answer is on screen");
    let answer_row = u16::try_from(answer - top).expect("screen row");
    t.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 4, answer_row),
        &State::new(),
    );
    t.handle_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), 11, answer_row),
        &State::new(),
    );
    let selected = t.selected_text().expect("a selection");

    t.on_event(&tool_start(
        4,
        "bash",
        serde_json::json!({ "command": "c4" }),
    ));

    assert_eq!(
        t.selected_text().as_deref(),
        Some(selected.as_str()),
        "the drag keeps the same text once the burst above it grows"
    );
}

#[test]
fn scrolling_a_long_prompt_does_not_grow_its_frame() {
    const WIDTH: u16 = 40;
    const HEIGHT: u16 = 20;
    let mut t = Transcript::new();
    let prompt = (1..=12)
        .map(|i| format!("prompt {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    t.push_prompt(LineKind::User, "first");
    fill(&mut t, 8);
    t.push_prompt(LineKind::User, &prompt);
    t.push_row(LineKind::Text, "short answer");
    ready(&mut t, Rect::new(0, 0, WIDTH, HEIGHT));

    let wrapped = t.wrapped();
    let frame = prompt_frame(&wrapped, "prompt 1");
    assert_eq!(frame.len(), MAX_STICKY_PROMPT_ROWS);
    assert!(line_text(&frame[1]).contains("prompt 1"));
    assert!(
        line_text(frame.last().unwrap()).starts_with('╰'),
        "the capped frame keeps its bottom border"
    );
    assert!(
        frame
            .iter()
            .all(|line| !line_text(line).contains("prompt 7")),
        "lines past the cap are dropped, not wrapped into a taller box"
    );

    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
    let paint = |t: &mut Transcript, terminal: &mut Terminal<TestBackend>| {
        terminal
            .draw(|f| t.draw(f, f.area(), &State::new()))
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..HEIGHT)
            .map(|y| {
                (0..WIDTH)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
    };

    let pinned = paint(&mut t, &mut terminal);
    assert!(pinned.iter().any(|row| row.contains("prompt 1")));
    assert!(pinned.iter().all(|row| !row.contains("prompt 12")));

    t.scroll_up(1);
    let scrolled = paint(&mut t, &mut terminal);
    let frame = prompt_frame_text(&scrolled, "prompt 1");
    assert_eq!(
        frame.len(),
        MAX_STICKY_PROMPT_ROWS,
        "scrolling the prompt into the transcript must not grow the box: {frame:?}"
    );
    assert!(frame[0].starts_with('╭') && frame.last().unwrap().starts_with('╰'));
    assert!(scrolled.iter().all(|row| !row.contains("prompt 12")));
}

fn prompt_frame<'a>(lines: &'a [Line<'static>], marker: &str) -> &'a [Line<'static>] {
    let texts: Vec<String> = lines.iter().map(line_text).collect();
    let range = frame_range(&texts, marker);
    &lines[range]
}

fn prompt_frame_text<'a>(rows: &'a [String], marker: &str) -> &'a [String] {
    &rows[frame_range(rows, marker)]
}

fn frame_range(rows: &[String], marker: &str) -> Range<usize> {
    let body = rows
        .iter()
        .position(|row| row.contains(marker))
        .unwrap_or_else(|| panic!("{marker} is on screen: {rows:?}"));
    let start = (0..=body)
        .rev()
        .find(|idx| rows[*idx].starts_with('╭'))
        .unwrap_or_else(|| panic!("frame has a top border: {rows:?}"));
    let end = (body..rows.len())
        .find(|idx| rows[*idx].starts_with('╰'))
        .unwrap_or_else(|| panic!("frame has a bottom border: {rows:?}"));
    start..end + 1
}

#[test]
fn a_long_sticky_prompt_still_closes_its_frame() {
    const WIDTH: u16 = 40;
    const HEIGHT: u16 = 12;
    let mut t = Transcript::new();
    let prompt = (1..=12)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    t.push_prompt(LineKind::User, &prompt);
    t.push_row(LineKind::Text, "response");

    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let row = |y| {
        (0..WIDTH)
            .map(|x| buffer[(x, y)].symbol())
            .collect::<String>()
    };
    let bottom = u16::try_from(MAX_STICKY_PROMPT_ROWS - 1).unwrap();
    assert!(row(0).starts_with('╭'), "{:?}", row(0));
    assert!(row(1).contains("line 1"), "{:?}", row(1));
    assert!(
        row(bottom).starts_with('╰') && row(bottom).ends_with('╯'),
        "a prompt taller than the cap keeps its bottom border: {:?}",
        row(bottom)
    );
    assert!(
        row(bottom - 1).starts_with('│'),
        "the rows the cap drops are body lines: {:?}",
        row(bottom - 1)
    );
}

#[test]
fn selecting_a_sent_prompt_highlights_every_line() {
    const WIDTH: u16 = 40;
    const HEIGHT: u16 = 12;
    const PROMPT: &str = "alpha\nbeta";
    let mut t = Transcript::new();
    t.push_prompt(LineKind::User, PROMPT);
    t.push_row(LineKind::Text, "answer");

    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
    let paint = |t: &mut Transcript, terminal: &mut Terminal<TestBackend>| {
        terminal
            .draw(|f| t.draw(f, f.area(), &State::new()))
            .unwrap();
    };
    paint(&mut t, &mut terminal);

    t.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 4, 1),
        &State::new(),
    );
    t.handle_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), 8, 2),
        &State::new(),
    );
    assert_eq!(t.selected_text().as_deref(), Some(PROMPT));

    paint(&mut t, &mut terminal);
    let buf = terminal.backend().buffer();
    let reversed = |y: u16, text: &str| {
        let row: String = (0..WIDTH).map(|x| buf[(x, y)].symbol()).collect();
        let byte = row.find(text).expect(text);
        let start = row[..byte].width();
        (0..text.width()).all(|i| {
            buf[(u16::try_from(start + i).unwrap(), y)]
                .style()
                .add_modifier
                .contains(Modifier::REVERSED)
        })
    };
    assert!(reversed(1, "alpha"), "the first prompt line is highlighted");
    assert!(reversed(2, "beta"), "the next prompt line is highlighted");
    assert!(
        !buf[(0, 1)]
            .style()
            .add_modifier
            .contains(Modifier::REVERSED),
        "the frame border stays unselected"
    );
}

#[test]
fn wheel_scrolls_a_long_sent_prompt_inside_its_frame() {
    const WIDTH: u16 = 40;
    const HEIGHT: u16 = 24;
    let mut t = Transcript::new();
    wide(&mut t);
    t.push_prompt(LineKind::User, "earlier");
    fill(&mut t, 8);
    let prompt = (1..=12)
        .map(|i| format!("prompt {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    t.push_prompt(LineKind::User, &prompt);
    fill(&mut t, 30);

    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
    let screen = |terminal: &Terminal<TestBackend>| -> Vec<String> {
        let buffer = terminal.backend().buffer();
        (0..HEIGHT)
            .map(|y| {
                (0..WIDTH)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect()
    };
    let paint = |t: &mut Transcript, terminal: &mut Terminal<TestBackend>| {
        terminal
            .draw(|f| t.draw(f, f.area(), &State::new()))
            .unwrap();
    };
    paint(&mut t, &mut terminal);
    let pinned = screen(&terminal);
    assert!(pinned.iter().any(|row| row.contains("prompt 1")));
    assert!(pinned.iter().all(|row| !row.contains("prompt 12")));

    t.handle_mouse(mouse(MouseEventKind::ScrollUp, 4, 1), &State::new());
    assert!(
        t.top.is_some(),
        "a wheel at the top of the prompt scrolls the transcript"
    );
    t.scroll_down(u16::MAX);
    paint(&mut t, &mut terminal);
    assert!(t.top.is_none());

    t.scroll_up(1);
    paint(&mut t, &mut terminal);
    let anchored = t.top;
    assert!(anchored.is_some());
    assert!(screen(&terminal).iter().any(|row| row.contains("prompt 1")));

    let mut guard = 0;
    while !screen(&terminal)
        .iter()
        .any(|row| row.contains("prompt 12"))
    {
        t.handle_mouse(mouse(MouseEventKind::ScrollDown, 4, 1), &State::new());
        assert_eq!(t.top, anchored, "the prompt scrolls inside its frame");
        paint(&mut t, &mut terminal);
        guard += 1;
        assert!(guard < 20, "the prompt never revealed its last line");
    }
    let shown = screen(&terminal);
    let frame = prompt_frame_text(&shown, "prompt 12");
    assert_eq!(frame.len(), MAX_STICKY_PROMPT_ROWS);
    assert!(frame[0].starts_with('╭') && frame.last().unwrap().starts_with('╰'));

    let row = shown
        .iter()
        .position(|row| row.contains("prompt 12"))
        .expect("prompt 12 is on screen");
    let row = u16::try_from(row).unwrap();
    t.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 4, row),
        &State::new(),
    );
    t.handle_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), 13, row),
        &State::new(),
    );
    assert_eq!(t.selected_text().as_deref(), Some("prompt 12"));
    paint(&mut t, &mut terminal);
    let buf = terminal.backend().buffer();
    let text = "prompt 12";
    let line: String = (0..WIDTH).map(|x| buf[(x, row)].symbol()).collect();
    let byte = line.find(text).expect("prompt 12");
    let start = line[..byte].width();
    assert!(
        (0..text.width()).all(|i| {
            buf[(u16::try_from(start + i).unwrap(), row)]
                .style()
                .add_modifier
                .contains(Modifier::REVERSED)
        }),
        "a scrolled prompt line highlights while it is selected"
    );

    t.handle_mouse(mouse(MouseEventKind::ScrollDown, 4, 1), &State::new());
    assert_ne!(
        t.top, anchored,
        "past the last prompt line the wheel scrolls the transcript"
    );
}

const STREAMED_MARKDOWN: &str = "\
# Title

- **bold** item
  - nested item

```rust
fn main() {}
```

1. ordered

> quote

[docs](https://example.com)

| key | value |
| --- | --- |
| a | 0123456789abcdef |
| b | c |
";

fn stream_markdown(chunks: &[&str], width: u16) -> Transcript {
    let mut t = Transcript::new();
    t.area = Rect::new(0, 0, width, 40);
    for chunk in chunks {
        t.push_stream(LineKind::Text, chunk);
        t.rewrap_stream();
    }
    t
}

fn span_fingerprint(lines: &[Line<'_>]) -> Vec<Vec<(String, Style)>> {
    lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| (span.content.to_string(), span.style))
                .collect()
        })
        .collect()
}

#[test]
fn streamed_chunks_match_rendering_the_whole_message() {
    const WIDTH: u16 = 48;
    let whole = stream_markdown(&[STREAMED_MARKDOWN], WIDTH);
    let mut points = Vec::new();
    let fence = STREAMED_MARKDOWN.find("```").expect("fence");
    points.push(fence + 1);
    points.push(fence + 2);
    let stars = STREAMED_MARKDOWN.find("**").expect("emphasis");
    points.push(stars + 1);
    let bullet = STREAMED_MARKDOWN.find("- **").expect("bullet");
    points.push(bullet + 1);
    let ordered = STREAMED_MARKDOWN.find("1. ").expect("ordered");
    points.push(ordered + 1);
    for point in points {
        let streamed = stream_markdown(
            &[&STREAMED_MARKDOWN[..point], &STREAMED_MARKDOWN[point..]],
            WIDTH,
        );
        assert_eq!(
            span_fingerprint(&streamed.wrapped_stream),
            span_fingerprint(&whole.wrapped_stream),
            "split at byte {point}"
        );
    }
    let chars: Vec<String> = STREAMED_MARKDOWN.chars().map(|ch| ch.to_string()).collect();
    let refs: Vec<&str> = chars.iter().map(String::as_str).collect();
    let streamed = stream_markdown(&refs, WIDTH);
    assert_eq!(
        span_fingerprint(&streamed.wrapped_stream),
        span_fingerprint(&whole.wrapped_stream)
    );

    let mut sealed = streamed;
    sealed.finish_response();
    let mut once = whole;
    once.finish_response();
    assert_eq!(
        span_fingerprint(&sealed.wrapped()),
        span_fingerprint(&once.wrapped())
    );
    assert_eq!(sealed.rows[0].text, STREAMED_MARKDOWN.trim_matches('\n'));
}

#[test]
fn nested_markdown_keeps_source_indent_when_lines_wrap() {
    const SRC: &str = "\
- outer item wraps
  keeps going now
  - nested wraps
    inner text

    ```
    code line
    ```

  > quote wraps
";
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, SRC);
    const WIDTH: u16 = 16;
    ready(&mut t, Rect::new(0, 0, WIDTH, 40));
    // Gutter is 3 columns. Wrapped tails hang under the item text: the outer
    // bullet's text starts two columns in, the nested bullet's four in, and
    // the quote's text four in (`  │ `). Code keeps the four spaces it had
    // in the source.
    assert_eq!(
        line_texts(&t.wrapped()),
        [
            " ∙ • outer ite",
            "     m wraps",
            "     keeps goin",
            "     g now",
            "     • nested ",
            "       wraps",
            "       inner te",
            "       xt",
            "   ",
            "       ```",
            "       code lin",
            "       e",
            "       ```",
            "   ",
            "     │ quote w",
            "       raps",
        ]
    );
}

#[test]
fn copying_rendered_markdown_returns_the_source() {
    const SRC: &str = "\
# Title

- **bold** item
  - nested

```
code
```

> quote

See [docs](https://example.com).

| a | b |
| --- | --- |
| c | d |
";
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, SRC);
    ready(&mut t, Rect::new(0, 0, 80, 40));
    let shown = line_texts(&t.wrapped()).join("\n");
    assert!(shown.contains('•'), "{shown}");
    assert!(shown.contains('│'), "{shown}");
    assert!(!shown.contains("# Title"), "{shown}");
    let last = t.wrapped().len() - 1;
    select_rows(&mut t, 0, last);
    let copied = t.selected_text().expect("selection");
    assert_eq!(copied, SRC.trim_end_matches('\n'));
    assert!(!copied.contains('•'));
    assert!(!copied.contains('│'));
    assert!(copied.contains("# Title"));
    assert!(copied.contains("- **bold** item"));
    assert!(copied.contains("[docs](https://example.com)"));
    assert!(copied.contains("| a | b |"));
}

#[test]
fn selecting_inside_a_table_cell_does_not_copy_the_row() {
    const SRC: &str = "| left | right |\n| --- | --- |\n| L | R |\n";
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, SRC);
    ready(&mut t, Rect::new(0, 0, 40, 8));
    t.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 3, 0),
        &State::new(),
    );
    t.handle_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), 7, 0),
        &State::new(),
    );
    let copied = t.selected_text().expect("selection");
    assert!(copied.contains("left"), "{copied}");
    assert!(!copied.contains("right"), "{copied}");
}

#[test]
fn wrapped_table_stays_inside_its_columns_and_copies_the_source() {
    const SRC: &str = "| k | value |\n| --- | --- |\n| a | 0123456789abcdef |\n";
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, SRC);
    ready(&mut t, Rect::new(0, 0, 16, 12));
    let shown = line_texts(&t.wrapped());
    let head = shown
        .iter()
        .find(|line| line.contains("012345678"))
        .expect("wrapped head");
    let tail = shown
        .iter()
        .find(|line| line.contains("9abcdef"))
        .expect("wrapped tail");
    assert!(!head.contains("9abcdef"), "{shown:?}");
    assert!(!tail.contains("012345678"), "{shown:?}");
    assert_eq!(
        head.find("012345678"),
        tail.find("9abcdef"),
        "continuation stays in the value column: {shown:?}"
    );
    let last = t.wrapped().len() - 1;
    select_rows(&mut t, 0, last);
    assert_eq!(
        t.selected_text().as_deref(),
        Some(SRC.trim_end_matches('\n'))
    );
}

#[test]
fn an_escaped_pipe_stays_in_its_cell_and_shows_as_a_pipe() {
    const SRC: &str = "| k | v |\n| --- | --- |\n| 85 | `a\\|b` |\n";
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, SRC);
    ready(&mut t, Rect::new(0, 0, 40, 10));
    let shown = line_texts(&t.wrapped());
    let row = shown
        .iter()
        .find(|line| line.contains("a|b"))
        .expect("row with the escaped pipe");
    assert!(!row.contains('\\'), "the backslash is dropped: {shown:?}");
    assert_eq!(shown.len(), 3, "the row keeps its two cells: {shown:?}");
    let last = t.wrapped().len() - 1;
    select_rows(&mut t, 0, last);
    assert_eq!(
        t.selected_text().as_deref(),
        Some(SRC.trim_end_matches('\n'))
    );
}

#[test]
fn an_escaped_pipe_in_a_code_span_keeps_its_closure() {
    const SRC: &str = "| now | then |\n| --- | --- |\n| `.find(\\|(m, _)\\| m)` | `.find(\\|(m, _, _)\\| ...)` |\n";
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, SRC);
    ready(&mut t, Rect::new(0, 0, 60, 10));
    let shown = line_texts(&t.wrapped());
    let row = shown
        .iter()
        .find(|line| line.contains(".find(|(m, _)| m)"))
        .expect("row with the escaped pipes");
    assert!(row.contains(".find(|(m, _, _)| ...)"), "{shown:?}");
    assert_eq!(shown.len(), 3, "the row keeps its two cells: {shown:?}");
}

#[test]
fn a_cell_break_stays_in_the_column_and_copies_the_source() {
    const SRC: &str = "| k | hi |\n| --- | --- |\n| a | ab<br>cd |\n";
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, SRC);
    ready(&mut t, Rect::new(0, 0, 40, 10));
    let shown = line_texts(&t.wrapped());
    let head = shown
        .iter()
        .find(|line| line.contains("ab"))
        .expect("first cell line");
    let tail = shown
        .iter()
        .find(|line| line.contains("cd") && !line.contains("ab"))
        .expect("second cell line");
    assert_eq!(
        head.find("ab"),
        tail.find("cd"),
        "the break stays in the column: {shown:?}"
    );
    let last = t.wrapped().len() - 1;
    select_rows(&mut t, 0, last);
    assert_eq!(
        t.selected_text().as_deref(),
        Some(SRC.trim_end_matches('\n'))
    );
}

#[test]
fn copying_a_wrapped_markdown_line_omits_the_soft_break() {
    const SRC: &str = "**abcdef**";
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, SRC);
    ready(&mut t, Rect::new(0, 0, 7, 5));
    let shown = line_texts(&t.wrapped());
    assert!(shown.len() > 1, "{shown:?}");
    assert!(shown.iter().all(|line| !line.contains('*')), "{shown:?}");
    let last = t.wrapped().len() - 1;
    select_rows(&mut t, 0, last);
    assert_eq!(t.selected_text().as_deref(), Some(SRC));
}

#[test]
fn wrapped_markdown_leaves_the_last_column_empty() {
    const WIDTH: u16 = 40;
    let mut t = Transcript::new();
    t.push_row(
        LineKind::Text,
        "A paragraph long enough to wrap, with a list:\n\n- item that also wraps across the row\n> and a quote that wraps too\n\n“省略号……” repeats across the row.\n",
    );
    ready(&mut t, Rect::new(0, 0, WIDTH, 20));
    for line in &t.wrapped() {
        let w = line_terminal_width(line);
        assert!(
            w < usize::from(WIDTH),
            "line fills the last column ({w}): {}",
            line_text(line)
        );
    }
}

#[test]
fn stream_caret_stays_off_the_last_column() {
    const WIDTH: u16 = 20;
    let mut t = Transcript::new();
    t.push_stream(LineKind::Text, &format!("{}xy", "abcdefghij".repeat(8)));
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, 8)).unwrap();
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();
    let buf = terminal.backend().buffer();
    let mut saw_caret = false;
    for y in 0..8 {
        let row: String = (0..WIDTH).map(|x| buf[(x, y)].symbol()).collect();
        assert_eq!(
            buf[(WIDTH - 1, y)].symbol(),
            " ",
            "last column filled at row {y}: {row:?}"
        );
        if row.contains('▊') {
            saw_caret = true;
        }
    }
    assert!(saw_caret, "caret should stay visible on the tail");
}

const STREAM_PARAGRAPH: &str = "The on_power_changed is in haier_camera_manager.c (take_photo), and the user is asking me to think about its design given a problem: UVC handle only closes on full power-off. Let me read the relevant code.";

fn painted_rows(text: &str, width: u16, height: u16) -> Vec<String> {
    let mut t = Transcript::new();
    t.push_stream(LineKind::Text, text);
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|f| t.draw(f, f.area(), &State::new()))
        .unwrap();
    let buf = terminal.backend().buffer();
    (0..height)
        .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect())
        .collect()
}

fn caret_and_text_rows(rows: &[String]) -> (u16, u16) {
    let caret = STREAM_CARET.chars().next().expect("caret");
    let mut caret_y = None;
    let mut text_y = None;
    for (y, row) in rows.iter().enumerate() {
        let y = u16::try_from(y).unwrap_or(u16::MAX);
        if row.contains(caret) {
            caret_y = Some(y);
        }
        let without = row.replace(caret, " ");
        if without.chars().any(|ch| !ch.is_whitespace()) {
            text_y = Some(y);
        }
    }
    (
        text_y.expect("streamed paragraph"),
        caret_y.expect("stream caret"),
    )
}

#[test]
fn stream_caret_sits_on_the_last_glyph() {
    let rows = painted_rows(STREAM_PARAGRAPH, 80, 8);
    let (text, caret) = caret_and_text_rows(&rows);
    assert_eq!(
        text, caret,
        "caret leaves a gap under the paragraph: {rows:?}"
    );
    assert!(
        rows[usize::from(caret)].contains("code."),
        "caret is not on the last glyph: {rows:?}"
    );
}

#[test]
fn trailing_newlines_do_not_open_a_row_under_the_stream() {
    let rows = painted_rows(&format!("{STREAM_PARAGRAPH}\n\n"), 80, 8);
    let (text, caret) = caret_and_text_rows(&rows);
    assert_eq!(
        text, caret,
        "a trailing newline drops the caret onto a blank row: {rows:?}"
    );
}

#[test]
fn stream_caret_wraps_to_the_next_row_without_a_blank() {
    const WIDTH: u16 = 45;
    let rows = painted_rows(STREAM_PARAGRAPH, WIDTH, 8);
    let (text, caret) = caret_and_text_rows(&rows);
    assert_eq!(
        caret,
        text + 1,
        "a full line must put the caret on the next row, with no blank between: {rows:?}"
    );
    assert!(
        !rows[usize::from(text)].contains(STREAM_CARET),
        "caret shares a row that already ends at the wrap width: {rows:?}"
    );
}

#[test]
fn thinking_and_tool_output_stay_literal() {
    const RAW: &str = "keep **stars** and `ticks`";
    let mut t = Transcript::new();
    t.on_event(&thinking(RAW));
    t.push_row(LineKind::ToolResult(true), RAW);
    for row in &mut t.rows {
        if let Some(body) = row.collapsible.as_mut()
            && !body.is_expanded()
        {
            body.toggle();
        }
    }
    ready(&mut t, Rect::new(0, 0, 80, 20));
    let shown = line_texts(&t.wrapped()).join("\n");
    assert_eq!(shown.matches(RAW).count(), 2, "{shown}");
}

fn select_rows(t: &mut Transcript, from: usize, to: usize) {
    let end_col = t.area.width;
    let from = u16::try_from(from).unwrap_or(u16::MAX);
    let to = u16::try_from(to).unwrap_or(u16::MAX);
    t.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 0, from),
        &State::new(),
    );
    t.handle_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), end_col, to),
        &State::new(),
    );
}

#[test]
fn a_failed_turn_says_it_failed_and_how_long_it_ran() {
    const REASON: &str = "diagnostic in another language";
    let mut t = Transcript::new();
    t.start_user_turn("do the thing");
    t.on_event(&agent(AgentEvent::Turn(TurnEvent::Failed {
        error: AgentError::with_code(oven_errors::Code::ReplyEmpty, REASON),
        duration_ms: 1_547,
    })));
    wide(&mut t);

    assert_eq!(
        kinds_of(&t),
        vec![LineKind::User, LineKind::Error, LineKind::Failed]
    );
    assert_eq!(
        t.rows[1].text.as_str(),
        crate::errors::message(oven_errors::Code::ReplyEmpty)
    );
    let detail = t.rows[1].collapsible.as_ref().unwrap();
    assert!(!detail.is_expanded());
    assert_eq!(detail.body(), REASON);
    assert_eq!(t.rows[2].text.as_str(), FAILED_1_5S);
}

#[test]
fn structured_errors_keep_safe_details_and_hide_authentication_bodies() {
    use oven_errors::{Code, Report};
    let mut t = Transcript::new();
    t.on_event(&AppEvent::reported(Report::new(
        Code::SessionLocked,
        "opaque reason",
    )));
    assert_eq!(t.rows[0].text, crate::errors::message(Code::SessionLocked));
    assert_eq!(
        t.rows[0].collapsible.as_ref().unwrap().body(),
        "opaque reason"
    );
    t.on_event(&AppEvent::reported(Report::new(
        Code::CredentialRejected,
        "private-value",
    )));
    let auth = t
        .rows
        .iter()
        .find(|r| r.text == crate::errors::message(Code::CredentialRejected))
        .unwrap();
    assert!(auth.collapsible.is_none());
    for detail in [
        "session closing, reconnect",
        "request timeout",
        "unrecognized",
    ] {
        let mut t = Transcript::new();
        t.on_event(&AppEvent::reported(Report::new(
            Code::SessionLocked,
            detail,
        )));
        assert_eq!(t.rows[0].text, crate::errors::message(Code::SessionLocked));
    }
    let mut t = Transcript::new();
    t.on_event(&AppEvent::reported(Report::unclassified()));
    assert_eq!(t.rows[0].text, crate::errors::message(Code::RequestFailed));
    assert!(t.rows[0].collapsible.is_none());
    let mut t = Transcript::new();
    t.on_event(&AppEvent::new(AppEventKind::ImagesRejected {
        text: "draft".into(),
        images: vec![],
        report: Report::unclassified(),
    }));
    assert_eq!(
        t.rows[0].text,
        crate::errors::message(Code::AttachmentFailed)
    );
    assert!(t.rows[0].collapsible.is_none());
}

#[test]
fn a_failed_turn_ends_in_red() {
    let lines = format_lines(LineKind::Failed, FAILED_1_5S);
    assert_eq!(lines[0].spans[0].content.as_ref(), " ✗ ");
    assert_eq!(lines[0].spans[0].style, theme::fail_bold());
    assert_eq!(lines[0].spans[1].content.as_ref(), "Failed");
    assert_eq!(lines[0].spans[1].style, theme::fail_bold());
    assert_eq!(lines[0].spans[2].content.as_ref(), " after 1.5s");
    assert_eq!(lines[0].spans[2].style, theme::dim());
}

#[test]
fn an_error_row_is_red_all_the_way() {
    let lines = format_lines(LineKind::Error, "the model returned no answer");
    assert_eq!(lines[0].spans[0].style, theme::error());
    assert_eq!(
        lines[0].spans[1].content.as_ref(),
        "the model returned no answer"
    );
    assert_eq!(lines[0].spans[1].style, theme::error());
}

#[test]
fn a_wrapped_failure_wears_its_mark_once() {
    let mut t = Transcript::new();
    t.push_row(LineKind::Failed, FAILED_1_5S);
    ready(&mut t, Rect::new(0, 0, 12, 5));
    let rows: Vec<String> = t.wrapped().iter().map(line_text).collect();
    assert_eq!(rows, vec![" ✗ Failed af", "   ter 1.5s"]);
}

#[test]
fn a_cancelled_turn_says_it_was_cancelled_and_how_long_it_ran() {
    let mut t = Transcript::new();
    t.start_user_turn("do the thing");
    t.on_event(&cancelled_in(1_547));
    wide(&mut t);

    assert_eq!(kinds_of(&t), vec![LineKind::User, LineKind::Separator]);
    assert_eq!(t.rows[1].text.as_str(), CANCELLED_1_5S);
}

#[test]
fn a_turn_that_stopped_early_marks_the_partial_answer_as_cut_off() {
    let mut t = Transcript::new();
    t.start_user_turn("do the thing");
    t.on_event(&text_delta("half a sen"));
    t.on_event(&failed("the model returned no answer", 1_547));
    wide(&mut t);

    assert_eq!(
        t.rows[1].text.as_str(),
        "half a sen…",
        "an answer the turn did not finish is marked as cut off"
    );
}

#[test]
fn a_call_whose_arguments_do_not_fit_keeps_its_row_one_line_tall() {
    let mut t = Transcript::new();
    let command = format!("echo {}", "x".repeat(400));
    t.on_event(&tool_start(
        1,
        "bash",
        serde_json::json!({ "command": command }),
    ));
    wide(&mut t);

    let rows: Vec<String> = t.wrapped().iter().map(line_text).collect();
    assert_eq!(rows.len(), 2, "the header and the label: {rows:?}");
    assert!(rows[1].contains("Ran echo xxxx"), "{rows:?}");
    assert!(rows[1].ends_with('…'), "the label is cut: {rows:?}");
}

#[test]
fn the_whole_command_shows_once_the_turn_is_over() {
    let mut t = Transcript::new();
    let command = format!("echo {}", "x".repeat(400));
    t.on_event(&tool_start(
        1,
        "bash",
        serde_json::json!({ "command": command }),
    ));
    t.on_event(&completed());
    ready(&mut t, Rect::new(0, 0, 80, 24));
    toggle_row(&mut t, 0);

    let rows: Vec<String> = t.wrapped().iter().map(line_text).collect();
    assert!(
        rows.iter().any(|row| row.contains(&"x".repeat(40))),
        "the command shows in full: {rows:?}"
    );
}

#[test]
fn a_wait_the_user_felt_is_a_line_of_its_own() {
    let mut t = Transcript::new();
    t.on_event(&agent(AgentEvent::Turn(TurnEvent::ProviderRetried {
        retry: 1,
        waited_ms: 30_000,
        status: Some(429),
    })));

    let rows = row_texts(&t);
    assert!(
        rows.iter().any(|row| row.contains("provider retried")),
        "the wait is said out loud: {rows:?}"
    );
}

#[test]
fn a_wait_the_user_did_not_felt_is_not_a_line() {
    let mut t = Transcript::new();
    t.on_event(&agent(AgentEvent::Turn(TurnEvent::ProviderRetried {
        retry: 1,
        waited_ms: 200,
        status: Some(429),
    })));

    let rows = row_texts(&t);
    assert!(
        !rows.iter().any(|row| row.contains("provider retried")),
        "a wait that was short is not worth a line: {rows:?}"
    );
}

/// Run with cargo test -p oven-tui --lib --release bench_activity_stream -- --ignored --nocapture
#[test]
#[ignore = "manual timing of event handling and transcript layout"]
fn bench_activity_stream() {
    let landed = "- 42:let before = 1;\n+ 42:let after = 2;\n".repeat(100);
    for count in [10, 100, 500] {
        let events: Vec<_> = (1..=count)
            .flat_map(|id| {
                [
                    tool_start(id, "file_edit", file_edit_input()),
                    finished(
                        id,
                        ToolResult::Success {
                            output: EDIT_SUCCESS.into(),
                        },
                        Some(&landed),
                    ),
                ]
            })
            .collect();
        let mut samples = Vec::new();
        for _ in 0..7 {
            let mut t = Transcript::new();
            wide(&mut t);
            let start = std::time::Instant::now();
            for event in &events {
                t.on_event(event);
            }
            samples.push(start.elapsed());
            assert_eq!(t.rows[0].headers.len(), 2);
            assert_eq!(
                t.rows[0]
                    .collapsible
                    .as_mut()
                    .unwrap()
                    .item_mut(0)
                    .unwrap()
                    .sections()
                    .len(),
                count as usize
            );
        }
        samples.sort();
        eprintln!("{count} edits, median {:?}", samples[3]);
    }
}

#[test]
#[ignore = "manual timing of long diff layout"]
fn bench_activity_stream_long_diff() {
    let mut t = Transcript::new();
    ready(&mut t, Rect::new(0, 0, 80, 24));
    t.on_event(&tool_start(1, "file_edit", file_edit_input()));
    let line = format!("+ 1:{}", "a".repeat(100_000));
    t.on_event(&finished(
        1,
        ToolResult::Success {
            output: EDIT_SUCCESS.into(),
        },
        Some(&line),
    ));
    let item = item_row_of(&t, 0, "Edited src/main.rs");
    double_click(&mut t, 2, item);
    let mut samples = Vec::new();
    for _ in 0..7 {
        let start = std::time::Instant::now();
        t.rewrap_all();
        samples.push(start.elapsed());
        assert!(t.wrapped().len() > 1000);
    }
    samples.sort();
    eprintln!("100k diff line, median {:?}", samples[3]);
}

#[test]
fn wrapped_diff_title_opens_from_its_last_line_and_shows_the_start() {
    let mut t = Transcript::new();
    let area = Rect::new(0, 0, 24, 10);
    ready(&mut t, area);
    t.on_event(&tool_start(
        1,
        "file_edit",
        file_edit_input_at("src/long_directory_name/main.rs"),
    ));
    let patch = format!("- 8:first\n{}", "+ 8:more\n".repeat(40));
    t.on_event(&finished(
        1,
        ToolResult::Success {
            output: EDIT_SUCCESS.into(),
        },
        Some(&patch),
    ));
    t.top = Some(0);
    let header = &t.rows[0].headers[1];
    assert!(header.height > 1);
    let last = (header.line + header.height - 1) as u16;
    double_click(&mut t, 2, last);
    assert!(
        drawn_rows(&mut t, area.width, area.height)
            .iter()
            .any(|line| line.contains("- 8:first"))
    );
    double_click(&mut t, 2, last);
    assert!(
        !t.wrapped()
            .iter()
            .any(|line| line_text(line).contains("first"))
    );
}

#[test]
fn pinned_diff_receives_its_own_late_result_across_a_thought() {
    let mut t = Transcript::new();
    ready(&mut t, Rect::new(0, 0, 80, 24));
    t.on_event(&tool_start(1, "file_edit", file_edit_input()));
    let item = item_row_of(&t, 0, "Edited src/main.rs");
    double_click(&mut t, 2, item);
    t.on_event(&thinking("next step"));
    t.on_event(&tool_start(
        2,
        "file_edit",
        file_edit_input_at("src/lib.rs"),
    ));
    for (id, patch) in [(2, "+ 7:second"), (1, "+ 1:first")] {
        t.on_event(&finished(
            id,
            ToolResult::Success {
                output: EDIT_SUCCESS.into(),
            },
            Some(patch),
        ));
    }
    assert_eq!(
        diff_items(&t),
        [
            ("Edited src/main.rs  +1 -0".into(), "+ 1:first".into()),
            ("Edited src/lib.rs  +1 -0".into(), "+ 7:second".into()),
        ]
    );
    assert!(
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains("+ 1:first"))
    );
    assert!(
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains("+ 7:second"))
    );
}

#[test]
fn wrapped_landed_diff_aligns_chinese_code_and_keeps_its_color() {
    let mut t = Transcript::new();
    ready(&mut t, Rect::new(0, 0, 26, 20));
    t.on_event(&tool_start(1, "file_edit", file_edit_input()));
    let patch = "+ 123:这是一段很长的中文代码，应该完整保留";
    t.on_event(&finished(
        1,
        ToolResult::Success {
            output: EDIT_SUCCESS.into(),
        },
        Some(patch),
    ));
    let item = item_row_of(&t, 0, "Edited src/main.rs");
    double_click(&mut t, 2, item);
    let lines = &t.wrapped()[item as usize + t.rows[0].headers[1].height..];
    assert!(lines.len() > 1);
    let mut joined = String::new();
    for (i, line) in lines.iter().enumerate() {
        assert!(line_display_width(line) <= 26);
        assert_eq!(line.spans[1].style.bg, Some(Color::LightGreen));
        if i > 0 {
            assert_eq!(line.spans[0].width(), lines[0].spans[0].width() + 6);
        }
        joined.push_str(&line.spans[1].content);
    }
    assert_eq!(joined, patch);
}

fn pinned_edits(count: u64, pairs: usize) -> Transcript {
    let mut t = Transcript::new();
    ready(&mut t, Rect::new(0, 0, 80, 6000));
    let patch = "- 42:let before = 1;\n+ 42:let after = 2;\n".repeat(pairs);
    for id in 1..=count {
        t.on_event(&tool_start(
            id,
            "file_edit",
            file_edit_input_at(&format!("pin{id}.rs")),
        ));
        t.on_event(&finished(
            id,
            ToolResult::Success {
                output: EDIT_SUCCESS.into(),
            },
            Some(&patch),
        ));
        let y = t.rows[0].headers.last().unwrap().line as u16;
        double_click(&mut t, 2, y);
    }
    assert_eq!(t.wrapped().len(), 1 + count as usize * (1 + 2 * pairs));
    t
}

#[test]
#[ignore = "manual timing of streaming with two open diffs"]
fn bench_activity_stream_pinned() {
    let deltas = vec![thinking("继续检查 "); 100];
    let edits: Vec<_> = (3..103)
        .map(|id| tool_start(id, "file_edit", file_edit_input()))
        .collect();
    for (label, events) in [("thinking", deltas), ("tools", edits)] {
        let mut samples = Vec::new();
        for _ in 0..7 {
            let mut t = pinned_edits(2, 500);
            ready(&mut t, Rect::new(0, 0, 80, 24));
            let start = std::time::Instant::now();
            for event in &events {
                t.on_event(event);
            }
            samples.push(start.elapsed());
            assert_eq!(
                t.rows[0].headers.len(),
                if label == "thinking" { 3 } else { 4 }
            );
            assert!(t.wrapped().len() > 2003);
        }
        samples.sort();
        eprintln!("2 open diffs, 100 {label} events, median {:?}", samples[3]);
    }
}

fn assert_matches_full_layout(t: &mut Transcript) {
    let lines = t.wrapped();
    let headers: Vec<_> = t.rows.iter().map(|row| row.headers.clone()).collect();
    let selected = t.selected_text();
    t.rewrap_all();
    assert_eq!(lines, t.wrapped());
    for (before, row) in headers.iter().zip(&t.rows) {
        assert!(before == &row.headers, "header positions or sizes changed");
    }
    assert_eq!(selected, t.selected_text());
}

#[test]
fn pinned_prefix_matches_full_layout_across_resize_toggle_and_completion() {
    let mut t = pinned_edits(2, 3);
    for width in [80, 14, 32] {
        ready(&mut t, Rect::new(0, 0, width, 120));
        for event in [thinking("查看"), thinking(" next"), thinking_done(200)] {
            t.on_event(&event);
            assert_matches_full_layout(&mut t);
        }
        t.on_event(&tool_start(width as u64, "file_edit", file_edit_input()));
        assert_matches_full_layout(&mut t);
    }
    let item = t.rows[0].headers[2].line as u16;
    double_click(&mut t, 2, item);
    t.on_event(&thinking("after unpin"));
    assert_matches_full_layout(&mut t);
    // Open the entire timeline, including unpinned sections after the first diff.
    double_click(&mut t, 2, 0);
    double_click(&mut t, 2, 0);
    t.on_event(&tool_start(99, "file_edit", file_edit_input()));
    t.on_event(&thinking("tail"));
    assert_matches_full_layout(&mut t);
    t.on_event(&tool_end(14, false, EDIT_ERROR));
    t.on_event(&thinking(" after failure"));
    assert_matches_full_layout(&mut t);
    t.on_event(&completed());
    assert_matches_full_layout(&mut t);
}

#[test]
fn an_anchored_selection_in_a_pinned_diff_survives_tail_updates() {
    let mut t = pinned_edits(2, 20);
    ready(&mut t, Rect::new(0, 0, 80, 12));
    t.top = Some(8);
    drawn_rows(&mut t, 80, 12);
    let state = State::new();
    t.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), 5, 2), &state);
    t.handle_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), 20, 3),
        &state,
    );
    let before = t.selected_text().expect("selected diff lines");
    for event in [
        thinking("one"),
        thinking(" two"),
        tool_start(3, "file_edit", file_edit_input()),
    ] {
        t.on_event(&event);
        assert_eq!(t.selected_text().as_ref(), Some(&before));
        assert_eq!(t.top, Some(8));
    }
    assert_matches_full_layout(&mut t);
}

#[test]
fn file_preview_survives_thinking_commands_and_prose_until_turn_end() {
    let mut t = Transcript::new();
    wide(&mut t);
    for event in [
        tool_start(1, "file_edit", file_edit_input()),
        tool_end(1, true, EDIT_SUCCESS),
        thinking("verify"),
        tool_start(2, "bash", serde_json::json!({"command":"cargo check"})),
        tool_end(2, true, "ok"),
        text_delta("done"),
    ] {
        t.on_event(&event);
        assert!(
            t.wrapped()
                .iter()
                .any(|line| line_text(line).contains("+ new"))
        );
    }
    t.on_event(&completed());
    assert!(
        t.wrapped()
            .iter()
            .any(|line| line_text(line).contains("Edited src/main.rs  +1 -1"))
    );
    assert!(
        !t.wrapped()
            .iter()
            .any(|line| line_text(line).contains("+ new"))
    );
}

#[test]
fn repeated_edits_preserve_invocation_order_and_count_only_successes() {
    let mut t = Transcript::new();
    ready(&mut t, Rect::new(0, 0, 80, 30));
    for id in 1..=3 {
        t.on_event(&tool_start(
            id,
            "file_edit",
            file_edit_input_at("path with spaces.rs"),
        ));
    }
    for (id, patch) in [(3, "+ 20:third"), (1, "- 7:first\n+ 7:changed")] {
        t.on_event(&finished(
            id,
            ToolResult::Success {
                output: EDIT_SUCCESS.into(),
            },
            Some(patch),
        ));
    }
    t.on_event(&tool_end(2, false, EDIT_ERROR));
    assert_eq!(t.rows[0].text, "Edited 1 file · 2 edits  +2 -1 · 1 failed");
    assert_eq!(t.rows[0].headers.len(), 2);
    assert!(
        t.wrapped()
            .iter()
            .any(|l| line_text(l).contains("+ 20:third"))
    );
    assert!(
        !t.wrapped()
            .iter()
            .any(|l| line_text(l).contains("- 7:first"))
    );
    let file = item_row_of(&t, 0, "path with spaces.rs");
    double_click(&mut t, 2, file);
    assert_eq!(t.rows[0].headers.len(), 5);
    let first = item_row_of(&t, 0, "Edit 1 · L7");
    let failed = item_row_of(&t, 0, "Edit 2 · failed");
    let third = item_row_of(&t, 0, "Edit 3 · L20");
    assert!(first < failed && failed < third);
    double_click(&mut t, 2, failed);
    assert!(
        t.wrapped()
            .iter()
            .any(|l| line_text(l).contains(EDIT_ERROR))
    );
    t.on_event(&tool_start(4, "file_edit", file_edit_input_at("other.rs")));
    t.on_event(&tool_end(4, true, EDIT_SUCCESS));
    assert_matches_full_layout(&mut t);
    t.on_event(&completed());
    t.push_prompt(LineKind::User, "next");
    assert!(
        t.wrapped()
            .iter()
            .any(|l| line_text(l).contains(EDIT_ERROR))
    );
}

#[test]
fn preview_is_bounded_by_visual_lines_and_end_resumes_following() {
    let mut t = Transcript::new();
    ready(&mut t, Rect::new(0, 0, 60, 15));
    t.on_event(&tool_start(
        1,
        "file_write",
        serde_json::json!({"path":"long.rs","content":"x".repeat(5000)}),
    ));
    t.on_event(&tool_end(1, true, "written"));
    assert_eq!(t.rows[0].headers[1].body_lines, 9);
    assert!(line_text(t.wrapped().last().unwrap()).contains("double-click"));
    double_click(&mut t, 2, 1);
    let before = drawn_rows(&mut t, 60, 15);
    assert!(before.last().unwrap().contains("End"));
    t.on_event(&thinking("progress"));
    assert_eq!(&drawn_rows(&mut t, 60, 15)[..14], &before[..14]);
    assert!(matches!(
        t.handle_key(
            KeyEvent::new(KeyCode::End, crossterm::event::KeyModifiers::NONE),
            &State::new()
        ),
        KeyResult::Handled
    ));
    assert!(t.top.is_none());
    assert!(
        drawn_rows(&mut t, 60, 15)
            .iter()
            .any(|line| line.contains("progress"))
    );
}

#[test]
fn reading_a_diff_tracks_the_same_line_when_work_above_it_folds() {
    let mut t = Transcript::new();
    let area = Rect::new(0, 0, 60, 18);
    ready(&mut t, area);
    t.on_event(&tool_start(1, "bash", serde_json::json!({"command":"ls"})));
    t.on_event(&tool_end(1, true, "ok"));
    let content: String = (0..100).map(|n| format!("line {n}\n")).collect();
    t.on_event(&tool_start(
        2,
        "file_write",
        serde_json::json!({"path":"output.txt", "content":content}),
    ));
    t.on_event(&tool_end(2, true, "ok"));
    let file = item_row_of(&t, 1, "Wrote output.txt");
    double_click(&mut t, 2, file);
    t.scroll_down(25);
    let first = drawn_rows(&mut t, area.width, area.height)[0].clone();
    assert!(first.contains("line "));
    t.on_event(&text_delta("done"));
    let rows = drawn_rows(&mut t, area.width, area.height);
    assert_eq!(rows[0], first);
    assert!(rows.last().unwrap().contains("End"));
    t.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 2, area.height - 1),
        &State::new(),
    );
    assert!(t.top.is_none());
    assert!(
        drawn_rows(&mut t, area.width, area.height)
            .iter()
            .any(|row| row.contains("done"))
    );
}

#[test]
#[ignore = "manual timing of session restore, repaint and scrolling"]
fn bench_transcript_history() {
    use std::time::Instant;
    for turns in [100, 1_000, 5_000] {
        let history: Vec<_> = (0..turns)
            .flat_map(|i| {
                [
                    (
                        Arc::new(Message::user_text(format!("Review change number {i}"))),
                        0,
                        None,
                    ),
                    (
                        Arc::new(Message::assistant_text("The change looks good.")),
                        0,
                        None,
                    ),
                ]
            })
            .collect();
        let mut restore = Vec::new();
        let mut frame = Vec::new();
        let mut scroll = Vec::new();
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        let state = State::new();
        for _ in 0..7 {
            let mut t = Transcript::new();
            let start = Instant::now();
            t.seed_timed(&history);
            restore.push(start.elapsed());
            terminal.draw(|f| t.draw(f, f.area(), &state)).unwrap();
            assert!(t.has_sticky_prompt());
            let start = Instant::now();
            for _ in 0..10 {
                terminal.draw(|f| t.draw(f, f.area(), &state)).unwrap();
            }
            frame.push(start.elapsed() / 10);
            let start = Instant::now();
            for _ in 0..10 {
                t.scroll_up(20);
                t.scroll_down(20);
                std::hint::black_box(t.top);
            }
            scroll.push(start.elapsed() / 10);
        }
        restore.sort();
        frame.sort();
        scroll.sort();
        eprintln!(
            "{turns} turns: seed {:?}, redraw {:?}, scroll pair {:?}",
            restore[3], frame[3], scroll[3]
        );
    }
}

#[test]
#[ignore = "manual timing of streaming Markdown layout after a long answer"]
fn bench_transcript_stream() {
    for lines in [20, 200, 2_000] {
        let prefix = "- **Change** in `src/main.rs` with 中文 text\n".repeat(lines);
        let mut samples = Vec::new();
        for _ in 0..7 {
            let mut t = stream_markdown(&[&prefix, "tail"], 80);
            let start = std::time::Instant::now();
            for _ in 0..10 {
                t.push_stream(LineKind::Text, " more");
                t.rewrap_stream();
                std::hint::black_box(&t.wrapped_stream);
            }
            samples.push(start.elapsed() / 10);
            assert_eq!(t.wrapped_stream.len(), lines + 1);
        }
        samples.sort();
        eprintln!("{lines} lines, tail update: {:?}", samples[3]);
    }
}

#[test]
#[ignore = "manual timing of one long unbroken Markdown line"]
fn bench_transcript_long_line() {
    for bytes in [4096, 32768, 65536] {
        let text = "abcdefgh".repeat(bytes / 8);
        let mut samples = Vec::new();
        for _ in 0..7 {
            let start = std::time::Instant::now();
            let t = stream_markdown(&[&text], 80);
            samples.push(start.elapsed());
            assert!(t.wrapped_stream.len() > bytes / 80);
        }
        samples.sort();
        eprintln!("{bytes} bytes, single line: {:?}", samples[3]);
    }
}

#[test]
fn streaming_reuses_settled_lines_across_blanks_and_resizes() {
    let mut t = Transcript::new();
    t.push_prompt(LineKind::User, "question");
    let mut body = String::new();
    for (width, chunk) in [
        (44, "## Heading\n\n- **bold** 中文\n- two\n"),
        (44, "   \n\n   "),
        (44, "text\n\n| a | b |\n"),
        (21, "| --- | --- |\n| left | right |\n"),
        (21, "\n```rust\nfn main() {}\n```\n"),
        (21, "end"),
        (70, " of reply"),
    ] {
        body.push_str(chunk);
        t.push_stream(LineKind::Text, chunk);
        if t.area.width != width {
            ready(&mut t, Rect::new(0, 0, width, 60));
        } else {
            t.rewrap_stream();
        }
        let mut fresh = Transcript::new();
        fresh.push_prompt(LineKind::User, "question");
        fresh.push_stream(LineKind::Text, &body);
        ready(&mut fresh, t.area);
        assert_eq!(
            span_fingerprint(&t.wrapped_stream),
            span_fingerprint(&fresh.wrapped_stream)
        );
    }
    let start = t.wrapped().len() + 1;
    let end = t.total_lines() - 1;
    select_rows(&mut t, start, end);
    assert_eq!(t.selected_text().as_deref(), Some(body.as_str()));
}

#[test]
fn review_hook_separates_intermediate_and_discarded_answers() {
    let mut t = Transcript::new();
    let step = |index, stop| {
        agent(AgentEvent::Turn(TurnEvent::StepFinished {
            index,
            stop,
            sources: vec![],
            provider_ms: 3,
        }))
    };
    t.on_event(&text_delta("committed"));
    t.on_event(&step(1, StepStop::ContinuationRequested));
    t.on_event(&text_delta("discarded"));
    t.on_event(&step(2, StepStop::CandidateDiscarded));
    t.on_event(&failed("stopped", 1));
    assert_eq!(t.rows[0].text, "committed");
    assert!(!t.rows.iter().any(|r| r.text.contains("discarded")));
    assert!(t.rows.iter().any(|r| {
        r.collapsible
            .as_ref()
            .is_some_and(|detail| detail.body() == "stopped")
    }));
}

#[test]
fn double_click_copies_a_word_across_soft_wraps_and_preserves_markdown() {
    let mut t = Transcript::new();
    t.push_row(LineKind::Text, "中文 **long_identifier** tail");
    ready(&mut t, Rect::new(0, 1, 14, 10));
    let release = |t: &mut Transcript, col, row| {
        let up = t.handle_mouse(
            mouse(MouseEventKind::Up(MouseButton::Left), col, row),
            &State::new(),
        );
        assert!(matches!(up, KeyResult::Action(Action::Notify(_))));
    };
    double_click(&mut t, 6, 1);
    release(&mut t, 6, 1);
    assert_eq!(t.selected_text().as_deref(), Some("中文"));

    double_click(&mut t, 4, 2);
    release(&mut t, 4, 2);
    assert_eq!(t.selected_text().as_deref(), Some("**long_identifier**"));

    double_click(&mut t, 4, 2);
    release(&mut t, 3, 1);
    assert_eq!(
        t.selected_text().as_deref(),
        Some("中文 **long_identifier**")
    );
}

#[test]
fn replacing_archive_pages_keeps_live_thinking_stream_and_active_layouts() {
    use oven_app::keybindings::{Client, Keymap};
    use oven_app::{HistoryEntry, session::ArchivedPage};
    let keys = Keymap::defaults(Client::Tui);
    let entry = |message| HistoryEntry {
        message: Arc::new(message),
        timestamp: 1,
        model: None,
        thinking_ms: None,
    };
    let mut t = Transcript::new();
    t.restore_context(
        &[entry(Message::user_text("intro\n\nsummary"))],
        true,
        false,
        &keys,
        false,
    );
    t.start_user_turn("active question");
    t.on_event(&thinking("before page"));
    drawn_rows(&mut t, 75, 25);
    for (i, size) in [64, 64, 2, 64, 1].into_iter().enumerate() {
        let messages = (0..size)
            .flat_map(|n| {
                [
                    entry(Message::user_text(format!("page-{i} q{n}"))),
                    entry(Message::assistant_text(format!("answer {n}"))),
                ]
            })
            .collect();
        let page = ArchivedPage {
            change_source: None,
            turn_changes: Default::default(),
            messages,
            earlier: None,
            starts_with_summary: false,
        };
        let prefix = Transcript::archive_page(&page, i != 0, t.area, &keys);
        t.replace_archive(prefix, false);
        t.on_event(&thinking(" more"));
        assert_eq!(t.rewind_text().as_deref(), Some("active question"));
        assert_eq!(
            t.rows.iter().filter(|r| r.kind.is_prompt()).count(),
            size + 1
        );
        assert!(
            drawn_rows(&mut t, 75, 25)
                .join("\n")
                .contains(&format!("page-{i} q0"))
        );
        let before = t.wrapped();
        t.rewrap_all();
        assert_eq!(before, t.wrapped());
    }
    t.handle_key(
        KeyEvent::new(KeyCode::End, crossterm::event::KeyModifiers::NONE),
        &State::new(),
    );
    t.on_event(&text_delta("streamed answer"));
    let visible = drawn_rows(&mut t, 75, 25).join("\n");
    assert!(
        visible.contains("active question") && visible.contains("streamed answer"),
        "{visible}"
    );
}

#[test]
#[ignore = "manual memory measurement for 96 MiB of archived TUI prompts"]
fn archive_large_history_in_a_terminal_viewport() {
    use oven_app::{
        ContextArchive, HistoryEntry,
        keybindings::{Client, Keymap},
        session::{ArchiveCursor, Session},
    };
    let dir = tempdir::TempDir::new("tui-archive-stress").unwrap();
    let segment = dir.path().join("stress.assets/contexts/1");
    std::fs::create_dir_all(&segment).unwrap();
    let keys = Keymap::defaults(Client::Tui);
    let mut t = Transcript::new();
    let summary = HistoryEntry {
        message: Arc::new(Message::user_text("summary")),
        timestamp: 1,
        model: None,
        thinking_ms: None,
    };
    t.restore_context(&[summary], true, false, &keys, false);
    drawn_rows(&mut t, 100, 30);
    let pages = 48u32;
    {
        let prompt = serde_json::to_string(&Message::user_text("x".repeat(512 * 1024))).unwrap();
        let reply = serde_json::to_string(&Message::assistant_text("answer")).unwrap();
        let data = format!("{prompt}\n{reply}\n").repeat(4);
        for page in 0..pages {
            std::fs::write(segment.join(page.to_string()), &data).unwrap();
        }
        std::fs::write(segment.join("last"), (pages - 1).to_le_bytes()).unwrap();
    }
    let mut cursor = Some(ArchiveCursor::latest(&ContextArchive {
        segments: 1,
        first_prompt: "x".into(),
    }));
    for i in 0..pages {
        let page = Session::archive_page(dir.path(), "stress", cursor.unwrap()).unwrap();
        cursor = page.earlier;
        let prefix = Transcript::archive_page(&page, i != 0, t.area, &keys);
        t.replace_archive(prefix, false);
        assert_eq!(t.rows.iter().filter(|row| row.kind.is_prompt()).count(), 4);
        assert!(drawn_rows(&mut t, 100, 30).join("\n").contains("answer"));
        assert!(!t.can_rewind());
    }
    assert!(cursor.is_none());
}
