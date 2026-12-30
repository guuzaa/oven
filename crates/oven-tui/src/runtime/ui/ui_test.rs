mod scenarios;

use super::draw::composer_hint;
use super::*;
use crate::core::hint::{self, Keys, Strip};
use crate::core::theme;
use crate::widgets::agents::{main_line, running};
use crate::widgets::input::{InputView, Overlay};
use crate::widgets::question_prompt::{QuestionPrompt, QuestionPromptAction};
use crate::widgets::slash_command_popup::SlashCommandPopup;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use oven_app::{
    AgentEvent, AgentEventEnvelope, AppEventKind, NodeStatus, ToolCallId, ToolEvent, ToolResult,
    TurnEvent, TurnId,
};
use oven_app::{InputId, ProviderView, QueuedInputView};
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use tokio::runtime::{Builder, Runtime};

#[test]
fn the_unsent_notice_counts_messages() {
    assert_eq!(unsent_notice(1), "dropped 1 queued message (never sent)");
    assert_eq!(unsent_notice(3), "dropped 3 queued messages (never sent)");
}

#[tokio::test]
async fn activity_is_on_the_top_border_only_while_running() {
    let root = tempdir::TempDir::new("oven-ui-activity").unwrap();
    let mut ui = test_ui(&root).await;
    let mut terminal = Terminal::new(TestBackend::new(60, 10)).unwrap();
    ui.state.busy = true;
    terminal.draw(|f| ui.draw(f)).unwrap();
    let row = row_containing(terminal.backend().buffer(), "working…").unwrap();
    assert!(row.contains('╭') && row.contains('╮'), "{row}");
    ui.prompt = Some(answering_prompt());
    terminal.draw(|f| ui.draw(f)).unwrap();
    assert!(row_containing(terminal.backend().buffer(), "waiting for input").is_some());
    ui.prompt = None;
    ui.state.busy = false;
    terminal.draw(|f| ui.draw(f)).unwrap();
    assert!(row_containing(terminal.backend().buffer(), "working…").is_none());
    assert!(row_containing(terminal.backend().buffer(), "waiting for input").is_none());
    ui.app.shutdown().await;
}

#[tokio::test]
async fn the_open_popup_states_its_keys_on_the_composer_border() {
    let root = tempdir::TempDir::new("oven-ui-hint").unwrap();
    let mut ui = test_ui(&root).await;
    ui.input.set_text("/");

    let mut terminal = Terminal::new(TestBackend::new(60, 6)).unwrap();
    terminal.draw(|f| ui.draw(f)).unwrap();
    let buf = terminal.backend().buffer();
    let rows: Vec<String> = (0..6)
        .map(|y| (0..60).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect();
    let hinted = rows
        .iter()
        .filter(|row: &&String| row.contains(SlashCommandPopup::HINT))
        .count();
    assert_eq!(hinted, 1, "{rows:?}");
    assert!(
        rows[3].contains(SlashCommandPopup::HINT) && rows[3].contains('╰'),
        "the hint belongs on the composer's bottom border: {rows:?}"
    );
    ui.app.shutdown().await;
}

#[test]
fn composer_hint_follows_focus_then_state() {
    fn input() -> InputView {
        InputView::new(Vec::new(), ProviderView::default())
    }

    assert_eq!(
        composer_hint(
            &input(),
            None,
            Keys::resting(EscAction::Cancel, false, Strip::Off)
        ),
        Some(hint::BUSY)
    );
    assert_eq!(
        composer_hint(
            &input(),
            None,
            Keys::resting(EscAction::Ignore, false, Strip::Off)
        ),
        Some(hint::IDLE)
    );
    assert_eq!(
        composer_hint(
            &input(),
            None,
            Keys::resting(EscAction::Rewind, true, Strip::Open { settled: false })
        ),
        Some(hint::ESC_ARMED),
        "the armed Esc overrides the strip hint"
    );

    let question = OverlayPrompt::Question {
        request_id: UserRequestId(1),
        popup: QuestionPrompt::new("which one?".into(), Vec::new()),
    };
    assert_eq!(
        composer_hint(
            &input(),
            Some(&question),
            Keys::resting(EscAction::Ignore, false, Strip::Open { settled: true })
        ),
        Some(QuestionPrompt::HINT),
        "the prompt states its own keys"
    );
    assert_eq!(
        composer_hint(
            &input(),
            Some(&answering_prompt()),
            Keys::resting(EscAction::Cancel, true, Strip::Open { settled: true })
        ),
        Some(hint::ANSWER)
    );
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, modifiers)
}

const TEST_PROVIDER: &str = "mock";
const TEST_API_KEY: &str = "test-key";
/// Nothing listens here, so the runtime's model listing fails offline.
const UNREACHABLE_BASE_URL: &str = "http://127.0.0.1:1/v1";
const TEST_QUESTION: &str = "which database?";
const TEST_ANSWER: &str = "postgres";
/// Builtin slash commands, in registration order. Down moves off the first.
const POPUP_FIRST: &str = "▸ /clear";
const POPUP_NEXT: &str = "▸ /compact";
const SCROLL_TAIL: &str = "line-39";
const HELD_FIRST: &str = "held first";
const HELD_SECOND: &str = "held second";
const SENT_FIRST: &str = "sent first";
const SENT_LAST: &str = "sent last";
const MODEL_SWITCH: &str = "/model gpt-4o high";

fn test_config() -> oven_app::config::AppConfig {
    use oven_app::config::{AppConfig, ProviderConfig, ProviderSelection};
    AppConfig {
        active_provider: ProviderSelection {
            name: TEST_PROVIDER.into(),
        },
        providers: [(
            TEST_PROVIDER.to_string(),
            ProviderConfig {
                name: Some(TEST_PROVIDER.into()),
                api_key: Some(TEST_API_KEY.into()),
                base_url: Some(UNREACHABLE_BASE_URL.into()),
                ..Default::default()
            },
        )]
        .into_iter()
        .collect(),
        ..Default::default()
    }
}

async fn test_app(root: &tempdir::TempDir) -> App {
    test_app_with_config(root, test_config()).await
}

async fn test_app_with_config(root: &tempdir::TempDir, config: oven_app::config::AppConfig) -> App {
    // oven-app is built as a dependency here, so its cfg(test) trace directory
    // does not apply. Keep sessionless UI tests out of the user's trace store.
    oven_app::AppBuilder::new(root.path())
        .with_trace_mode(oven_app::trace::TraceMode::Quiet)
        .with_config(config)
        .await
        .open()
        .await
        .unwrap()
}

/// A `Ui` over a live runtime. The keyboard paths under test only reach the
/// command channel, so no provider ever answers.
async fn test_ui(root: &tempdir::TempDir) -> Ui {
    Ui::new(test_app(root).await)
}

fn current_thread_runtime() -> Runtime {
    Builder::new_current_thread().enable_all().build().unwrap()
}

/// The question prompt after the user chose "Other…", so the composer owns
/// the answer.
fn answering_prompt() -> OverlayPrompt {
    let mut popup = QuestionPrompt::new(TEST_QUESTION.to_string(), Vec::new());
    let action = popup.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert!(matches!(action, QuestionPromptAction::Handled));
    assert!(popup.awaits_typed_answer());
    OverlayPrompt::Question {
        request_id: UserRequestId(1),
        popup,
    }
}

#[tokio::test]
async fn a_typed_answer_is_not_submitted_as_a_prompt() {
    let root = tempdir::TempDir::new("oven-ui-answer").unwrap();
    let mut ui = test_ui(&root).await;
    ui.prompt = Some(answering_prompt());
    ui.handle_term_event(crossterm::event::Event::Paste(TEST_ANSWER.into()))
        .unwrap();

    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));

    assert!(ui.prompt.is_none(), "the answer closes the question");
    assert!(
        matches!(
            ui.outbox.as_slice(),
            [Outbox::Command(Command::Respond { .. })]
        ),
        "the answer must not be queued"
    );
    assert!(
        ui.transcript.rewind_text().is_none(),
        "the answer must not start a transcript turn"
    );
    ui.app.shutdown().await;
}

#[tokio::test]
async fn a_typed_answer_is_not_queued_while_the_turn_runs() {
    let root = tempdir::TempDir::new("oven-ui-answer-busy").unwrap();
    let mut ui = test_ui(&root).await;
    ui.state.busy = true;
    ui.prompt = Some(answering_prompt());
    ui.handle_term_event(crossterm::event::Event::Paste(TEST_ANSWER.into()))
        .unwrap();

    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));

    assert!(
        matches!(
            ui.outbox.as_slice(),
            [Outbox::Command(Command::Respond { .. })]
        ),
        "an answer is never a queued prompt, even mid-turn"
    );
    assert!(ui.prompt.is_none());
    ui.app.shutdown().await;
}

#[tokio::test]
async fn an_open_prompt_closes_when_its_request_resolves() {
    let root = tempdir::TempDir::new("oven-ui-resolved").unwrap();
    let mut ui = test_ui(&root).await;
    ui.prompt = Some(answering_prompt());

    ui.apply_event(&crate::core::component::app_event(AgentEvent::Tool(
        ToolEvent::Finished {
            call_id: ToolCallId(1),
            name: "file_read".into(),
            result: ToolResult::Cancelled,
            detail: None,
            duration_ms: 0,
        },
    )));
    ui.apply_event(&crate::core::component::app_event(AgentEvent::Turn(
        TurnEvent::Cancelled { duration_ms: 1 },
    )));
    assert!(ui.prompt.is_some());

    ui.apply_event(&AppEvent::new(AppEventKind::RequestResolved {
        request_id: UserRequestId(9),
    }));
    assert!(ui.prompt.is_some());

    ui.apply_event(&AppEvent::new(AppEventKind::RequestResolved {
        request_id: UserRequestId(1),
    }));
    assert!(ui.prompt.is_none());
    ui.app.shutdown().await;
}

// A wide glyph covers the next cell, whose old contents can remain in TestBackend.
fn visible_row(buf: &Buffer, y: u16) -> String {
    use unicode_width::UnicodeWidthStr;

    let mut row = String::new();
    let mut x = buf.area.left();
    while x < buf.area.right() {
        let symbol = buf[(x, y)].symbol();
        row.push_str(symbol);
        x = x.saturating_add(symbol.width().max(1) as u16);
    }
    row
}

fn buffer_text(buf: &Buffer) -> String {
    (buf.area.top()..buf.area.bottom())
        .map(|y| visible_row(buf, y))
        .collect::<Vec<_>>()
        .join("\n")
}

fn row_containing(buf: &Buffer, needle: &str) -> Option<String> {
    let area = buf.area;
    (0..area.height).find_map(|y| {
        let text = visible_row(buf, y);
        text.contains(needle).then_some(text)
    })
}

fn row_fg(buf: &Buffer, needle: &str) -> Option<Color> {
    let area = buf.area;
    for y in 0..area.height {
        let text = visible_row(buf, y);
        if !text.contains(needle) {
            continue;
        }
        return (0..area.width).find_map(|x| {
            let cell = &buf[(x, y)];
            (cell.symbol() != " ").then_some(cell.fg)
        });
    }
    None
}

fn row_reversed(buf: &Buffer, needle: &str) -> bool {
    let area = buf.area;
    for y in 0..area.height {
        let text = visible_row(buf, y);
        if !text.contains(needle) {
            continue;
        }
        return (0..area.width).any(|x| buf[(x, y)].modifier.contains(Modifier::REVERSED));
    }
    false
}

#[tokio::test]
async fn arrows_then_enter_open_the_highlighted_subagent() {
    let root = tempdir::TempDir::new("oven-ui-agent-nav").unwrap();
    let mut ui = test_ui(&root).await;
    let agents = vec![running("alpha"), running("beta")];
    let beta = agents[1].id;
    ui.views.mirror(&agents);

    ui.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(ui.views.picked_id(), Some(agents[0].id));
    let mut terminal = Terminal::new(TestBackend::new(80, 16)).unwrap();
    terminal.draw(|f| ui.draw(f)).unwrap();
    let buf = terminal.backend().buffer().clone();
    let alpha = row_containing(&buf, "alpha").expect("alpha row");
    assert!(
        alpha.contains("running 0."),
        "elapsed counts from spawn, not the epoch: {alpha}"
    );
    assert!(
        row_reversed(&buf, "alpha"),
        "the highlighted row is drawn reversed"
    );
    assert_eq!(ui.views.picked_id(), Some(agents[0].id));

    ui.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));

    assert_eq!(ui.views.focused_id(), Some(beta));
    assert!(
        ui.transcript.rewind_text().is_none(),
        "opening a subagent must not send a prompt"
    );
    ui.app.shutdown().await;
}

/// A subagent's task is its first user message: the runtime raises it, and
/// the viewer opens with the question the subagent was asked.
#[tokio::test]
async fn a_subagents_task_opens_its_transcript() {
    let root = tempdir::TempDir::new("oven-ui-agent-task").unwrap();
    let mut ui = test_ui(&root).await;
    let alpha = running("alpha");
    ui.views.mirror(std::slice::from_ref(&alpha));

    ui.apply_event(&AppEvent::agent(AgentEventEnvelope {
        agent_id: alpha.id,
        turn_id: TurnId(1),
        at: 0,
        elapsed_ms: 0,
        event: AgentEvent::Turn(TurnEvent::Prompt {
            text: "read note.txt and report what it says".to_string(),
        }),
    }));
    ui.views.focus(alpha.id);

    let mut terminal = Terminal::new(TestBackend::new(80, 16)).unwrap();
    terminal.draw(|f| ui.draw(f)).unwrap();
    let buf = terminal.backend().buffer().clone();
    assert!(
        row_containing(&buf, "read note.txt and report what it says").is_some(),
        "the task is what the viewer shows first"
    );
    assert!(
        ui.transcript.rewind_text().is_none(),
        "the driver's transcript keeps its own turns"
    );
    ui.app.shutdown().await;
}

#[tokio::test]
async fn the_strip_hint_offers_enter_only_after_a_row_is_highlighted() {
    let root = tempdir::TempDir::new("oven-ui-agent-hint").unwrap();
    let mut ui = test_ui(&root).await;
    ui.views.mirror(&[running("alpha")]);

    let mut terminal = Terminal::new(TestBackend::new(80, 16)).unwrap();
    terminal.draw(|f| ui.draw(f)).unwrap();
    let before_buf = terminal.backend().buffer().clone();
    let before = buffer_text(&before_buf);
    assert!(
        row_reversed(&before_buf, &main_line(false)),
        "the driver starts selected: {before}"
    );
    assert_ne!(
        row_fg(&before_buf, "alpha"),
        Some(Color::Cyan),
        "an unselected row is not drawn in the accent color"
    );
    assert!(
        before.contains(hint::STRIP_SELECT),
        "arrows select before a row is highlighted: {before}"
    );
    assert!(
        !before.contains("enter view"),
        "enter is not live yet: {before}"
    );

    ui.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
    terminal.draw(|f| ui.draw(f)).unwrap();
    let after_buf = terminal.backend().buffer().clone();
    assert!(
        !row_reversed(&after_buf, &main_line(false)),
        "moving onto a subagent leaves the driver"
    );
    assert_eq!(
        row_fg(&after_buf, "alpha"),
        Some(Color::Cyan),
        "the highlight is the accent color"
    );
    let after = buffer_text(&after_buf);
    assert!(
        after.contains(hint::STRIP),
        "enter opens the highlighted row: {after}"
    );
    ui.app.shutdown().await;
}

#[tokio::test]
async fn up_wraps_around_the_strip() {
    let root = tempdir::TempDir::new("oven-ui-agent-wrap").unwrap();
    let mut ui = test_ui(&root).await;
    let agents = vec![running("alpha"), running("beta"), running("gamma")];
    let first = agents[0].id;
    let last = agents[2].id;
    ui.views.mirror(&agents);

    assert_eq!(
        ui.views.picked_id(),
        Some(ui.views.main_id()),
        "the driver is selected when the strip appears"
    );
    ui.handle_key(key(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(
        ui.views.picked_id(),
        Some(last),
        "up from the driver lands on the last row"
    );

    ui.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(ui.views.picked_id(), Some(ui.views.main_id()));
    ui.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(ui.views.picked_id(), Some(first));
    ui.handle_key(key(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(
        ui.views.picked_id(),
        Some(ui.views.main_id()),
        "up from the first subagent returns to the driver"
    );

    ui.handle_key(key(KeyCode::Up, KeyModifiers::NONE));
    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(ui.views.focused_id(), Some(last));
    ui.app.shutdown().await;
}

#[tokio::test]
async fn viewer_follow_up_is_addressed_to_the_child_only() {
    let root = tempdir::TempDir::new("oven-ui-follow-up").unwrap();
    let mut ui = test_ui(&root).await;
    let child = running("explore#1");
    let id = child.id;
    ui.views.mirror(&[child]);
    ui.input.set_text("untouched");
    ui.views.focus(id);
    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    ui.views.follow_up.as_mut().unwrap().paste("details?");
    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert!(
        matches!(ui.outbox.as_slice(), [Outbox::Command(Command::FollowUpSubagent { id: target, prompt, interrupt: false })] if *target == id && prompt == "details?")
    );
    assert!(ui.views.follow_up.is_none());
    assert_eq!(ui.views.focused_id(), Some(id));
    assert!(!ui.input.is_blank());
    ui.app.shutdown().await;
}

#[tokio::test]
async fn arrows_switch_the_open_subagent() {
    let root = tempdir::TempDir::new("oven-ui-agent-viewer-arrows").unwrap();
    let mut ui = test_ui(&root).await;
    let agents = vec![running("alpha"), running("beta")];
    let alpha = agents[0].id;
    let beta = agents[1].id;
    ui.views.mirror(&agents);
    ui.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
    ui.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(ui.views.focused_id(), Some(beta));

    let mut terminal = Terminal::new(TestBackend::new(80, 16)).unwrap();
    terminal.draw(|f| ui.draw(f)).unwrap();
    let text = buffer_text(terminal.backend().buffer());
    assert!(text.contains(hint::VIEWER), "{text}");

    ui.handle_key(key(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(
        ui.views.focused_id(),
        Some(alpha),
        "up shows the previous agent"
    );

    ui.handle_key(key(KeyCode::Up, KeyModifiers::NONE));
    assert!(ui.views.focused_id().is_none());
    assert_eq!(
        ui.views.picked_id(),
        Some(ui.views.main_id()),
        "up from the first subagent returns to the driver"
    );
    ui.app.shutdown().await;
}

fn open_long_agent_transcript(ui: &mut Ui) -> oven_app::AgentId {
    let agent = running("alpha");
    let id = agent.id;
    ui.views.mirror(&[agent]);
    ui.views.focus(id);
    let body = (0..40)
        .map(|i| format!("line-{i:02}"))
        .collect::<Vec<_>>()
        .join("\n");
    ui.views.transcript(id).push_shell_output(&body, true);
    id
}

#[tokio::test]
async fn shift_up_scrolls_the_open_transcript() {
    let root = tempdir::TempDir::new("oven-ui-viewer-shift-up").unwrap();
    let mut ui = test_ui(&root).await;
    let id = open_long_agent_transcript(&mut ui);
    let mut terminal = Terminal::new(TestBackend::new(40, 12)).unwrap();
    terminal.draw(|f| ui.draw(f)).unwrap();
    let before = buffer_text(terminal.backend().buffer());
    assert!(before.contains(SCROLL_TAIL), "{before}");

    ui.handle_key(key(KeyCode::Up, KeyModifiers::SHIFT));

    assert_eq!(
        ui.views.focused_id(),
        Some(id),
        "shift-up scrolls the open transcript instead of switching agents"
    );
    terminal.draw(|f| ui.draw(f)).unwrap();
    let after = buffer_text(terminal.backend().buffer());
    assert_ne!(before, after, "a modified arrow scrolls; it is not dropped");
    ui.app.shutdown().await;
}

#[tokio::test]
async fn read_only_viewer_scrolls_the_visible_agent_and_returns_without_quitting() {
    let root = tempdir::TempDir::new("oven-ui-reader-viewer").unwrap();
    let app = test_app(&root).await;
    let mut state = app.state();
    app.shutdown().await;
    state.levels.session.read_only = true;
    let (reader, _bridge) = App::connected(root.path().to_owned(), state, None, vec![]);
    let mut ui = Ui::new(reader);
    open_long_agent_transcript(&mut ui);
    let mut terminal = Terminal::new(TestBackend::new(80, 12)).unwrap();
    terminal.draw(|f| ui.draw(f)).unwrap();
    let before = buffer_text(terminal.backend().buffer());
    assert!(before.contains(SCROLL_TAIL), "{before}");
    assert!(!ui.handle_key(key(KeyCode::Up, KeyModifiers::NONE)));
    terminal.draw(|f| ui.draw(f)).unwrap();
    let after = buffer_text(terminal.backend().buffer());
    assert!(!after.contains(SCROLL_TAIL), "{after}");
    assert!(
        after.contains("Read-only") && !after.contains("x stop"),
        "{after}"
    );
    assert!(!ui.handle_key(key(KeyCode::Char('x'), KeyModifiers::NONE)));
    assert!(ui.outbox.is_empty());
    assert!(!ui.handle_key(esc()));
    assert_eq!(ui.views.focused_id(), None);
    assert!(ui.handle_key(key(KeyCode::Char('q'), KeyModifiers::NONE)));
}

#[tokio::test]
async fn esc_leaves_the_subagent_openable_again() {
    let root = tempdir::TempDir::new("oven-ui-agent-reopen").unwrap();
    let mut ui = test_ui(&root).await;
    let agent = running("alpha");
    let id = agent.id;
    ui.views.mirror(&[agent]);

    ui.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(ui.views.focused_id(), Some(id));

    ui.handle_key(esc());
    assert!(ui.views.focused_id().is_none());
    assert_eq!(
        ui.views.picked_id(),
        Some(ui.views.main_id()),
        "leaving the viewer selects the driver"
    );

    ui.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(ui.views.focused_id(), Some(id));
    ui.app.shutdown().await;
}

#[tokio::test]
async fn a_settled_subagent_stays_openable_after_esc() {
    let root = tempdir::TempDir::new("oven-ui-agent-settled").unwrap();
    let mut ui = test_ui(&root).await;
    let mut agent = running("alpha");
    let id = agent.id;
    ui.views.mirror(std::slice::from_ref(&agent));
    ui.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));

    agent.status = NodeStatus::Completed;
    agent.finished_at = Some(agent.started_at.saturating_add(10));
    ui.views.mirror(std::slice::from_ref(&agent));
    assert_eq!(
        ui.views.focused_id(),
        Some(id),
        "finishing stays in the viewer"
    );

    ui.handle_key(esc());
    assert!(ui.views.focused_id().is_none());
    assert!(
        ui.views.height() > 0,
        "the strip stays so it can be reopened"
    );

    ui.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(ui.views.focused_id(), Some(id));
    ui.app.shutdown().await;
}

#[tokio::test]
async fn esc_again_hides_a_settled_strip() {
    let root = tempdir::TempDir::new("oven-ui-agent-dismiss").unwrap();
    let mut ui = test_ui(&root).await;
    let mut agent = running("alpha");
    ui.views.mirror(std::slice::from_ref(&agent));
    ui.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    agent.status = NodeStatus::Completed;
    agent.finished_at = Some(agent.started_at.saturating_add(10));
    ui.views.mirror(std::slice::from_ref(&agent));

    ui.handle_key(esc());
    ui.handle_key(esc());

    assert_eq!(ui.views.height(), 0);
    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert!(ui.views.focused_id().is_none());
    ui.app.shutdown().await;
}

#[tokio::test]
async fn enter_without_a_highlight_does_not_open_a_subagent() {
    let root = tempdir::TempDir::new("oven-ui-agent-enter").unwrap();
    let mut ui = test_ui(&root).await;
    ui.views.mirror(&[running("alpha")]);

    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));

    assert!(ui.views.focused_id().is_none());
    assert!(ui.transcript.rewind_text().is_none());
    ui.app.shutdown().await;
}

#[tokio::test]
async fn a_draft_keeps_arrows_and_enter_for_the_composer() {
    let root = tempdir::TempDir::new("oven-ui-agent-draft").unwrap();
    let mut ui = test_ui(&root).await;
    ui.views.mirror(&[running("alpha")]);
    ui.input.set_text(TEST_ANSWER);

    ui.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(
        ui.views.picked_id(),
        Some(ui.views.main_id()),
        "a draft keeps the arrows off the strip"
    );

    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    ui.flush_outbox().await;

    assert!(ui.views.focused_id().is_none());
    assert_eq!(ui.transcript.rewind_text().as_deref(), Some(TEST_ANSWER));
    ui.app.shutdown().await;
}

#[tokio::test]
async fn an_open_popup_keeps_arrows_and_enter() {
    let root = tempdir::TempDir::new("oven-ui-agent-popup").unwrap();
    let mut ui = test_ui(&root).await;
    ui.views.mirror(&[running("alpha")]);
    ui.input.set_text("/");
    assert_eq!(ui.input.overlay(), Overlay::Slash);
    assert!(!ui.strip_nav(), "an open popup owns ↑↓ and enter");

    let mut terminal = Terminal::new(TestBackend::new(80, 20)).unwrap();
    terminal.draw(|f| ui.draw(f)).unwrap();
    let before = buffer_text(terminal.backend().buffer());
    assert!(before.contains(POPUP_FIRST), "{before}");

    ui.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(
        ui.views.picked_id(),
        Some(ui.views.main_id()),
        "the popup keeps the arrows"
    );
    terminal.draw(|f| ui.draw(f)).unwrap();
    let after = buffer_text(terminal.backend().buffer());
    assert!(
        after.contains(POPUP_NEXT),
        "down moves the completion selection: {after}"
    );

    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert!(
        ui.views.focused_id().is_none(),
        "enter fills the popup, it does not open a subagent"
    );
    terminal.draw(|f| ui.draw(f)).unwrap();
    let filled = buffer_text(terminal.backend().buffer());
    assert!(
        filled.contains("/compact"),
        "enter fills the highlighted command: {filled}"
    );
    ui.app.shutdown().await;
}

fn queued(text: &str) -> Outbox {
    Outbox::deferred(Input::Chat(text.into()))
}

fn immediate(text: &str, echo: bool) -> Outbox {
    let input = Input::Chat(text.into());
    if echo {
        Outbox::Command(Command::Submit { input })
    } else {
        Outbox::Quiet(input)
    }
}

fn pop_input(ui: &mut Ui) -> Input {
    let Some(Outbox::Command(Command::Submit { input })) = ui.outbox.pop() else {
        panic!("expected submission")
    };
    input
}

#[tokio::test]
async fn a_typed_message_is_classified_once_and_goes_out_as_it_was_classified() {
    let root = tempdir::TempDir::new("oven-ui-classify").unwrap();
    let mut ui = test_ui(&root).await;
    ui.input.set_text(TEST_ANSWER);

    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));

    assert_eq!(ui.outbox.len(), 1);
    assert!(
        matches!(&ui.outbox[0],Outbox::Command(Command::Submit { input:Input::Chat(text) }) if text==TEST_ANSWER)
    );

    ui.flush_outbox().await;

    assert!(ui.outbox.is_empty(), "the message goes out");
    assert_eq!(ui.transcript.rewind_text().as_deref(), Some(TEST_ANSWER));
    ui.app.shutdown().await;
}

#[tokio::test]
async fn a_chat_typed_while_the_turn_runs_waits_for_the_driver() {
    let root = tempdir::TempDir::new("oven-ui-busy-chat").unwrap();
    let mut ui = test_ui(&root).await;
    ui.state.busy = true;
    ui.input.set_text(TEST_ANSWER);

    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert!(
        matches!(&ui.outbox[0],Outbox::Command(Command::Schedule { input:Input::Chat(text), delivery:Delivery::CurrentTurn }) if text==TEST_ANSWER)
    );
    ui.flush_outbox().await;
    assert!(ui.outbox.is_empty());
    assert!(ui.transcript.rewind_text().is_none());
    ui.app.shutdown().await;
}

#[tokio::test]
async fn ordinary_text_still_starts_a_turn() {
    let root = tempdir::TempDir::new("oven-ui-prompt").unwrap();
    let mut ui = test_ui(&root).await;
    ui.input.set_text(TEST_ANSWER);

    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    ui.flush_outbox().await;

    assert_eq!(ui.transcript.rewind_text().as_deref(), Some(TEST_ANSWER));
    ui.app.shutdown().await;
}

async fn apply_next_input_started(ui: &mut Ui) {
    let event = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let event = ui.events.recv().await.unwrap();
            if matches!(event.kind, AppEventKind::InputStarted(_)) {
                break event;
            }
        }
    })
    .await
    .unwrap();
    ui.apply_event(&event);
}

#[tokio::test]
async fn disabled_loop_does_not_start_or_replace_the_next_draft() {
    for deferred in [false, true] {
        let root = tempdir::TempDir::new("oven-ui-loop").unwrap();
        let mut ui = test_ui(&root).await;
        let command = "/loop 修复中文输入";
        let input = ui.app.classify(command);
        ui.outbox.push(if deferred {
            Outbox::deferred(input)
        } else {
            Outbox::Command(Command::Submit { input })
        });
        ui.flush_outbox().await;
        assert!(ui.transcript.rewind_text().is_none());
        ui.input.set_text("next draft");
        ui.app
            .watch_state()
            .wait_for(|s| s.levels.phase.is_idle())
            .await
            .unwrap();
        assert!(ui.transcript.rewind_text().is_none());
        assert!(ui.app.state().history.is_empty());
        ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(pop_input(&mut ui), Input::Chat("next draft".into()));
        ui.app.shutdown().await;
    }
}

#[tokio::test]
async fn a_deferred_chat_is_echoed_only_when_the_driver_starts_it() {
    let root = tempdir::TempDir::new("oven-ui-deferred").unwrap();
    let mut ui = test_ui(&root).await;
    ui.outbox.push(queued(TEST_ANSWER));
    ui.flush_outbox().await;
    assert!(ui.outbox.is_empty());
    assert!(ui.transcript.rewind_text().is_none());
    apply_next_input_started(&mut ui).await;
    assert_eq!(ui.transcript.rewind_text().as_deref(), Some(TEST_ANSWER));
    ui.app.shutdown().await;
}

#[tokio::test]
async fn an_appended_prompt_leaves_the_queue_and_joins_the_transcript() {
    let root = tempdir::TempDir::new("oven-ui-steer-event").unwrap();
    let mut ui = test_ui(&root).await;
    ui.state.busy = true;

    ui.apply_event(&AppEvent::agent(AgentEventEnvelope {
        agent_id: ui.views.main_id(),
        turn_id: TurnId(1),
        at: 0,
        elapsed_ms: 0,
        event: AgentEvent::Turn(TurnEvent::UserAppended {
            id: Some(InputId(1)),
            text: TEST_ANSWER.to_string(),
        }),
    }));

    ui.sync_state();
    assert!(
        ui.app.state().queued_inputs.is_empty(),
        "no resubmission on idle"
    );
    assert_eq!(ui.transcript.rewind_text().as_deref(), Some(TEST_ANSWER));
    ui.app.shutdown().await;
}

#[tokio::test]
async fn only_immediate_submissions_echo_before_start_events() {
    let root = tempdir::TempDir::new("oven-ui-immediate").unwrap();
    let mut ui = test_ui(&root).await;
    ui.state.busy = true;
    ui.outbox.extend([
        queued(HELD_FIRST),
        immediate(SENT_FIRST, true),
        queued(HELD_SECOND),
        immediate(SENT_LAST, true),
    ]);

    ui.flush_outbox().await;

    assert!(ui.outbox.is_empty());
    assert_eq!(ui.transcript.rewind_text().as_deref(), Some(SENT_LAST));
    ui.app.shutdown().await;
}

#[tokio::test]
async fn a_quiet_submit_is_sent_without_a_transcript_row() {
    let root = tempdir::TempDir::new("oven-ui-quiet").unwrap();
    let mut ui = test_ui(&root).await;
    ui.outbox.push(immediate(TEST_ANSWER, false));

    ui.flush_outbox().await;

    assert!(ui.outbox.is_empty(), "a quiet submit is still sent");
    assert!(
        ui.transcript.rewind_text().is_none(),
        "a quiet submit is not drawn"
    );

    ui.outbox.push(immediate(TEST_ANSWER, true));
    ui.flush_outbox().await;

    assert_eq!(ui.transcript.rewind_text().as_deref(), Some(TEST_ANSWER));
    ui.app.shutdown().await;
}

// Set a private HOME in a subprocess before Tokio starts. The model switch
// saves the provider selection, and session tests need the real lock path.
fn run_in_private_home(test: &str) -> bool {
    if std::env::var_os("OVEN_UI_TEST_CHILD").is_some() {
        return true;
    }
    let home = tempdir::TempDir::new("oven-ui-home").unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test])
        .env("OVEN_UI_TEST_CHILD", "1")
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .status()
        .unwrap();
    assert!(status.success());
    assert!(!home.path().join(".oven/traces").exists());
    false
}

#[tokio::test]
async fn a_busy_session_displays_history_without_a_composer() {
    if !run_in_private_home(
        "runtime::ui::ui_test::a_busy_session_displays_history_without_a_composer",
    ) {
        return;
    }
    let root = tempdir::TempDir::new("oven-ui-reader").unwrap();
    let dir = oven_app::dirs::sessions_dir().unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("shared.jsonl");
    let message = serde_json::to_string(&oven_llm::Message::user_text("saved prompt")).unwrap();
    std::fs::write(&path, format!("{message}\n")).unwrap();
    let builder =
        oven_app::AppBuilder::new(root.path()).with_trace_mode(oven_app::trace::TraceMode::Quiet);
    let writer = builder.open_session(Some("shared")).await.unwrap();
    let mut ui = Ui::new(builder.open_session(Some("shared")).await.unwrap());
    ui.reload_history();
    let mut terminal = Terminal::new(TestBackend::new(90, 14)).unwrap();
    terminal.draw(|f| ui.draw(f)).unwrap();
    let text = buffer_text(terminal.backend().buffer());
    assert!(
        text.contains("saved prompt") && text.contains("Read-only"),
        "{text}"
    );
    ui.handle_term_event(crossterm::event::Event::Paste("ignored".into()))
        .unwrap();
    for code in [
        KeyCode::Char('a'),
        KeyCode::Enter,
        KeyCode::Tab,
        KeyCode::PageUp,
    ] {
        assert!(!ui.handle_key(key(code, KeyModifiers::NONE)));
    }
    assert!(ui.input.is_blank() && ui.outbox.is_empty());
    assert!(ui.handle_key(key(KeyCode::Char('q'), KeyModifiers::NONE)));
    ui.app.shutdown().await;
    assert!(!writer.is_read_only());
    writer.shutdown().await;
}

#[tokio::test]
async fn a_model_switch_typed_mid_turn_jumps_the_queue() {
    if !run_in_private_home("runtime::ui::ui_test::a_model_switch_typed_mid_turn_jumps_the_queue") {
        return;
    }
    let root = tempdir::TempDir::new("oven-ui-model-busy").unwrap();
    let mut ui = test_ui(&root).await;
    ui.state.busy = true;
    ui.outbox.push(queued(TEST_ANSWER));
    ui.input.set_text(MODEL_SWITCH);

    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));

    assert!(
        matches!(ui.outbox.as_slice(), [Outbox::Command(Command::Schedule { .. }), Outbox::Quiet(Input::Slash {name,..})] if name=="model")
    );

    ui.flush_outbox().await;

    assert!(ui.outbox.is_empty());
    ui.app.shutdown().await;
}

fn esc() -> KeyEvent {
    key(KeyCode::Esc, KeyModifiers::NONE)
}

/// A finished turn: its prompt is the rewindable row and nothing runs.
async fn finished_turn_ui(root: &tempdir::TempDir) -> Ui {
    let mut ui = test_ui(root).await;
    ui.input.set_text(TEST_ANSWER);
    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    ui.flush_outbox().await;
    ui.state.busy = false;
    ui
}

#[tokio::test]
async fn interrupting_a_turn_keeps_the_session_draft_and_partial_reply() {
    let root = tempdir::TempDir::new("oven-ui-interrupt").unwrap();
    let mut ui = test_ui(&root).await;
    ui.transcript.start_user_turn("previous prompt");
    ui.state.busy = true;
    ui.input.set_text("next draft");
    let agent_id = ui.views.main_id();
    let event = |event| {
        AppEvent::agent(AgentEventEnvelope {
            agent_id,
            turn_id: TurnId(1),
            at: 0,
            elapsed_ms: 0,
            event,
        })
    };
    ui.apply_event(&event(AgentEvent::Stream(
        oven_app::StreamEvent::TextDelta {
            text: "partial reply".into(),
        },
    )));
    assert!(!ui.handle_key(esc()));
    assert!(ui.esc_armed());
    assert!(!ui.handle_key(esc()));
    assert!(!ui.esc_armed());
    assert!(!ui.rewinding);
    ui.apply_event(&event(AgentEvent::Turn(TurnEvent::Cancelled {
        duration_ms: 1547,
    })));
    ui.state.busy = false;
    let mut terminal = Terminal::new(TestBackend::new(80, 18)).unwrap();
    terminal.draw(|f| ui.draw(f)).unwrap();
    let screen = buffer_text(terminal.backend().buffer());
    assert!(screen.contains("partial reply…"), "{screen}");
    assert!(screen.contains("Cancelled after 1.5s"), "{screen}");
    assert_eq!(screen.to_lowercase().matches("cancelled").count(), 1);
    assert!(screen.contains("next draft"), "{screen}");
    assert!(!screen.contains("working…"));
    assert_eq!(
        ui.transcript.rewind_text().as_deref(),
        Some("previous prompt")
    );
    ui.app.shutdown().await;
}

#[tokio::test]
async fn a_single_esc_only_arms_the_rewind() {
    let root = tempdir::TempDir::new("oven-ui-esc-arm").unwrap();
    let mut ui = finished_turn_ui(&root).await;

    ui.handle_key(esc());

    assert!(!ui.rewinding, "one press must not rewind the transcript");
    assert!(ui.esc_armed(), "the press arms the status bar hint");
    assert_eq!(
        ui.transcript.rewind_text().as_deref(),
        Some(TEST_ANSWER),
        "the prompt stays in the transcript until the confirm"
    );
    ui.app.shutdown().await;
}

#[tokio::test]
async fn an_armed_esc_turns_the_composer_border_red() {
    let root = tempdir::TempDir::new("oven-ui-esc-border").unwrap();
    let mut ui = finished_turn_ui(&root).await;

    let mut terminal = Terminal::new(TestBackend::new(80, 16)).unwrap();
    terminal.draw(|f| ui.draw(f)).unwrap();
    let idle = terminal.backend().buffer().clone();
    assert_eq!(
        row_fg(&idle, hint::REWIND),
        theme::border_idle().fg,
        "the composer is idle until the Esc arms"
    );

    ui.handle_key(esc());

    terminal.draw(|f| ui.draw(f)).unwrap();
    let armed = terminal.backend().buffer().clone();
    let border = row_fg(&armed, hint::ESC_ARMED).expect("the armed hint is on the border");
    assert_eq!(border, Color::Red, "the armed composer is red: {border:?}");
    ui.app.shutdown().await;
}

#[tokio::test]
async fn a_second_esc_inside_the_window_rewinds() {
    let root = tempdir::TempDir::new("oven-ui-esc-rewind").unwrap();
    let mut ui = finished_turn_ui(&root).await;

    ui.handle_key(esc());
    ui.handle_key(esc());

    assert!(ui.rewinding, "the confirm rewinds the transcript");
    assert!(!ui.esc_armed(), "the confirm consumes the arm");
    ui.app.shutdown().await;
}

#[tokio::test]
async fn esc_on_a_settled_strip_confirms_a_rewind() {
    let root = tempdir::TempDir::new("oven-ui-esc-strip-rewind").unwrap();
    let mut ui = finished_turn_ui(&root).await;
    let mut agent = running("alpha");
    let id = agent.id;
    ui.views.mirror(std::slice::from_ref(&agent));
    ui.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    agent.status = NodeStatus::Completed;
    agent.finished_at = Some(agent.started_at.saturating_add(10));
    ui.views.mirror(std::slice::from_ref(&agent));

    ui.handle_key(esc());
    assert!(ui.views.focused_id().is_none());
    assert!(ui.views.height() > 0);
    ui.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(ui.views.picked_id(), Some(id));

    let mut terminal = Terminal::new(TestBackend::new(80, 16)).unwrap();
    terminal.draw(|f| ui.draw(f)).unwrap();
    let before = buffer_text(terminal.backend().buffer());
    assert!(
        before.contains("enter view · esc ×2 rewind turn"),
        "a rewindable message keeps esc on undo: {before}"
    );
    assert!(
        !before.contains(hint::STRIP_DONE),
        "esc close would skip the rewind confirm: {before}"
    );

    ui.handle_key(esc());

    assert!(
        ui.views.height() > 0,
        "the first Esc arms the rewind and leaves the strip"
    );
    assert!(ui.esc_armed());
    assert!(!ui.rewinding);
    assert!(
        ui.input.is_blank(),
        "the prompt stays in the transcript until the confirm"
    );
    terminal.draw(|f| ui.draw(f)).unwrap();
    let armed = buffer_text(terminal.backend().buffer());
    assert!(armed.contains(hint::ESC_ARMED), "{armed}");

    ui.handle_key(esc());

    assert!(ui.rewinding, "the confirm rewinds");
    assert!(!ui.input.is_blank(), "the confirm restores the prompt");
    assert!(
        ui.views.height() > 0,
        "rewinding does not dismiss the strip"
    );
    ui.app.shutdown().await;
}

#[tokio::test]
async fn an_expired_esc_arm_starts_over() {
    let root = tempdir::TempDir::new("oven-ui-esc-expired").unwrap();
    let mut ui = finished_turn_ui(&root).await;

    ui.handle_key(esc());
    ui.esc_confirm = Some((Instant::now() - Duration::from_millis(1), EscAction::Rewind));
    ui.expire_esc_confirm();
    assert!(!ui.esc_armed(), "the window closed in between");
    ui.handle_key(esc());

    assert!(!ui.rewinding, "the late press is too late to rewind");
    assert!(ui.esc_armed(), "it only armed the next pair");
    ui.app.shutdown().await;
}

#[tokio::test]
async fn any_other_key_drops_the_esc_arm() {
    let root = tempdir::TempDir::new("oven-ui-esc-interrupted").unwrap();
    let mut ui = finished_turn_ui(&root).await;

    ui.handle_key(esc());
    ui.handle_key(key(KeyCode::Char('x'), KeyModifiers::NONE));
    ui.handle_key(esc());

    assert!(!ui.rewinding, "typing broke the pair apart");
    assert!(ui.esc_armed(), "the second Esc is a first press again");
    ui.app.shutdown().await;
}

#[tokio::test]
async fn queued_text_waits_for_the_esc_confirm() {
    let root = tempdir::TempDir::new("oven-ui-esc-queue").unwrap();
    let mut ui = test_ui(&root).await;
    ui.state.busy = true;
    let id = InputId::next();
    let mut state = ui.app.state();
    state.queued_inputs = Arc::new(vec![QueuedInputView {
        id,
        label: TEST_ANSWER.into(),
        deferred: true,
        delivery: None,
    }]);
    ui.state_rx = watch::channel(state).1;
    ui.handle_key(esc());
    assert!(ui.outbox.is_empty());
    assert!(ui.esc_armed());
    ui.handle_key(esc());
    assert!(
        matches!(ui.outbox.as_slice(), [Outbox::Command(Command::Withdraw {id:target})] if *target==id)
    );
    ui.app.shutdown().await;
}

#[tokio::test]
async fn a_confirmed_rewind_is_sent_on_the_next_flush() {
    let root = tempdir::TempDir::new("oven-ui-rewind-sent").unwrap();
    let mut ui = finished_turn_ui(&root).await;
    ui.handle_key(esc());
    ui.handle_key(esc());
    assert!(matches!(
        ui.outbox.as_slice(),
        [Outbox::Command(Command::Rewind)]
    ));

    ui.flush_outbox().await;

    assert!(ui.outbox.is_empty(), "the rewind is sent once");
    assert!(ui.rewinding, "Esc stays blocked until `Rewound` arrives");
    ui.app.shutdown().await;
}

#[test]
fn a_rewind_the_runtime_never_receives_unblocks_esc() {
    let root = tempdir::TempDir::new("oven-ui-rewind-closed").unwrap();
    // Dropping the runtime that opened the app drops its inbox receiver.
    let app = current_thread_runtime().block_on(test_app(&root));
    current_thread_runtime().block_on(async {
        let mut ui = Ui::new(app);
        ui.rewinding = true;
        ui.outbox.push(Outbox::Command(Command::Rewind));

        ui.flush_outbox().await;

        assert!(ui.outbox.is_empty());
        assert!(
            !ui.rewinding,
            "no `Rewound` will arrive, so Esc must not stay blocked"
        );
    });
}

#[tokio::test]
async fn a_slash_prefix_cannot_open_a_completion_over_the_question() {
    let root = tempdir::TempDir::new("oven-ui-completion").unwrap();
    let mut ui = test_ui(&root).await;
    ui.prompt = Some(answering_prompt());

    for letter in ['/', 'm', 'o'] {
        ui.handle_key(key(KeyCode::Char(letter), KeyModifiers::NONE));
    }
    assert_eq!(
        ui.input.overlay(),
        Overlay::None,
        "a typed answer must not complete into a command"
    );

    ui.handle_key(key(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(ui.input.overlay(), Overlay::None);
    ui.app.shutdown().await;
}

fn thought_event(id: oven_app::AgentId, text: &str) -> Arc<AppEvent> {
    Arc::new(AppEvent::agent(AgentEventEnvelope {
        agent_id: id,
        turn_id: TurnId(1),
        at: 0,
        elapsed_ms: 0,
        event: AgentEvent::Stream(oven_app::StreamEvent::ThinkingDelta { text: text.into() }),
    }))
}

#[tokio::test]
async fn a_clean_idle_screen_sleeps_until_work_or_a_deadline() {
    let root = tempdir::TempDir::new("oven-ui-idle").unwrap();
    let mut ui = test_ui(&root).await;
    assert!(!ui.needs_tick());
    ui.state.busy = true;
    assert!(ui.needs_tick());
    ui.state.agents = 1;
    ui.disconnected();
    assert!(!ui.needs_tick());
    ui.status.set_reply("queued".into());
    assert!(ui.needs_tick());
    ui.status.clear_reply();
    ui.esc_confirm = Some((Instant::now(), EscAction::Rewind));
    assert!(ui.needs_tick());
    assert!(ui.expire_esc_confirm());
    assert!(!ui.needs_tick());
    ui.app.shutdown().await;
}

#[tokio::test]
async fn batches_preserve_thought_order_and_agent_boundaries() {
    let root = tempdir::TempDir::new("oven-ui-batch").unwrap();
    let mut ui = test_ui(&root).await;
    let main = ui.views.main_id();
    let child = running("child");
    ui.views.mirror(std::slice::from_ref(&child));
    let events = [
        thought_event(main, "one"),
        thought_event(main, "二"),
        thought_event(child.id, "separate"),
        thought_event(main, "three"),
    ];
    ui.apply_batch(&events);
    let mut terminal = Terminal::new(TestBackend::new(80, 16)).unwrap();
    terminal.draw(|f| ui.draw(f)).unwrap();
    let screen = buffer_text(terminal.backend().buffer());
    assert!(screen.contains("one二three"), "{screen}");
    assert!(!screen.contains("separate"));
    ui.views.focus(child.id);
    terminal.draw(|f| ui.draw(f)).unwrap();
    assert!(buffer_text(terminal.backend().buffer()).contains("separate"));
    ui.app.shutdown().await;
}

fn apply_layout_events(ui: &mut Ui, events: &[Arc<AppEvent>], batch: usize) {
    for group in events.chunks(batch) {
        if batch == 1 {
            ui.apply_event(&group[0]);
        } else {
            ui.apply_batch(group);
        }
    }
}

#[tokio::test]
#[ignore = "manual timing of a backlog of thinking deltas"]
async fn bench_event_loop_layout() {
    let root = tempdir::TempDir::new("oven-ui-layout").unwrap();
    let mut ui = test_ui(&root).await;
    let events = vec![thought_event(ui.views.main_id(), "test "); 4096];
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    for batch in [1, EVENT_BATCH] {
        let mut samples = Vec::new();
        for _ in 0..7 {
            ui.transcript = Transcript::new();
            terminal.draw(|f| ui.draw(f)).unwrap();
            let start = Instant::now();
            apply_layout_events(&mut ui, &events, batch);
            samples.push(start.elapsed());
            terminal.draw(|f| ui.draw(f)).unwrap();
            assert!(buffer_text(terminal.backend().buffer()).contains("test test"));
        }
        samples.sort();
        eprintln!("4096 deltas, batch {batch}: {:?}", samples[3]);
    }
    ui.app.shutdown().await;
}

#[tokio::test]
async fn image_inputs_stay_together_when_queued_and_support_empty_captions() {
    let root = tempdir::TempDir::new("oven-ui-images").unwrap();
    let mut ui = test_ui(&root).await;
    let image = oven_app::images::from_rgba(1, 1, vec![255; 4]).unwrap();
    ui.finish_images(Ok(vec![image.clone()]));
    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert!(!ui.input.has_attachments());
    assert_eq!(
        pop_input(&mut ui),
        Input::Images {
            text: String::new(),
            images: vec![image.clone()]
        }
    );
    ui.state.busy = true;
    ui.finish_images(Ok(vec![image.clone()]));
    ui.input.paste("look");
    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    let Some(Outbox::Command(Command::Schedule { input, .. })) = ui.outbox.pop() else {
        panic!()
    };
    assert_eq!(
        input,
        Input::Images {
            text: "look".into(),
            images: vec![image]
        }
    );
    ui.app.shutdown().await;
}

#[tokio::test]
async fn image_attach_accepts_spaces_and_detach_is_local() {
    let root = tempdir::TempDir::new("oven-ui-attach").unwrap();
    let mut ui = test_ui(&root).await;
    let image = oven_app::images::from_rgba(2, 1, vec![32; 8]).unwrap();
    std::fs::write(root.path().join("two words.png"), image.read().unwrap()).unwrap();
    ui.input.set_text("/attach two words.png");
    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    let imported = ui.importing.take().unwrap().await.unwrap();
    ui.finish_images(imported);
    assert_eq!(ui.input.images().cloned().collect::<Vec<_>>(), vec![image]);
    ui.input.paste("/detach 1");
    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert!(!ui.input.has_attachments() && ui.outbox.is_empty());
    ui.app.shutdown().await;
}

#[tokio::test]
async fn pasted_files_preview_and_delete_without_leaving_draft_files() {
    use oven_app::images::{ClipboardImages, from_rgba};

    let root = tempdir::TempDir::new("oven-paste-files").unwrap();
    let mut ui = test_ui(&root).await;
    let first = from_rgba(2, 1, vec![80; 8]).unwrap();
    let second = from_rgba(1, 1, vec![25; 4]).unwrap();
    let paths = vec![
        root.path().join("one.PNG"),
        root.path().join("two words.png"),
    ];
    for (path, image) in paths.iter().zip([&first, &second]) {
        std::fs::write(path, image.read().unwrap()).unwrap();
    }
    let files = ClipboardImages::from_paths(paths.clone()).unwrap();
    ui.input.paste("比较");
    ui.finish_images(files.load());
    assert!(ui.input.images().eq([&first, &second]));
    let draft = Arc::downgrade(&ui.input.images().next().unwrap().read().unwrap());

    // The limit is checked before any image in an overflowing batch is inserted.
    ui.finish_images(Ok(vec![second.clone(); 3]));
    assert!(ui.input.images().eq([&first, &second]));
    ui.handle_key(key(KeyCode::Left, KeyModifiers::NONE));
    assert_eq!(ui.input.image_near_cursor(), Some(&first));
    ui.handle_key(key(KeyCode::Char('p'), KeyModifiers::ALT));
    ui.preview = Some(ui.preview_task.take().unwrap().await.unwrap().unwrap());
    let mut terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
    terminal.draw(|f| ui.draw(f)).unwrap();
    assert!(buffer_text(terminal.backend().buffer()).contains("Preview"));
    ui.handle_term_event(crossterm::event::Event::Key(key(
        KeyCode::Esc,
        KeyModifiers::NONE,
    )))
    .unwrap();
    assert!(ui.preview.is_none());
    ui.handle_key(key(KeyCode::Backspace, KeyModifiers::NONE));
    assert!(draft.upgrade().is_none());
    assert!(ui.input.images().eq([&second]));
    ui.handle_key(key(KeyCode::Delete, KeyModifiers::NONE));
    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(pop_input(&mut ui), Input::Chat("比较".into()));
    for (path, image) in paths.iter().zip([first, second]) {
        assert_eq!(std::fs::read(path).unwrap(), image.read().unwrap().as_ref());
    }
    ui.app.shutdown().await;
}

#[tokio::test]
async fn deleting_an_inline_image_only_sends_the_remaining_attachments() {
    let root = tempdir::TempDir::new("oven-ui-delete-image").unwrap();
    let mut ui = test_ui(&root).await;
    let first = oven_app::images::from_rgba(1, 1, vec![20; 4]).unwrap();
    let second = oven_app::images::from_rgba(1, 1, vec![80; 4]).unwrap();
    ui.input.paste("literal [image] [clipboard]");
    ui.finish_images(Ok(vec![first]));
    ui.finish_images(Ok(vec![second.clone()]));
    ui.handle_key(key(KeyCode::Left, KeyModifiers::NONE));
    ui.handle_key(key(KeyCode::Backspace, KeyModifiers::NONE));
    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(
        pop_input(&mut ui),
        Input::Images {
            text: "literal [image] [clipboard]".into(),
            images: vec![second.clone()]
        }
    );
    ui.input.paste("only text");
    ui.finish_images(Ok(vec![second]));
    ui.handle_key(key(KeyCode::Backspace, KeyModifiers::NONE));
    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(pop_input(&mut ui), Input::Chat("only text".into()));
    ui.app.shutdown().await;
}

#[tokio::test]
async fn plugin_review_shortcut_requires_enter_and_preserves_the_snapshot() {
    let root = tempdir::TempDir::new("oven-ui-plugin").unwrap();
    let mut ui = test_ui(&root).await;
    ui.review = Some(Arc::new(oven_app::PluginReview {
        display_only: false,
        text: "review.js".into(),
        action: Some("enable review 123456abcdef".into()),
    }));
    ui.handle_key(key(KeyCode::Char('y'), KeyModifiers::CONTROL));
    assert!(ui.outbox.is_empty());
    assert!(!ui.input.is_blank());
    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert!(
        matches!(ui.outbox.as_slice(),[Outbox::Quiet(Input::Slash{name,args,..}) | Outbox::Command(Command::Submit{input:Input::Slash{name,args,..}})] if name=="plugins" && args=="enable review 123456abcdef")
    );
    ui.app.shutdown().await;
}

#[tokio::test]
async fn live_workflow_label_tracks_the_app_snapshot() {
    let root = tempdir::TempDir::new("oven-ui-stage").unwrap();
    let mut ui = test_ui(&root).await;
    let mut terminal = Terminal::new(TestBackend::new(60, 10)).unwrap();
    let (tx, rx) = tokio::sync::watch::channel(ui.app.state());
    ui.state_rx = rx;
    tx.send_modify(|s| s.plugin_status = Arc::new([("loop".into(), "Review 4".into())].into()));
    terminal.draw(|f| ui.draw(f)).unwrap();
    assert!(row_containing(terminal.backend().buffer(), "loop · Review 4").is_some());
    tx.send_modify(|s| s.plugin_status = Default::default());
    terminal.draw(|f| ui.draw(f)).unwrap();
    assert!(row_containing(terminal.backend().buffer(), "Review 4").is_none());
    ui.app.shutdown().await;
}

#[tokio::test]
async fn customized_shortcuts_follow_input_scope_and_keep_prompt_enter() {
    let root = tempdir::TempDir::new("oven-keys").unwrap();
    let mut ui = test_ui(&root).await;
    ui.apply_keymap(
        Keymap::parse(
            Client::Tui,
            r#"[tui]
"mode.next"=["f6"]
"composer.send"=["f7"]
"composer.newline"=["enter"]
"image.preview"=[]
"#,
        )
        .unwrap(),
    );
    use oven_app::AgentMode::{Agent, Ask, Plan, Ptc};
    // A host may only offer Agent, and older servers also list policies.
    let (tx, rx) = tokio::sync::watch::channel(ui.app.state());
    ui.state_rx = rx;
    tx.send_modify(|s| s.modes = Arc::new(vec![Agent, Ask, Plan]));
    ui.handle_key(key(KeyCode::F(6), KeyModifiers::NONE));
    assert_eq!(ui.state.mode, Agent);
    assert!(ui.outbox.is_empty());

    tx.send_modify(|s| s.modes = Arc::new(vec![Agent, Ask, Plan, Ptc]));
    ui.handle_key(key(KeyCode::BackTab, KeyModifiers::NONE));
    assert_eq!(ui.state.mode, Agent);
    let mut terminal = Terminal::new(TestBackend::new(88, 8)).unwrap();
    terminal.draw(|f| ui.draw(f)).unwrap();
    let screen = buffer_text(terminal.backend().buffer());
    assert!(
        screen.contains("F7 send") && screen.contains("F6 mode"),
        "{screen}"
    );
    ui.handle_key(key(KeyCode::F(6), KeyModifiers::NONE));
    assert_eq!(ui.state.mode, Ptc);
    ui.input.set_text("hello");
    ui.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert!(!ui.input.is_blank());
    assert_eq!(ui.input.height(80), 4);
    ui.handle_key(key(KeyCode::F(7), KeyModifiers::NONE));
    assert!(ui.input.is_blank());
    assert!(matches!(
        ui.outbox.last(),
        Some(Outbox::Command(Command::Submit { .. }))
    ));
    ui.prompt = Some(answering_prompt());
    ui.handle_key(key(KeyCode::F(7), KeyModifiers::NONE));
    assert!(ui.prompt.is_some());
    ui.app.shutdown().await;
}
