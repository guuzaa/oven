//! Drive the real keyboard handlers and frame layout without a TTY.
//! Keep the outbox local so scenarios never execute the commands they type.
use super::*;
use crossterm::event::KeyCode::{Char, Down, Enter, Esc, Tab, Up};

struct Screen {
    ui: Ui,
    terminal: Terminal<TestBackend>,
    _root: tempdir::TempDir,
}

impl Screen {
    async fn new(width: u16, height: u16) -> Self {
        let root = tempdir::TempDir::new("oven-screen").unwrap();
        let mut screen = Self {
            ui: test_ui(&root).await,
            terminal: Terminal::new(TestBackend::new(width, height)).unwrap(),
            _root: root,
        };
        screen.draw();
        screen
    }

    fn draw(&mut self) {
        self.terminal.draw(|frame| self.ui.draw(frame)).unwrap();
    }

    fn resize(&mut self, width: u16, height: u16) {
        self.terminal.backend_mut().resize(width, height);
        self.draw();
    }

    fn press(&mut self, code: KeyCode) {
        assert!(!self.ui.handle_key(key(code, KeyModifiers::NONE)));
        self.draw();
    }

    fn type_text(&mut self, text: &str) {
        for ch in text.chars() {
            self.press(Char(ch));
        }
    }

    fn paste(&mut self, text: &str) {
        self.ui
            .handle_term_event(crossterm::event::Event::Paste(text.into()))
            .unwrap();
        self.draw();
    }

    fn text(&self) -> String {
        buffer_text(self.terminal.backend().buffer())
    }

    #[track_caller]
    fn shows(&self, expected: &str) {
        let text = self.text();
        assert!(text.contains(expected), "missing {expected:?}\n{text}");
    }

    #[track_caller]
    fn selected(&self) -> String {
        let text = self.text();
        let mut rows = text.lines().filter_map(|line| line.strip_prefix("▸ "));
        let row = rows
            .next()
            .unwrap_or_else(|| panic!("no selection\n{text}"));
        assert!(rows.next().is_none(), "multiple selections\n{text}");
        row.split_whitespace().next().unwrap().to_owned()
    }
}

#[tokio::test]
async fn slash_selection_survives_wrap_resize_and_completion() {
    let mut screen = Screen::new(80, 24).await;
    screen.shows("/ commands · @ files");
    screen.press(Char('/'));
    let first = screen.selected();
    screen.press(Up);
    let last = screen.selected();
    assert_ne!(last, first);
    for (width, height) in [(60, 6), (26, 5), (80, 24)] {
        screen.resize(width, height);
        assert_eq!(screen.selected(), last);
    }
    screen.press(Down);
    assert_eq!(screen.selected(), first);
    screen.resize(26, 5);
    screen.shows("enter fill · esc close");
    screen.resize(26, 6);
    screen.press(Down);
    screen.shows("enter fill · esc close");
    let command = screen.selected();
    screen.press(Enter);
    screen.shows(&format!("› {command} "));
    screen.shows("enter run · esc close");
    screen.press(Esc);
    screen.shows(&format!("› {command} "));
    assert!(!screen.text().contains("▸ "));
    assert!(screen.ui.outbox.is_empty());
    screen.ui.app.shutdown().await;
}

#[tokio::test]
async fn setup_shows_the_preselected_provider_and_masks_the_key() {
    let mut screen = Screen::new(48, 8).await;
    screen.type_text("/setup");
    screen.press(Enter);
    screen.shows("▸ keep current");
    let count = 9 + oven_app::config::CONNECTION_PRESETS.len();
    screen.shows(&format!("{count}/{count}"));
    screen.shows("Pay-as-you-go");
    screen.shows("enter select");
    screen.press(Down);
    screen.shows("▸ openai");
    screen.press(Enter);
    screen.shows("enter an API key · esc back");
    screen.press(Enter);
    screen.shows("api_key · required");
    screen.paste("dummy-key");
    screen.shows("*********");
    screen.shows("enter save · esc back");
    assert!(!screen.text().contains("dummy-key"));
    screen.press(Esc);
    screen.shows("choose a provider");
    assert!(!screen.text().contains("*********"));
    screen.ui.app.shutdown().await;
}

#[tokio::test]
async fn file_completion_inserts_the_visible_path_after_a_multilingual_draft() {
    let mut screen = Screen::new(48, 7).await;
    screen.ui.input = screen
        .ui
        .input
        .with_files((0..10).map(|n| format!("src/item{n}.rs")));
    screen.type_text("检查 @item");
    screen.press(Up);
    screen.shows("10/10");
    let path = screen.selected();
    screen.press(Tab);
    screen.shows(&format!("› 检查 {path}"));
    assert!(!screen.text().contains("▸ "));
    assert!(screen.ui.outbox.is_empty());
    screen.ui.app.shutdown().await;
}

#[tokio::test]
async fn model_and_effort_navigation_keep_focus_in_one_visible_row() {
    let mut screen = Screen::new(60, 6).await;
    let mut levels = screen.ui.state_rx.borrow().levels.clone();
    levels.models = (0..9)
        .map(|n| oven_app::ModelChoice {
            supports_vision: None,
            id: format!("model-{n}"),
            provider: "mock".into(),
            effort_support: oven_llm::EffortSupport::Unknown,
        })
        .collect();
    screen.ui.input.sync(&levels);
    screen.type_text("/model");
    screen.press(Enter);
    screen.press(Up);
    screen.shows("▸ model-8");
    screen.shows("9/9");
    screen.press(Enter);
    screen.shows("enter apply");
    screen.press(Up);
    screen.shows("Maximum reasoning effort");
    screen.press(Esc);
    screen.shows("▸ model-8");
    screen.paste("missing");
    screen.shows("› /model missing");
    screen.shows("no matching models");
    assert!(!screen.text().contains("enter select"));
    screen.ui.app.shutdown().await;
}

#[tokio::test]
async fn answering_a_question_keeps_slash_text_out_of_the_command_menu() {
    let mut screen = Screen::new(32, 12).await;
    screen.ui.state.busy = true;
    screen.ui.prompt = Some(OverlayPrompt::Question {
        request_id: UserRequestId(1),
        popup: QuestionPrompt::new(TEST_QUESTION.into(), Vec::new()),
    });
    screen.draw();
    screen.shows("enter answer · esc skip");
    screen.press(Enter);
    screen.type_text("/clear");
    screen.shows("enter send · esc back");
    assert!(!screen.text().contains("▸ /clear"));
    screen.press(Enter);
    screen.shows("esc ×2 cancel · enter queue");
    assert!(matches!(
        screen.ui.outbox.as_slice(),
        [Outbox::Command(Command::Respond { .. })]
    ));
    screen.ui.app.shutdown().await;
}

#[tokio::test]
async fn rejecting_an_approval_after_resize_preserves_the_draft() {
    use crate::widgets::choice_popup::ChoicePopup;
    use oven_app::{ApprovalDecision, UserResponse};

    let mut screen = Screen::new(64, 14).await;
    screen.type_text("keep my draft");
    screen.ui.prompt = Some(OverlayPrompt::Approval {
        request_id: UserRequestId(9),
        popup: ChoicePopup::approval("example", "change a file"),
    });
    screen.draw();
    screen.shows("▸ Reject");
    assert!(!screen.text().contains("keep my draft"));
    screen.paste("ignored");
    screen.ui.handle_key(key(Char('y'), KeyModifiers::CONTROL));
    assert!(screen.ui.outbox.is_empty());
    screen.resize(28, 7);
    screen.shows("▸ Reject");
    screen.press(Enter);
    screen.shows("› keep my draft");
    assert!(!screen.text().contains("ignored"));
    assert!(matches!(
        screen.ui.outbox.as_slice(),
        [Outbox::Command(Command::Respond {
            request_id: UserRequestId(9),
            response: UserResponse::Approval(ApprovalDecision::Rejected),
        })]
    ));
    screen.ui.app.shutdown().await;
}

#[tokio::test]
async fn model_picker_displays_effective_limits() {
    let root = tempdir::TempDir::new("oven-model-picker").unwrap();
    let mut config = test_config();
    let provider = config.providers.get_mut(TEST_PROVIDER).unwrap();
    provider.model = Some("example".into());
    provider.models.insert(
        "example".into(),
        oven_models::ModelMetadata {
            context_window: Some(32000),
            max_output_tokens: Some(8192),
            ..Default::default()
        },
    );
    let app = test_app_with_config(&root, config).await;
    let mut state = app.watch_state();
    tokio::time::timeout(
        Duration::from_secs(3),
        state.wait_for(|s| !s.levels.models.is_empty()),
    )
    .await
    .unwrap()
    .unwrap();
    let mut screen = Screen {
        ui: Ui::new(app),
        terminal: Terminal::new(TestBackend::new(90, 20)).unwrap(),
        _root: root,
    };
    screen.type_text("/model");
    screen.press(Enter);
    assert!(screen.ui.requested_model_catalog(Overlay::Slash));
    screen.shows("ctx 32000 · out 8192");
    screen.press(Down);
    assert!(!screen.ui.requested_model_catalog(Overlay::Model));
    screen.press(Esc);
    screen.ui.app.shutdown().await;
}

#[tokio::test]
async fn a_question_keeps_its_own_reply_across_back_and_resume() {
    let mut screen = Screen::new(48, 12).await;
    screen.type_text("原来的草稿");
    screen.ui.prompt = Some(OverlayPrompt::Question {
        request_id: UserRequestId(8),
        popup: QuestionPrompt::new(TEST_QUESTION.into(), Vec::new()),
    });
    screen.press(Enter);
    screen.shows("answer…");
    assert!(!screen.text().contains("原来的草稿"));
    screen.paste("!hello @world");
    screen.press(Esc);
    screen.shows("▸ Answer…");
    screen.press(Enter);
    screen.shows("› !hello @world");
    screen.press(Enter);
    screen.shows("› 原来的草稿");
    assert!(matches!(screen.ui.outbox.as_slice(),
        [Outbox::Command(Command::Respond {
            response: UserResponse::Answer(AnswerResponse::Answered {answer}), ..
        })] if answer == "!hello @world"
    ));
    screen.ui.app.shutdown().await;
}

#[tokio::test]
async fn a_short_terminal_keeps_the_tool_and_choices_visible_over_a_viewer() {
    use crate::widgets::choice_popup::ChoicePopup;
    let mut screen = Screen::new(22, 6).await;
    let agent = running("alpha");
    screen.ui.views.mirror(std::slice::from_ref(&agent));
    screen.ui.views.focus(agent.id);
    screen.ui.prompt = Some(OverlayPrompt::Approval {
        request_id: UserRequestId(9),
        popup: ChoicePopup::approval("bash", "one\ntwo\nthree"),
    });
    for (width, height) in [(22, 6), (26, 5), (28, 7)] {
        screen.resize(width, height);
        screen.shows("bash");
        screen.shows("1–1/3");
        screen.shows("▸ Reject");
        screen.shows("y approve · n reject");
    }
    screen.press(KeyCode::PageDown);
    screen.shows("two");
    screen.shows("▸ Reject");
    screen.press(Enter);
    screen.shows("esc back");
    screen.ui.app.shutdown().await;
}

#[tokio::test]
async fn escape_describes_the_action_and_only_confirms_the_same_queue_entry() {
    let mut screen = Screen::new(80, 12).await;
    screen.shows("alt-enter newline");
    assert!(!screen.text().contains("esc ×2 rewind turn"));
    screen.ui.state.busy = true;
    for (send, expected) in [("enter", "enter queue"), ("f7", "F7 queue")] {
        let source = format!("[tui]\n'composer.send'=['{send}']");
        screen
            .ui
            .apply_keymap(Keymap::parse(Client::Tui, &source).unwrap());
        let mut state = screen.ui.app.state();
        state.queued_inputs = Arc::new(vec![QueuedInputView {
            id: InputId::next(),
            label: "draft".into(),
            deferred: true,
            delivery: None,
        }]);
        screen.ui.state_rx = watch::channel(state).1;
        screen.draw();
        screen.shows(hint::WITHDRAW);
        screen.shows(expected);
        screen.press(Esc);
        screen.shows(hint::WITHDRAW_ARMED);
        assert!(screen.ui.outbox.is_empty());
    }
    screen.ui.state_rx = screen.ui.app.watch_state();
    screen.press(Esc);
    screen.shows("esc again to cancel");
    assert!(screen.ui.outbox.is_empty());
    screen.ui.app.shutdown().await;
}

#[tokio::test]
async fn setup_keeps_the_end_of_a_long_url_in_view_and_restores_it_on_back() {
    let mut screen = Screen::new(28, 8).await;
    screen.type_text("/setup");
    screen.press(Enter);
    screen.type_text("custom");
    screen.press(Enter);
    screen.type_text("my-proxy");
    screen.press(Enter);
    screen.paste("https://my-proxy.example.org/gateway/v1");
    screen.shows("/gateway/v1");
    screen.press(Enter);
    screen.press(Down);
    screen.press(Enter);
    screen.press(Esc);
    screen.shows("▸ responses");
    screen.press(Esc);
    screen.shows("/gateway/v1");
    screen.press(Esc);
    screen.shows("› my-proxy");
    screen.ui.app.shutdown().await;
}

fn write_archive_page(segment: u32, page: u32, messages: &[oven_llm::Message]) {
    let dir = oven_app::dirs::sessions_dir()
        .unwrap()
        .join(format!("example.assets/contexts/{segment}"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("last"), page.to_le_bytes()).unwrap();
    let records = messages
        .iter()
        .map(|m| serde_json::to_string(m).unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(dir.join(page.to_string()), records).unwrap();
}

impl Screen {
    async fn load_page(&mut self) {
        let read = self
            .ui
            .archive
            .pending
            .as_mut()
            .expect("expected a page read");
        let result = (&mut read.task).await;
        self.ui.finish_archive(result);
        self.draw();
    }

    fn click_archive(&mut self, label: &str) {
        use crossterm::event::{Event, MouseButton, MouseEvent, MouseEventKind};
        let row = self
            .text()
            .lines()
            .position(|line| line.contains(label))
            .unwrap();
        for kind in [
            MouseEventKind::Down(MouseButton::Left),
            MouseEventKind::Up(MouseButton::Left),
        ] {
            self.ui
                .handle_term_event(Event::Mouse(MouseEvent {
                    kind,
                    column: 4,
                    row: row as u16,
                    modifiers: KeyModifiers::NONE,
                }))
                .unwrap();
        }
        self.draw();
    }
}

fn compacted_state(ui: &Ui) -> AppState {
    let mut state = ui.app.state();
    state.levels.session.id = Some("example".into());
    state.levels.session.persisted = true;
    state.levels.session.archive = Some(oven_app::ContextArchive {
        segments: 2,
        first_prompt: "first".into(),
    });
    state.history = vec![oven_app::HistoryEntry {
        message: Arc::new(oven_llm::Message::user_text("preamble\n\nlatest summary")),
        timestamp: 1,
        model: None,
        thinking_ms: None,
    }]
    .into();
    state
}

#[tokio::test]
async fn archive_navigation_with_mouse_keyboard_and_resume() {
    if !run_in_private_home(
        "runtime::ui::ui_test::scenarios::archive_navigation_with_mouse_keyboard_and_resume",
    ) {
        return;
    }
    use oven_llm::Message;
    let mut screen = Screen::new(90, 38).await;
    let state = compacted_state(&screen.ui);
    write_archive_page(
        1,
        0,
        &[
            Message::user_text("first"),
            Message::assistant_text("first answer"),
        ],
    );
    write_archive_page(
        1,
        1,
        &[
            Message::user_text("second"),
            Message::assistant_text("second answer"),
        ],
    );
    write_archive_page(
        2,
        0,
        &[
            Message::user_text("preamble\n\nfirst summary"),
            Message::user_text("third"),
            Message::assistant_text("third answer"),
        ],
    );
    let (_tx, rx) = watch::channel(state.clone());
    screen.ui.state_rx = rx;
    screen.ui.reload_history();
    screen.draw();
    screen.shows("Context compacted");
    assert!(!screen.text().contains("latest summary"));
    screen.load_page().await;
    screen.shows("third answer");
    assert!(!screen.ui.transcript.can_rewind());
    assert_eq!(screen.ui.transcript.rewind_text(), None);
    screen.click_archive("Context compacted");
    screen.shows("first summary");
    screen.press(KeyCode::F(4));
    assert!(!screen.text().contains("first summary"));
    screen.click_archive("Earlier messages");
    screen.load_page().await;
    screen.shows("second answer");
    assert!(!screen.text().contains("third answer"));
    screen.press(KeyCode::F(2));
    screen.resize(64, 36);
    screen.load_page().await;
    screen.shows("first answer");
    screen.shows("Beginning of conversation");
    screen.ui.restore_history(true);
    screen.draw();
    screen.shows("first answer");
    screen.press(KeyCode::F(3));
    screen.load_page().await;
    screen.shows("second answer");
    screen.click_archive("Newer messages");
    screen.load_page().await;
    screen.shows("third answer");
    screen.ui.transcript.start_user_turn("active prompt");
    screen.draw();
    assert_eq!(
        screen.ui.transcript.rewind_text().as_deref(),
        Some("active prompt")
    );
    screen.press(KeyCode::PageUp);
    screen.shows("third answer");
    screen.press(KeyCode::End);
    screen.shows("active prompt");
    screen.ui.app.shutdown().await;
}

#[tokio::test]
async fn archive_image_preview_uses_only_the_displayed_page() {
    if !run_in_private_home(
        "runtime::ui::ui_test::scenarios::archive_image_preview_uses_only_the_displayed_page",
    ) {
        return;
    }
    use oven_llm::{ContentBlock, ImageSource, Message};
    let mut screen = Screen::new(90, 38).await;
    let (_tx, rx) = watch::channel(compacted_state(&screen.ui));
    screen.ui.state_rx = rx;
    let assets = oven_app::dirs::sessions_dir()
        .unwrap()
        .join("example.assets/contexts/2/images.assets");
    std::fs::create_dir_all(&assets).unwrap();
    let image_message = |width| {
        let image = oven_app::images::from_rgba(width, 1, vec![70; width as usize * 4]).unwrap();
        std::fs::write(
            assets.join(format!("{}.png", image.id)),
            image.read().unwrap(),
        )
        .unwrap();
        Message::user(vec![ContentBlock::Image {
            source: ImageSource::Asset(image),
        }])
    };
    write_archive_page(1, 0, &[Message::user_text("oldest")]);
    write_archive_page(
        2,
        0,
        &[
            Message::user_text("preamble\n\nprevious"),
            image_message(1),
            Message::assistant_text("first reply"),
            image_message(2),
            Message::assistant_text("second reply"),
        ],
    );
    screen.ui.reload_history();
    screen.draw();
    let area = screen.ui.transcript.area;
    assert!(
        screen
            .ui
            .transcript
            .archive_click(area.x, area.bottom() - 1)
            .is_none()
    );
    screen.load_page().await;
    screen.shows("/preview archive 1");
    screen.shows("/preview archive 2");
    screen.ui.restore_history(true);
    screen.draw();
    assert_eq!(screen.ui.transcript.archive_image(1).unwrap().width, 2);
    assert!(screen.ui.image_action("/preview archive 2", false));
    screen
        .ui
        .preview_task
        .take()
        .unwrap()
        .await
        .unwrap()
        .unwrap();
    screen.press(KeyCode::F(2));
    screen.load_page().await;
    assert!(screen.ui.transcript.archive_image(0).is_none());
    assert!(screen.ui.image_action("/preview archive 1", false));
    assert!(screen.ui.preview_task.is_none());
    screen.ui.app.shutdown().await;
}

#[tokio::test]
async fn archive_retry_preserves_preflight_and_ignores_a_stale_page() {
    if !run_in_private_home(
        "runtime::ui::ui_test::scenarios::archive_retry_preserves_preflight_and_ignores_a_stale_page",
    ) {
        return;
    }
    let mut screen = Screen::new(82, 34).await;
    let (tx, rx) = watch::channel(compacted_state(&screen.ui));
    screen.ui.state_rx = rx;
    screen
        .ui
        .push_submitted(&Input::Chat("pending question".into()));
    screen
        .ui
        .apply_event(&AppEvent::new(AppEventKind::HistoryChanged {
            reason: oven_app::HistoryChangeReason::Compacted,
        }));
    screen.ui.apply_event(&AppEvent::compaction(
        oven_app::CompactionEvent::Completed {
            before_tokens: 100,
            after_tokens: 10,
        },
    ));
    screen.draw();
    screen.shows("pending question");
    screen.press(KeyCode::PageUp);
    screen.load_page().await;
    screen.shows("Cannot read archived messages");
    assert!(screen.ui.archive.pending.is_none());
    write_archive_page(
        2,
        0,
        &[
            oven_llm::Message::user_text("preamble\n\nold summary"),
            oven_llm::Message::assistant_text("restored answer"),
        ],
    );
    screen.press(KeyCode::F(2));
    screen.load_page().await;
    screen.shows("restored answer");
    assert_eq!(screen.text().matches("pending question").count(), 1);
    assert_eq!(
        screen.ui.transcript.rewind_text().as_deref(),
        Some("pending question")
    );
    write_archive_page(1, 0, &[oven_llm::Message::user_text("stale page")]);
    screen.press(KeyCode::F(2));
    tx.send_modify(|state| state.levels.session.id = Some("other".into()));
    screen.load_page().await;
    assert!(!screen.text().contains("stale page"));
    screen.ui.app.shutdown().await;
}

#[tokio::test]
async fn read_only_archive_resumes_and_follows_the_writer() {
    if !run_in_private_home(
        "runtime::ui::ui_test::scenarios::read_only_archive_resumes_and_follows_the_writer",
    ) {
        return;
    }
    use oven_llm::Message;
    let root = tempdir::TempDir::new("tui-reader").unwrap();
    write_archive_page(
        1,
        0,
        &[
            Message::user_text("old prompt"),
            Message::assistant_text("old reply"),
        ],
    );
    let dir = oven_app::dirs::sessions_dir().unwrap();
    let header = serde_json::json!({
        "type":"session_meta","format_version":3,"root":root.path(),"created_at":1,
        "archive":{"segments":1,"first_prompt":"old prompt"}
    });
    let summary = serde_json::to_string(&Message::user_text("preamble\n\nsaved summary")).unwrap();
    std::fs::write(dir.join("example.jsonl"), format!("{header}\n{summary}\n")).unwrap();
    let builder =
        oven_app::AppBuilder::new(root.path()).with_trace_mode(oven_app::trace::TraceMode::Quiet);
    let writer = builder.open_session(Some("example")).await.unwrap();
    let mut screen = Screen {
        ui: Ui::new(builder.open_session(Some("example")).await.unwrap()),
        terminal: Terminal::new(TestBackend::new(80, 28)).unwrap(),
        _root: root,
    };
    screen.ui.reload_history();
    screen.draw();
    screen.load_page().await;
    screen.shows("Read-only");
    screen.shows("old reply");
    screen.press(KeyCode::F(4));
    screen.shows("saved summary");
    writer
        .rename_session("example", Some("renamed".into()))
        .await
        .unwrap();
    tokio::time::timeout(
        Duration::from_secs(4),
        screen
            .ui
            .state_rx
            .wait_for(|s| s.levels.session.title.as_deref() == Some("renamed")),
    )
    .await
    .unwrap()
    .unwrap();
    screen.ui.sync_state();
    screen.draw();
    screen.shows("old reply");
    screen.shows("saved summary");
    assert!(screen.ui.outbox.is_empty());
    screen.ui.app.shutdown().await;
    writer.shutdown().await;
}
