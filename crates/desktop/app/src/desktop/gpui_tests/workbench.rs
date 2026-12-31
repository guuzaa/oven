use super::*;
use crate::desktop::Tool;
use crate::model::Prompt;
use oven_app::{AgentEvent, ApprovalDecision, ToolEvent};
use std::path::Path;
use tempfile::TempDir;
use tokio::sync::mpsc::{self, UnboundedReceiver};

const DOCUMENT: &str = "demo.txt";

fn open_file(ui: &mut Ui, contents: &str) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(DOCUMENT), contents).unwrap();
    ui.step(|s, w, cx| {
        s.sessions.get_mut(&s.active.unwrap()).unwrap().root = dir.path().to_owned();
        s.select_tool(Some(Tool::Document(DOCUMENT.into())), w, cx);
    });
    ui.cx.run_until_parked();
    ui.session(|c, w, cx| {
        let field = c.dock.docs[Path::new(DOCUMENT)].field.read(cx);
        assert!(field.focus.is_focused(w));
        assert_eq!(field.text, contents);
    });
    dir
}

#[cfg(any(windows, target_os = "macos"))]
#[gpui::test]
fn open_with_preserves_unsaved_document(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|_, _, cx| cx.set_reduce_motion(true));
    let dir = open_file(&mut ui, "saved");
    ui.cx.simulate_keystrokes("x");
    let open = |ui: &mut Ui, selector| {
        if cfg!(debug_assertions) {
            let button = ui.cx.debug_bounds(selector).unwrap();
            let dock = ui.cx.debug_bounds("workbench").unwrap();
            assert!(
                button.is_contained_within(&dock),
                "{button:?} outside {dock:?}"
            );
            ui.cx.simulate_click(button.center(), Default::default());
        } else {
            ui.step(|s, w, cx| s.open_with(s.active.unwrap(), DOCUMENT.into(), w, cx));
        }
    };
    open(&mut ui, "open-with-document");
    ui.session(|c, _, cx| assert!(c.dock.docs[Path::new(DOCUMENT)].dirty(cx)));
    assert_eq!(
        std::fs::read_to_string(dir.path().join(DOCUMENT)).unwrap(),
        "saved"
    );
    ui.step(|s, w, cx| s.select_tool(Some(Tool::Files), w, cx));
    ui.cx.run_until_parked();
    ui.cx.simulate_resize(gpui::size(px(1280.), px(820.)));
    ui.step(|d, _, _| {
        d.open_failed(Key::ProjectInvalid, Default::default());
    });
    if cfg!(debug_assertions) {
        assert!(ui.cx.debug_bounds("retry-open").is_some());
    }
    open(&mut ui, "open-with-entry-0");
    ui.step(|d, _, _| {
        let error = d.error.as_ref().unwrap();
        assert_eq!(error.message, Key::SaveBeforeOpen.into());
        assert!(error.retry.is_none());
    });
    assert!(ui.cx.debug_bounds("retry-open").is_none());
    ui.session(|c, _, _| assert_eq!(c.dock.active, Some(Tool::Files)));
}

fn request_while_editing(ui: &mut Ui, event: ToolEvent) -> (TempDir, UnboundedReceiver<Command>) {
    let (tx, rx) = mpsc::unbounded_channel();
    ui.cx.simulate_resize(gpui::size(px(1440.), px(860.)));
    let turn_id = TurnId::next();
    ui.session(|c, _, cx| {
        c.tx = tx;
        let mut frame = c.frame.clone();
        frame.levels.phase = AppPhase::Running { turn_id };
        c.update(frame, cx);
    });
    let dir = open_file(ui, "");
    ui.cx.simulate_keystrokes("a");
    ui.step(|s, _, cx| {
        let id = s.active.unwrap();
        let mut frame = s.sessions[&id].frame.clone();
        frame.levels.phase = AppPhase::Awaiting { turn_id };
        frame.pending = Prompt::from_event(AgentEvent::Tool(event));
        s.apply_frame(id, frame, cx);
    });
    ui.session(|c, w, cx| {
        assert!(c.pending().is_some());
        assert!(
            c.dock.docs[Path::new(DOCUMENT)]
                .field
                .read(cx)
                .focus
                .is_focused(w)
        );
    });
    (dir, rx)
}

#[gpui::test]
fn incoming_question_keeps_typing_in_the_document(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (_dir, mut rx) = request_while_editing(
        &mut ui,
        ToolEvent::QuestionAsked {
            request_id: UserRequestId::next(),
            question: oven_app::Question {
                question: "name?".into(),
                options: vec![],
            },
        },
    );
    ui.cx.simulate_keystrokes("b c enter");
    assert!(rx.try_recv().is_err());
    ui.session(|c, _, cx| {
        assert_eq!(
            c.dock.docs[Path::new(DOCUMENT)].field.read(cx).text,
            "abc\n"
        );
        assert!(c.prompt.answer.read(cx).text.is_empty());
    });
}

#[gpui::test]
fn approval_only_receives_keys_after_leaving_the_document(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let request_id = UserRequestId::next();
    let (_dir, mut rx) = request_while_editing(
        &mut ui,
        ToolEvent::ApprovalRequested {
            spec: None,
            request_id,
            call_id: oven_app::ToolCallId::next(),
            name: "example".into(),
            view: oven_app::ToolView::named("example"),
        },
    );
    ui.cx.simulate_keystrokes("up enter");
    assert!(rx.try_recv().is_err());
    ui.cx.simulate_keystrokes("secondary-,");
    ui.step(|s, _, _| assert!(s.preferences.open));
    ui.cx.simulate_keystrokes("escape up enter");
    assert!(rx.try_recv().is_err(), "editor keys answered an approval");
    ui.session(|c, w, cx| {
        assert_eq!(c.pending().unwrap().id, request_id);
        assert!(
            c.dock.docs[Path::new(DOCUMENT)]
                .field
                .read(cx)
                .focus
                .is_focused(w)
        );
    });
    ui.cx.simulate_keystrokes("secondary-shift-b up enter");
    assert!(matches!(rx.try_recv(), Ok(Command::Respond {
        request_id: id, response: UserResponse::Approval(ApprovalDecision::Approved)
    }) if id == request_id));
}

#[gpui::test]
fn approval_arriving_during_search_returns_focus_to_the_edited_file(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(gpui::size(px(1440.), px(860.)));
    let _dir = open_file(&mut ui, "");
    ui.cx.simulate_keystrokes("a secondary-f");
    let (tx, mut rx) = mpsc::unbounded_channel();
    let id = ui.step(|d, _, _| {
        d.active_session_mut().unwrap().tx = tx;
        d.active.unwrap()
    });
    let request = super::questions::request_approval(&mut ui, id);
    ui.cx.simulate_keystrokes("x y z");
    ui.step(|d, w, cx| {
        assert!(d.sidebar.filtering && d.sidebar.search.read(cx).focus.is_focused(w));
        assert_eq!(d.sidebar.search.read(cx).text, "xyz");
    });
    ui.cx.simulate_keystrokes("escape b enter");
    ui.session(|c, w, cx| {
        let field = c.dock.docs[Path::new(DOCUMENT)].field.read(cx);
        assert!(field.focus.is_focused(w));
        assert_eq!(field.text, "ab\n");
        assert_eq!(c.pending().unwrap().id, request);
        assert_eq!(c.prompt.selected, None);
    });
    assert!(rx.is_empty());
    ui.cx.simulate_keystrokes("secondary-shift-b down enter");
    assert!(matches!(rx.try_recv(), Ok(Command::Respond {
        request_id,
        response: UserResponse::Approval(ApprovalDecision::Rejected),
    }) if request_id == request));
    assert!(rx.is_empty());
}

#[gpui::test]
fn cancelled_quit_preserves_both_document_edits_and_an_unanswered_question(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::new(cx);
    let (dir, rx) = request_while_editing(
        &mut ui,
        ToolEvent::QuestionAsked {
            request_id: UserRequestId::next(),
            question: oven_app::Question {
                question: "name?".into(),
                options: vec![],
            },
        },
    );
    ui.cx.simulate_keystrokes("secondary-shift-b");
    ui.cx.simulate_input("private answer");
    ui.cx.dispatch_action(crate::desktop::commands::Quit);
    let (_, detail) = ui.cx.pending_prompt().unwrap();
    assert!(detail.contains(DOCUMENT));
    assert!(detail.contains(Locale::En.get(Key::UnsentMessage)));
    assert!(!detail.contains("private answer"));
    ui.cx.simulate_prompt_answer("Cancel");
    ui.session(|c, w, cx| {
        let doc = &c.dock.docs[Path::new(DOCUMENT)];
        assert!(doc.dirty(cx));
        assert_eq!(doc.field.read(cx).text, "a");
        assert_eq!(c.prompt.answer.read(cx).text, "private answer");
        assert!(c.prompt.answer.read(cx).focus.is_focused(w));
    });
    assert_eq!(
        std::fs::read_to_string(dir.path().join(DOCUMENT)).unwrap(),
        ""
    );
    assert!(rx.is_empty());
}

#[gpui::test]
fn temporary_panels_return_to_the_document_without_sending_the_draft(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (tx, mut rx) = mpsc::unbounded_channel();
    ui.session(|c, _, _| {
        c.tx = tx;
        c.frame.levels.provider.has_api_key = true;
    });
    ui.cx.simulate_input("unsent");
    let _dir = open_file(&mut ui, "");
    for width in [1080., 780., 1440.] {
        ui.cx.simulate_resize(gpui::size(px(width), px(760.)));
        for shortcut in ["secondary-,", "secondary-shift-u", "secondary-f"] {
            ui.cx.simulate_keystrokes(shortcut);
            ui.step(|s, _, _| assert!(s.in_settings() || s.usage.is_some() || s.sidebar.filtering));
            ui.cx.simulate_keystrokes("escape x enter");
            assert!(
                rx.try_recv().is_err(),
                "{shortcut} at {width} sent a command"
            );
            ui.session(|c, w, cx| {
                let file = c.dock.docs[Path::new(DOCUMENT)].field.read(cx);
                assert!(file.focus.is_focused(w));
                assert!(file.text.ends_with("x\n"));
                assert_eq!(c.composer.draft.read(cx).text, "unsent");
            });
        }
    }
    ui.session(|c, _, _| {
        c.frame.levels.session.id = Some("saved".into());
        c.frame.levels.session.persisted = true;
    });
    ui.step(|_, _, _| {});
    ui.cx.dispatch_action(crate::desktop::commands::Rename);
    ui.step(|s, _, _| assert!(s.editor.is_some()));
    ui.cx.simulate_keystrokes("escape");
    ui.session(|c, w, cx| assert!(c.dock.target(cx).is_focused(w)));
    #[cfg(debug_assertions)]
    {
        click(&mut ui, "toggle-sidebar");
        ui.step(|s, _, _| assert!(!s.sidebar.open));
        ui.cx.simulate_keystrokes("y enter");
        assert!(rx.try_recv().is_err());
        ui.session(|c, _, cx| {
            assert!(
                c.dock.docs[Path::new(DOCUMENT)]
                    .field
                    .read(cx)
                    .text
                    .ends_with("y\n")
            )
        });
    }
}

#[gpui::test]
fn returning_to_the_draft_supersedes_the_prior_document_focus(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(gpui::size(px(1440.), px(860.)));
    let _dir = open_file(&mut ui, "original");
    for keys in ["escape x", "secondary-, escape y"] {
        ui.session(|c, w, cx| c.dock.target(cx).focus(w, cx));
        ui.cx.simulate_keystrokes("secondary-f");
        ui.session(|c, w, cx| c.composer.draft.read(cx).focus.clone().focus(w, cx));
        ui.cx.simulate_keystrokes(keys);
    }
    ui.session(|c, _, cx| {
        assert_eq!(c.composer.draft.read(cx).text, "xy");
        assert_eq!(
            c.dock.docs[Path::new(DOCUMENT)].field.read(cx).text,
            "original"
        );
    });
}

#[gpui::test]
fn model_shortcut_reveals_search_without_editing_the_document(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let _dir = open_file(&mut ui, "demo");
    ui.session(|c, _, _| c.frame.levels.provider.has_api_key = true);
    ui.cx.simulate_keystrokes("secondary-l g p t");
    ui.session(|c, w, cx| {
        assert!(!c.dock.open);
        assert!(cx.global::<runtime::preferences::Layout>().workbench_open);
        assert_eq!(c.dock.docs[Path::new(DOCUMENT)].field.read(cx).text, "demo");
        assert!(c.model.read(cx).focus.is_focused(w));
        assert_eq!(c.model.read(cx).text, "gpt");
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn resized_workbench_blocks_hidden_composer_input(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(gpui::size(px(1440.), px(860.)));
    let (tx, mut rx) = mpsc::unbounded_channel();
    ui.session(|c, _, _| {
        c.tx = tx;
        c.frame.levels.provider.has_api_key = true;
    });
    ui.cx.simulate_keystrokes("secondary-shift-b k");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(300));
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    let composer = ui.cx.debug_bounds("composer").unwrap();
    ui.cx.simulate_click(
        composer.center() - point(px(0.), px(12.)),
        Default::default(),
    );
    ui.cx.simulate_keystrokes("a");
    ui.cx.simulate_resize(crate::minimum_size());
    ui.cx.simulate_keystrokes("b enter");
    let dock = ui.cx.debug_bounds("workbench").unwrap();
    let send = ui.cx.debug_bounds("send").unwrap();
    assert!(send.is_contained_within(&dock));
    assert!(rx.try_recv().is_err());
    ui.session(|c, w, cx| {
        assert!(c.dock.focus.is_focused(w));
        assert_eq!(c.composer.draft.read(cx).text, "a");
    });
    let composer = ui.cx.debug_bounds("composer").unwrap();
    ui.cx.simulate_click(
        composer.origin + point(px(16.), px(16.)),
        Default::default(),
    );
    ui.session(|c, w, cx| {
        assert!(!c.dock.open);
        assert!(c.composer.draft.read(cx).focus.is_focused(w));
    });
}

#[gpui::test]
fn editing_crlf_preserves_unmodified_lines_and_inserts_crlf(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let dir = open_file(&mut ui, "first\r\nsecond\r\nlast\n");
    ui.cx.simulate_keystrokes("end x enter y");
    ui.session(|c, w, cx| {
        c.dock.docs[Path::new(DOCUMENT)]
            .field
            .update(cx, |f, cx| f.paste("\n1\r\n2", w, cx))
    });
    ui.cx
        .simulate_keystrokes("secondary-z secondary-shift-z secondary-s");
    ui.cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(dir.path().join(DOCUMENT)).unwrap(),
        "firstx\r\ny\r\n1\r\n2\r\nsecond\r\nlast\n"
    );
}

#[cfg(debug_assertions)]
fn click(ui: &mut Ui, selector: &'static str) {
    ui.cx
        .executor()
        .advance_clock(std::time::Duration::from_millis(300));
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    let bounds = ui
        .cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    ui.cx.simulate_click(bounds.center(), Default::default());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn only_the_session_opened_tab_hides_the_workbench(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|_, _, cx| cx.set_reduce_motion(true));
    let _dir = open_file(&mut ui, "hello");
    ui.step(|s, w, cx| s.select_tool(Some(Tool::Tasks), w, cx));
    click(&mut ui, "workbench-close-1");
    ui.session(|c, _, _| assert!(c.dock.open));
    click(&mut ui, "workbench-close-0");
    ui.session(|c, w, cx| {
        assert!(!c.dock.open && c.dock.tabs.is_empty());
        assert!(!cx.global::<runtime::preferences::Layout>().workbench_open);
        assert!(c.composer.draft.read(cx).focus.is_focused(w));
    });
    ui.cx.simulate_keystrokes("secondary-shift-b");
    ui.step(|s, w, cx| s.select_tool(Some(Tool::Document(DOCUMENT.into())), w, cx));
    ui.cx.run_until_parked();
    click(&mut ui, "workbench-close-0");
    ui.session(|c, _, _| assert!(c.dock.open && c.dock.tabs.is_empty()));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn workbench_focus_tabs_resize_and_restore(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|_, _, cx| cx.set_reduce_motion(true));
    ui.cx.simulate_resize(gpui::size(px(1440.), px(860.)));
    ui.session(|session, _, cx| {
        session
            .composer
            .draft
            .update(cx, |f, cx| f.set("keep me".into(), cx))
    });
    click(&mut ui, "toggle-workbench");
    ui.session(|c, w, _| assert!(c.dock.focus.is_focused(w)));
    let dock = ui.cx.debug_bounds("workbench").unwrap();
    let first = ui.cx.debug_bounds("workbench-tool-0").unwrap();
    let header = ui.cx.debug_bounds("workbench-header").unwrap();
    let session = ui.cx.debug_bounds("session-header").unwrap();
    assert_eq!(
        (header.top(), header.bottom()),
        (session.top(), session.bottom())
    );
    let toggle = ui.cx.debug_bounds("hide-workbench").unwrap();
    for action in ["workbench-add", "workbench-max", "hide-workbench"] {
        let button = ui.cx.debug_bounds(action).unwrap();
        assert!(button.is_contained_within(&header));
        assert_eq!(button.size, toggle.size);
        assert_eq!(button.center().y, session.center().y);
    }
    assert_eq!(dock.size.width, px(400.));
    assert!((first.center().x - dock.center().x).abs() < px(2.));
    assert_eq!(first.size.height, px(36.));
    let handle = ui.cx.debug_bounds("resize-workbench").unwrap().center();
    let end = handle - point(px(72.), px(0.));
    let button = gpui::MouseButton::Left;
    ui.cx
        .simulate_mouse_down(handle, button, Default::default());
    ui.cx.simulate_mouse_move(end, button, Default::default());
    ui.cx.simulate_mouse_up(end, button, Default::default());
    ui.session(|c, _, _| assert!(c.dock.width > px(460.)));
    ui.cx.simulate_keystrokes("d");
    ui.session(|c, _, _| assert_eq!(c.dock.active, Some(Tool::Changes)));
    click(&mut ui, "workbench-add");
    ui.cx.simulate_keystrokes("k");
    click(&mut ui, "workbench-tab-0");
    ui.session(|c, _, _| {
        assert_eq!(c.dock.active, Some(Tool::Changes));
        assert_eq!(c.dock.tabs, [Tool::Changes, Tool::Tasks]);
    });
    ui.cx.simulate_keystrokes("ctrl-tab");
    ui.session(|c, _, _| assert_eq!(c.dock.active, Some(Tool::Tasks)));
    ui.cx.simulate_keystrokes("ctrl-shift-tab");
    ui.session(|c, _, _| assert_eq!(c.dock.active, Some(Tool::Changes)));
    click(&mut ui, "workbench-max");
    ui.session(|c, _, _| assert!(c.dock.maximized));
    assert!(ui.cx.debug_bounds("workbench").unwrap().size.width > px(1000.));
    click(&mut ui, "workbench-max");
    click(&mut ui, "workbench-close-0");
    ui.session(|c, _, _| assert_eq!(c.dock.active, Some(Tool::Tasks)));
    click(&mut ui, "workbench-close-0");
    ui.session(|c, _, _| assert!(c.dock.tabs.is_empty() && c.dock.active.is_none()));
    click(&mut ui, "hide-workbench");
    ui.session(|c, w, cx| {
        assert!(!c.dock.open);
        assert!(c.composer.draft.read(cx).focus.is_focused(w));
        assert_eq!(c.composer.draft.read(cx).text, "keep me");
    });
}

#[gpui::test]
fn workbench_keeps_the_reader_and_does_not_capture_session_text(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(gpui::size(px(1440.), px(860.)));
    ui.session(|c, _, cx| crate::desktop::sample_history::populate(c, cx));
    ui.cx
        .simulate_keystrokes("secondary-shift-b down down enter");
    ui.session(|c, w, cx| {
        assert_eq!(c.panel(), Panel::Session);
        assert_eq!(c.dock.active, Some(Tool::Changes));
        assert_eq!(c.list.logical_scroll_top().item_ix, 400);
        c.composer.draft.read(cx).focus.clone().focus(w, cx);
    });
    ui.cx.simulate_keystrokes("b d t");
    ui.session(|c, _, cx| {
        assert_eq!(c.composer.draft.read(cx).text, "bdt");
        assert_eq!(c.dock.active, Some(Tool::Changes));
    });
    ui.step(|s, _, cx| {
        let original = s.active.unwrap();
        let new = fixture::add_session(s, cx);
        assert!(s.sessions[&new].dock.open);
        assert!(s.sessions[&new].dock.tabs.is_empty());
        assert!(s.sessions[&new].dock.active.is_none());
        assert_eq!(s.sessions[&original].dock.active, Some(Tool::Changes));
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn plugin_panel_is_live_only_while_registered_and_never_submits(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(gpui::size(px(1440.), px(860.)));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    ui.session(|c, _, cx| {
        c.tx = tx;
        let mut frame = c.frame.clone();
        frame.plugins = Arc::new(vec![oven_app::PluginInfo {
            id: "sample".into(),
            generation: Some(1),
            panels: vec![("verify".into(), "Review".into())],
            commands: vec![("verify".into(), "Check project".into())],
            ..Default::default()
        }]);
        c.update(frame, cx);
    });
    ui.cx.simulate_keystrokes("secondary-shift-b");
    click(&mut ui, "workbench-tool-7");
    click(&mut ui, "insert-workbench-command");
    ui.session(|c, _, cx| {
        assert_eq!(c.composer.draft.read(cx).text, "/verify ");
        assert!(rx.try_recv().is_err());
        let mut frame = c.frame.clone();
        frame.plugins = Arc::default();
        c.update(frame, cx);
        assert!(c.dock.tabs.is_empty());
        assert!(c.dock.active.is_none());
    });
}

#[gpui::test]
#[cfg(debug_assertions)]
fn reload_document_reads_external_changes_but_protects_unsaved_edits(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let dir = open_file(&mut ui, "original");
    std::fs::write(dir.path().join(DOCUMENT), "外部修改").unwrap();
    click(&mut ui, "reload-document");
    ui.cx.run_until_parked();
    ui.session(|c, _, cx| {
        let doc = &c.dock.docs[Path::new(DOCUMENT)];
        assert_eq!(doc.field.read(cx).text, "外部修改");
        assert!(!doc.dirty(cx));
    });
    ui.cx.simulate_keystrokes("secondary-a x");
    assert!(ui.cx.debug_bounds("reload-document").is_none());
    ui.step(|s, w, cx| s.read_document(DOCUMENT.into(), w, cx));
    ui.cx.run_until_parked();
    ui.session(|c, _, cx| {
        let doc = &c.dock.docs[Path::new(DOCUMENT)];
        assert_eq!(doc.field.read(cx).text, "x");
        assert!(doc.dirty(cx));
    });
}

#[gpui::test]
fn result_undo_refreshes_a_clean_tab_and_preserves_mixed_line_endings(cx: &mut TestAppContext) {
    use crate::desktop::workbench::DocumentAction;
    let mut ui = Ui::new(cx);
    let dir = open_file(&mut ui, "before");
    let path = dir.path().join(DOCUMENT);
    let latest = "header\r\nafter\nuntouched\n";
    std::fs::write(&path, latest).unwrap();
    ui.step(|s, w, cx| {
        let edits = vec![("before".into(), "after".into())].into();
        s.open_result(
            "./demo.txt".into(),
            DocumentAction::Undo(vec![edits], None),
            w,
            cx,
        );
    });
    ui.cx.run_until_parked();
    ui.session(|c, _, cx| {
        assert_eq!(c.dock.active, Some(Tool::Document(DOCUMENT.into())));
        let doc = &c.dock.docs[Path::new(DOCUMENT)];
        assert_eq!(doc.original.as_deref(), Some(latest));
        assert_eq!(doc.field.read(cx).text, "header\r\nbefore\nuntouched\n");
        assert!(doc.dirty(cx));
    });
    assert_eq!(std::fs::read_to_string(&path).unwrap(), latest);
    ui.cx.simulate_keystrokes("secondary-z");
    ui.session(|c, _, cx| assert!(!c.dock.docs[Path::new(DOCUMENT)].dirty(cx)));
}

#[gpui::test]
fn workbench_document_shortcuts_and_close_guard(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let dir = open_file(&mut ui, "start");
    let path = std::path::PathBuf::from(DOCUMENT);
    ui.cx
        .simulate_keystrokes("secondary-a h i enter x secondary-s");
    ui.cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(dir.path().join(&path)).unwrap(),
        "hi\nx"
    );
    ui.cx.simulate_keystrokes("z");
    let tool = Tool::Document(path.clone());
    ui.step(|s, w, cx| {
        s.close_tool(tool.clone(), false, w, cx);
        let c = &s.sessions[&s.active.unwrap()];
        assert!(c.dock.docs[&path].confirm);
        assert!(!c.can_drop_local_state(cx));
        assert!(c.composer.draft.read(cx).text.is_empty());
    });
    ui.cx.dispatch_action(crate::desktop::commands::Close);
    assert!(!ui.cx.has_pending_prompt());
    ui.session(|c, _, cx| assert!(c.dock.docs[&path].dirty(cx)));
    ui.cx.dispatch_action(crate::desktop::commands::Quit);
    assert!(ui.cx.has_pending_prompt());
    ui.cx.simulate_prompt_answer("Cancel");
    ui.cx.simulate_keystrokes("secondary-z");
    ui.session(|c, _, cx| {
        let doc = &c.dock.docs[&path];
        assert!(!doc.dirty(cx));
        assert!(!doc.confirm);
    });
    ui.cx.simulate_keystrokes("secondary-shift-z");
    ui.session(|c, _, cx| {
        let doc = &c.dock.docs[&path];
        assert!(doc.dirty(cx));
        assert!(!doc.confirm);
    });
    ui.step(|s, w, cx| s.close_tool(tool.clone(), false, w, cx));
    ui.session(|c, _, _| assert!(c.dock.open && c.dock.docs[&path].confirm));
    ui.step(|s, w, cx| s.close_tool(tool, true, w, cx));
    ui.session(|c, _, _| assert!(!c.dock.open && c.dock.docs.is_empty()));
}

#[gpui::test]
fn workbench_inspects_recorded_actions_without_replaying_them(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    ui.session(|c, _, cx| {
        c.tx = tx;
        let mut frame = c.frame.clone();
        let mut file = crate::model::FileChange {
            path: "test.rs".into(),
            ..Default::default()
        };
        file.append("- a\n+ b", false);
        let mut edit = Block::new(BlockKind::Tool("Edit test.rs".into()), "done");
        edit.file = Some((file.path.clone(), true));
        let run = Block::new(BlockKind::Tool("Run tests".into()), "tests passed");
        let history = Arc::make_mut(&mut frame.history);
        history.files = Arc::new(vec![file]);
        history.blocks = vec![Arc::new(edit), Arc::new(run)];
        c.update(frame, cx);
    });
    ui.step(|s, w, cx| s.inspect_tool(s.active.unwrap(), 0, w, cx));
    ui.session(|c, _, _| {
        assert_eq!(c.dock.active, Some(Tool::Changes));
        assert_eq!(c.files.state.item_count(), 2);
    });
    ui.step(|s, w, cx| s.inspect_tool(s.active.unwrap(), 1, w, cx));
    ui.session(|c, _, _| {
        assert_eq!(c.dock.active, Some(Tool::Output));
        assert_eq!(c.dock.output.as_ref().unwrap().1.as_ref(), "tests passed");
        assert!(rx.try_recv().is_err());
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn browser_divider_stays_clear_of_webview_and_resizes_live(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|_, _, cx| cx.set_reduce_motion(true));
    ui.cx.simulate_resize(gpui::size(px(1440.), px(860.)));
    ui.cx.simulate_keystrokes("secondary-shift-b b");
    ui.session(|c, _, _| assert_eq!(c.dock.active, Some(Tool::Browser)));
    for (offset, delta) in [(3., -85.), (-3., 60.)] {
        let handle = ui.cx.debug_bounds("resize-workbench").unwrap();
        let panel = ui.cx.debug_bounds("workbench").unwrap();
        let page = ui.cx.debug_bounds("browser-viewport").unwrap();
        assert!(handle.left() < panel.left() && handle.right() > panel.left());
        assert!(handle.right() <= page.left());
        assert_eq!(page.right(), panel.right());
        let start = point(panel.left() + px(offset), page.center().y);
        let end = start + point(px(delta), px(0.));
        let button = gpui::MouseButton::Left;
        ui.cx.simulate_mouse_down(start, button, Default::default());
        ui.cx.simulate_mouse_move(end, button, Default::default());
        let resized = ui.cx.debug_bounds("browser-viewport").unwrap();
        assert_eq!(resized.left(), page.left() + px(delta));
        assert_eq!(resized.right(), page.right());
        ui.cx.simulate_mouse_up(end, button, Default::default());
        assert_eq!(ui.cx.debug_bounds("browser-viewport"), Some(resized));
    }
    click(&mut ui, "workbench-max");
    assert!(ui.cx.debug_bounds("resize-workbench").is_none());
    let page = ui.cx.debug_bounds("browser-viewport").unwrap();
    assert_eq!(
        page.left(),
        ui.cx.debug_bounds("workbench").unwrap().left() + px(1.)
    );
}

#[gpui::test]
fn files_can_be_browsed_from_the_keyboard_without_typing_in_session(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("子目录")).unwrap();
    std::fs::write(dir.path().join("子目录/test.txt"), "hello").unwrap();
    for i in 0..40 {
        std::fs::write(dir.path().join(format!("{i:02}.txt")), "").unwrap();
    }
    ui.session(|c, _, _| c.root = dir.path().to_owned());
    ui.cx.simulate_keystrokes("secondary-shift-b f");
    ui.cx.run_until_parked();
    ui.cx.simulate_keystrokes("up");
    #[cfg(debug_assertions)]
    assert!(ui.cx.debug_bounds("workbench-entry-40").is_some());
    ui.cx.simulate_keystrokes("down right");
    ui.cx.run_until_parked();
    ui.session(|c, _, _| assert_eq!(c.dock.explorer.dir, Path::new("子目录")));
    ui.cx.simulate_keystrokes("down enter");
    ui.cx.run_until_parked();
    ui.session(|c, w, cx| {
        let field = c.dock.docs[Path::new("子目录/test.txt")].field.read(cx);
        assert!(field.focus.is_focused(w));
        assert_eq!(field.text, "hello");
    });
    ui.cx.simulate_keystrokes("ctrl-tab left");
    ui.cx.run_until_parked();
    ui.session(|c, _, cx| {
        assert!(c.dock.explorer.dir.as_os_str().is_empty());
        assert_eq!(c.dock.explorer.cursor, Some(0));
        assert!(c.composer.draft.read(cx).text.is_empty());
    });
    ui.cx.simulate_keystrokes("up enter");
    ui.cx.run_until_parked();
    ui.session(|c, _, _| assert_eq!(c.dock.active, Some(Tool::Document("39.txt".into()))));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn escape_cancels_discard_before_hiding_the_workbench(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let _dir = open_file(&mut ui, "");
    ui.cx.simulate_keystrokes("x");
    click(&mut ui, "workbench-close-0");
    ui.cx.simulate_keystrokes("escape y");
    ui.session(|c, w, cx| {
        let doc = &c.dock.docs[Path::new(DOCUMENT)];
        assert!(c.dock.open && !doc.confirm);
        assert!(doc.field.read(cx).focus.is_focused(w));
        assert_eq!(doc.field.read(cx).text, "xy");
    });
}

#[gpui::test]
fn invalid_browser_address_gives_feedback_until_corrected(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_keystrokes("secondary-shift-b b");
    for external in [true, false] {
        ui.cx.simulate_keystrokes("secondary-a");
        ui.cx.simulate_input("file:///tmp");
        ui.step(|s, w, cx| s.navigate_browser(external, w, cx));
        ui.session(|c, w, cx| {
            assert!(c.dock.browser.address.read(cx).focus.is_focused(w));
            assert_eq!(c.dock.browser.error, Some(Key::InvalidAddress.into()));
        });
        ui.cx.simulate_keystrokes("secondary-a");
        ui.cx.simulate_input("localhost:8080");
        ui.session(|c, _, _| assert!(c.dock.browser.error.is_none()));
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn retry_open_and_copy_unsaved_edits_after_a_disk_conflict(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = "same-name-in-a-very-long-path-文件名.txt";
    let disk = dir.path().join(path);
    ui.cx.simulate_resize(crate::minimum_size());
    ui.step(|s, w, cx| {
        s.active_session_mut().unwrap().root = dir.path().to_owned();
        s.select_tool(Some(Tool::Document(path.into())), w, cx);
    });
    ui.cx.run_until_parked();
    let diagnostic = ui.session(|c, _, _| {
        let error = c.dock.docs[Path::new(path)].error.as_ref().unwrap();
        assert_eq!(error.render(Locale::Zh), Locale::Zh.get(Key::FileMissing));
        assert_eq!(error.render(Locale::En), Locale::En.get(Key::FileMissing));
        error.details().unwrap().to_string()
    });
    use crate::runtime::preferences::{Appearance, General};
    for appearance in [Appearance::Light, Appearance::Dark] {
        for size in [gpui::size(px(1080.), px(760.)), crate::minimum_size()] {
            ui.cx.simulate_resize(size);
            ui.step(|s, _, cx| {
                cx.global_mut::<General>().appearance = appearance;
                s.lang = if appearance == Appearance::Light {
                    Locale::En
                } else {
                    Locale::Zh
                };
                cx.notify();
            });
            ui.advance_frame(300);
            let dock = ui.cx.debug_bounds("workbench").unwrap();
            for action in ["view-details", "copy-details", "retry-file"] {
                assert!(
                    ui.cx
                        .debug_bounds(action)
                        .unwrap()
                        .is_contained_within(&dock),
                    "{action}"
                );
            }
            click(&mut ui, "view-details");
            let backdrop = ui.cx.debug_bounds("text-preview").unwrap();
            let body = ui.cx.debug_bounds("preview-body").unwrap();
            assert!((body.center().x - backdrop.center().x).abs() <= px(1.));
            assert!((body.center().y - backdrop.center().y).abs() <= px(1.));
            ui.step(|s, _, _| {
                assert_eq!(s.text_preview.as_ref().unwrap().text.as_ref(), diagnostic)
            });
            ui.cx.simulate_keystrokes("escape");
            assert!(ui.cx.debug_bounds("text-preview").is_none());
        }
    }
    click(&mut ui, "copy-details");
    assert_eq!(
        ui.cx.read_from_clipboard().unwrap().text(),
        Some(diagnostic)
    );
    std::fs::write(&disk, [0]).unwrap();
    click(&mut ui, "retry-file");
    ui.cx.run_until_parked();
    ui.session(|c, _, _| {
        assert_eq!(
            c.dock.docs[Path::new(path)].error,
            Some(Key::TextFilesOnly.into())
        )
    });
    std::fs::write(&disk, "old").unwrap();
    click(&mut ui, "retry-file");
    ui.cx.run_until_parked();
    let bounds = ui.session(|c, _, cx| c.dock.docs[Path::new(path)].field.read(cx).bounds());
    ui.cx.simulate_keystrokes("secondary-a n e w");
    ui.session(|c, _, cx| assert_eq!(c.dock.docs[Path::new(path)].field.read(cx).bounds(), bounds));
    assert!(ui.cx.debug_bounds("workbench-dirty-0").is_some());
    std::fs::remove_file(&disk).unwrap();
    ui.cx.simulate_keystrokes("secondary-s");
    ui.cx.run_until_parked();
    ui.session(|c, _, cx| {
        let doc = &c.dock.docs[Path::new(path)];
        assert_eq!(
            doc.error.as_ref().unwrap().render(Locale::Zh),
            Locale::Zh.get(Key::OriginalMissing)
        );
        assert!(doc.dirty(cx));
    });
    assert!(!disk.exists());
    click(&mut ui, "copy-edits");
    assert_eq!(
        ui.cx.read_from_clipboard().unwrap().text().as_deref(),
        Some("new")
    );
    std::fs::write(&disk, "external").unwrap();
    ui.cx.simulate_keystrokes("secondary-s");
    ui.cx.run_until_parked();
    ui.session(|c, _, cx| {
        let doc = &c.dock.docs[Path::new(path)];
        assert_eq!(doc.error, Some(Key::FileConflict.into()));
        assert!(doc.dirty(cx));
    });
    click(&mut ui, "copy-edits");
    assert!(ui.cx.debug_bounds("copied-toast").is_some());
    assert_eq!(
        ui.cx.read_from_clipboard().unwrap().text().as_deref(),
        Some("new")
    );
    assert_eq!(std::fs::read_to_string(disk).unwrap(), "external");
}

#[cfg(debug_assertions)]
#[gpui::test]
fn files_and_long_document_tabs_fit_together_in_a_narrow_workbench(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let dir = tempfile::tempdir().unwrap();
    let file = "a-long-document-name-with-spaces 文件.txt";
    std::fs::write(dir.path().join(file), "").unwrap();
    ui.session(|c, _, _| {
        c.root = dir.path().to_owned();
        c.dock.width = px(crate::ui::workbench::MIN_DOCK);
    });
    ui.cx.simulate_keystrokes("secondary-shift-b f");
    ui.cx.run_until_parked();
    click(&mut ui, "workbench-entry-0");
    ui.cx.run_until_parked();
    ui.cx.simulate_keystrokes("a");
    let tabs = ui.cx.debug_bounds("workbench-tabs").unwrap();
    let title = ui.cx.debug_bounds("workbench-title-1").unwrap();
    let close = ui.cx.debug_bounds("workbench-close-1").unwrap();
    assert!(title.size.width > px(0.) && title.right() + px(3.) <= close.left());
    let dirty = ui.cx.debug_bounds("workbench-dirty-1").unwrap();
    ui.cx
        .simulate_mouse_move(title.center(), None, Default::default());
    ui.advance_frame(1000);
    assert!(ui.cx.debug_bounds("hint").is_none());
    assert_eq!(ui.cx.debug_bounds("workbench-title-1"), Some(title));
    assert_eq!(ui.cx.debug_bounds("workbench-close-1"), Some(close));
    assert_eq!(ui.cx.debug_bounds("workbench-dirty-1"), Some(dirty));
    ui.cx
        .simulate_mouse_move(dirty.center(), None, Default::default());
    ui.advance_frame(1000);
    assert!(ui.cx.debug_bounds("hint").is_some());
    for name in [
        "workbench-tab-0",
        "workbench-close-0",
        "workbench-tab-1",
        "workbench-dirty-1",
        "workbench-close-1",
    ] {
        let item = ui.cx.debug_bounds(name).unwrap();
        assert!(
            item.left() >= tabs.left() && item.right() <= tabs.right(),
            "{name} {item:?} {tabs:?}"
        );
    }
    click(&mut ui, "workbench-add");
    ui.cx.simulate_keystrokes("k");
    let checklist = ui.cx.debug_bounds("workbench-tab-2").unwrap();
    assert!(checklist.right() <= tabs.right());
    ui.cx.simulate_keystrokes("ctrl-tab");
    let files = ui.cx.debug_bounds("workbench-tab-0").unwrap();
    assert!(files.left() >= tabs.left());
    assert!(ui.cx.debug_bounds("workbench-tab-2").unwrap().size.width < checklist.size.width);
    ui.cx.simulate_keystrokes("ctrl-tab");
    ui.session(|c, w, cx| {
        let field = c.dock.docs[Path::new(file)].field.read(cx);
        assert!(field.focus.is_focused(w));
        assert_eq!(field.text, "a");
    });
}

#[cfg(all(debug_assertions, any(target_os = "macos", windows)))]
#[gpui::test]
fn browser_tabs_and_pause_preserve_manual_control(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_keystrokes("secondary-shift-b b");
    ui.session(|session, _, cx| {
        session
            .dock
            .browser
            .address
            .update(cx, |field, cx| field.set("localhost:3000".into(), cx));
    });
    assert!(ui.cx.debug_bounds("browser-tabs").is_none());
    click(&mut ui, "browser-new");
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    assert!(ui.cx.debug_bounds("browser-tabs").is_some());
    ui.session(|session, _, cx| {
        let b = &mut session.dock.browser;
        assert_eq!(b.numbers(), [1, 2]);
        assert_eq!(b.number, 2);
        assert!(b.address.read(cx).text.is_empty());
    });
    click(&mut ui, "browser-close");
    ui.session(|session, w, cx| {
        let b = &mut session.dock.browser;
        assert!(b.address.read(cx).focus.is_focused(w));
        assert_eq!(b.number, 1);
        assert_eq!(b.address.read(cx).text, "localhost:3000");
    });
    click(&mut ui, "browser-pause");
    ui.session(|session, _, _| assert!(session.dock.browser.paused));
    click(&mut ui, "browser-pause");
    ui.session(|session, _, _| assert!(!session.dock.browser.paused));
}

#[cfg(all(debug_assertions, any(target_os = "macos", windows)))]
#[gpui::test]
fn narrow_browser_reveals_the_active_tab(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_accessibility_activation();
    ui.session(|session, _, cx| {
        session.dock.width = px(crate::ui::workbench::MIN_DOCK);
        cx.set_reduce_motion(true);
    });
    ui.cx.simulate_keystrokes("secondary-shift-b b");
    for _ in 2..=8 {
        click(&mut ui, "browser-new");
    }
    ui.advance_frame(30);
    let strip = ui.cx.debug_bounds("browser-tabs").unwrap();
    assert!(
        ui.cx
            .debug_bounds("browser-close")
            .unwrap()
            .is_contained_within(&strip)
    );
    click(&mut ui, "browser-close");
    ui.advance_frame(30);
    ui.session(|session, _, _| assert_eq!(session.dock.browser.number, 7));
    let active = ui.cx.debug_bounds("browser-tab-7").unwrap();
    assert!(active.left() >= strip.left() && active.right() <= strip.right());
}

#[cfg(all(debug_assertions, any(target_os = "macos", windows)))]
#[gpui::test]
fn browser_capsule_and_escape_interrupt_without_moving_the_viewport(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|session, _, cx| {
        session.dock.width = px(crate::ui::workbench::MIN_DOCK);
        cx.set_reduce_motion(true);
    });
    ui.cx.simulate_keystrokes("secondary-shift-b b");
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    let viewport = ui.cx.debug_bounds("browser-viewport").unwrap();
    let toolbar = ui.cx.debug_bounds("browser-toolbar").unwrap();
    assert!(toolbar.size.height <= px(48.));
    for control in [
        "browser-new",
        "open-external",
        "browser-pause",
        "browser-go",
    ] {
        let bounds = ui.cx.debug_bounds(control).unwrap();
        assert!(bounds.left() >= toolbar.left() && bounds.right() <= toolbar.right());
    }
    for escape in [true, false] {
        let token = oven_app::CancellationToken::new();
        ui.session(|session, _, _| {
            session.dock.browser.paused = false;
            session.dock.browser.running = Some(token.clone());
        });
        ui.cx.update(|w, cx| w.simulate_next_frame(cx));
        let capsule = ui.cx.debug_bounds("browser-stop").unwrap();
        assert!(capsule.bottom() <= toolbar.top());
        assert!(capsule.right() <= ui.cx.debug_bounds("workbench-add").unwrap().left());
        assert!(ui.cx.debug_bounds("browser-glow").is_some());
        assert_eq!(ui.cx.debug_bounds("browser-viewport"), Some(viewport));
        if escape {
            ui.cx.simulate_keystrokes("escape");
        } else {
            click(&mut ui, "browser-stop");
        }
        assert!(token.is_cancelled());
        ui.session(|session, _, _| assert!(session.dock.browser.paused));
        assert!(ui.cx.debug_bounds("browser-stop").is_none());
        assert!(ui.cx.debug_bounds("browser-glow").is_none());
    }
}

#[cfg(any(target_os = "macos", windows))]
#[gpui::test]
fn browser_call_opens_workbench_and_respects_rejection(cx: &mut TestAppContext) {
    use oven_app::browser::BrowserAction;
    let mut ui = Ui::new(cx);
    let (tx, rx) = mpsc::channel(1);
    let (enabled, watch) = tokio::sync::watch::channel(false);
    ui.step(|s, _, cx| {
        s.listen_browser(
            s.active.unwrap(),
            runtime::BrowserConnection {
                requests: rx,
                enabled,
            },
            cx,
        )
    });
    assert!(*watch.borrow());
    let (reply, mut result) = oneshot::channel();
    tx.try_send(oven_client::BrowserRequest {
        action: BrowserAction::Navigate {
            url: "localhost:3000".into(),
        },
        reply,
    })
    .unwrap();
    ui.cx.run_until_parked();
    ui.session(|session, _, _| {
        assert_eq!(session.dock.active, Some(Tool::Browser));
        assert!(session.dock.browser.running.is_some());
    });
    ui.cx.simulate_prompt_answer("Cancel");
    ui.cx.run_until_parked();
    assert!(matches!(result.try_recv(),Ok(Err(msg)) if msg.contains("declined")));
    ui.session(|session, _, cx| {
        assert!(session.dock.browser.running.is_none());
        assert!(session.dock.browser.address.read(cx).text.is_empty());
    });
}

#[cfg(all(debug_assertions, any(target_os = "macos", windows)))]
#[gpui::test]
fn browser_permissions_follow_settings_in_open_session(cx: &mut TestAppContext) {
    use runtime::preferences::General;
    let mut ui = Ui::new(cx);
    let (tx, requests) = mpsc::channel(1);
    let (enabled, watch) = tokio::sync::watch::channel(false);
    ui.step(|s, _, cx| {
        s.listen_browser(
            s.active.unwrap(),
            runtime::BrowserConnection { requests, enabled },
            cx,
        );
        s.show_settings(cx);
    });
    click(&mut ui, "settings-section-Plugins");
    click(&mut ui, "plugin-browser");
    ui.step(|s, _, _| assert_eq!(s.preferences.section, Some(Section::Browser)));
    click(&mut ui, "browser-setting-1");
    click(&mut ui, "browser-setting-0");
    ui.cx.run_until_parked();
    assert!(!*watch.borrow());
    ui.step(|_, _, cx| assert!(!cx.global::<General>().browser_use));
    ui.cx.simulate_keystrokes("tab enter");
    ui.cx.run_until_parked();
    assert!(*watch.borrow());
    ui.step(|s, _, cx| {
        assert!(!cx.global::<General>().browser_screenshots);
        s.close_settings(cx);
    });
    let (reply, mut result) = oneshot::channel();
    tx.try_send(oven_client::BrowserRequest {
        action: oven_app::browser::BrowserAction::Screenshot,
        reply,
    })
    .unwrap();
    ui.cx.run_until_parked();
    assert!(matches!(result.try_recv(),Ok(Err(e)) if e.contains("disabled")));
    ui.session(|c, _, _| assert!(c.dock.browser.running.is_none()));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn workbench_slides_reverses_and_zooms(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(gpui::size(px(1440.), px(860.)));
    let frame = |ui: &mut Ui, ms| {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(ms));
        ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    };
    click(&mut ui, "toggle-workbench");
    frame(&mut ui, 48);
    let moving = ui.cx.debug_bounds("workbench").unwrap();
    assert!(moving.left() > px(1040.) && moving.left() < px(1440.));
    ui.cx.simulate_keystrokes("secondary-shift-b");
    frame(&mut ui, 0);
    assert_eq!(ui.cx.debug_bounds("workbench"), Some(moving));
    frame(&mut ui, 300);
    assert!(ui.cx.debug_bounds("workbench").is_none());
    click(&mut ui, "toggle-workbench");
    frame(&mut ui, 300);
    click(&mut ui, "workbench-max");
    frame(&mut ui, 48);
    let zoom = ui.cx.debug_bounds("workbench").unwrap().size.width;
    assert!(zoom > px(400.) && zoom < px(1180.));
    frame(&mut ui, 300);
    assert_eq!(
        ui.cx.debug_bounds("workbench").unwrap().size.width,
        px(1180.)
    );
}

#[cfg(debug_assertions)]
#[gpui::test]
fn checklist_scrolls_under_the_workbench_header(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|s, w, cx| {
        cx.set_reduce_motion(true);
        let session = s.sessions.get_mut(&s.active.unwrap()).unwrap();
        session.frame.levels.todos.items = (0..30)
            .map(|i| oven_app::TodoItem {
                id: i.to_string(),
                content: format!("Review task {i}"),
                status: oven_app::TodoStatus::Pending,
            })
            .collect();
        s.select_tool(Some(Tool::Tasks), w, cx);
    });
    let header = ui.cx.debug_bounds("workbench-header").unwrap();
    let list = ui.cx.debug_bounds("checklist-items").unwrap();
    let first = ui.cx.debug_bounds("checklist-item-0").unwrap();
    assert_eq!(header.top(), list.top());
    assert!(first.top() >= header.bottom());
    ui.cx.simulate_event(gpui::ScrollEvent {
        position: list.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), -px(32.))),
        ..Default::default()
    });
    ui.step(|_, _, _| {});
    assert_eq!(ui.cx.debug_bounds("workbench-header"), Some(header));
    assert!(
        ui.cx
            .debug_bounds("checklist-item-0")
            .unwrap()
            .intersects(&header)
    );
}

#[cfg(debug_assertions)]
#[gpui::test]
fn empty_saved_session_has_no_trace_reload(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|session, _, cx| {
        cx.set_reduce_motion(true);
        session.frame.levels.session.id = Some("empty".into());
        session.trace = crate::desktop::session::trace::TracePanel::from_runs(Vec::new());
        session.dock.select(Some(Tool::Trace));
    });
    ui.advance_frame(30);
    assert!(ui.cx.debug_bounds("workbench").is_some());
    assert!(ui.cx.debug_bounds("reload-trace").is_none());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn trace_layout_live_inspection_and_folding(cx: &mut TestAppContext) {
    use crate::runtime::preferences::{Appearance, General};
    use oven_app::{AgentEventEnvelope, ToolCallId, ToolView, TurnEvent};
    let mut ui = Ui::new(cx);
    ui.cx.simulate_accessibility_activation();
    let turn_id = TurnId::next();
    let call_id = ToolCallId::next();
    ui.session(|c, _, cx| {
        cx.set_reduce_motion(true);
        c.frame.levels.phase = AppPhase::Running { turn_id };
        c.dock.select(Some(Tool::Trace));
        let agent_id = c.frame.levels.agent_id;
        for (ms, event) in [
            (0, AgentEvent::Turn(TurnEvent::Started)),
            (
                5,
                AgentEvent::Turn(TurnEvent::StepStarted {
                    index: 1,
                    model: None,
                }),
            ),
            (
                115,
                AgentEvent::Tool(ToolEvent::Started {
                    name: "bash".into(),
                    call_id,
                    view: ToolView::named("Ran cargo check ".repeat(30)),
                }),
            ),
        ] {
            c.frame.trace.push(
                &AgentEventEnvelope {
                    agent_id,
                    turn_id,
                    event,
                    at: ms,
                    elapsed_ms: ms,
                },
                agent_id,
            );
        }
    });
    for (width, height, dock, appearance) in [
        (780., 580., 300., Appearance::Light),
        (1080., 760., 400., Appearance::Dark),
        (1600., 900., 720., Appearance::Light),
    ] {
        ui.cx.simulate_resize(gpui::size(px(width), px(height)));
        ui.session(|c, _, cx| {
            c.dock.width = px(dock);
            cx.global_mut::<General>().appearance = appearance;
        });
        ui.advance_frame(300);
        let workbench = ui.cx.debug_bounds("workbench").unwrap();
        assert!(ui.cx.debug_bounds("reload-trace").is_none());
        let strip = ui.cx.debug_bounds("trace-distribution").unwrap();
        let row = ui.cx.debug_bounds("trace-event-2").unwrap();
        assert!(
            row.is_contained_within(&workbench) && strip.is_contained_within(&workbench),
            "{workbench:?} {row:?} {strip:?}"
        );
        assert_eq!(
            row.size.height,
            if workbench.size.width < px(360.) {
                px(46.)
            } else {
                px(40.)
            }
        );
        click(&mut ui, "trace-event-2");
        ui.advance_frame(30);
        let inspector = ui.cx.debug_bounds("trace-inspector").unwrap();
        assert!(inspector.is_contained_within(&workbench));
        click(&mut ui, "trace-section-1");
        ui.session(|c, _, _| assert_eq!(c.trace.detail.as_ref().unwrap().tab, Key::TraceInput));
        let handle = ui.cx.debug_bounds("resize-trace").unwrap().center();
        let end = handle + point(px(0.), px(28.));
        let button = gpui::MouseButton::Left;
        ui.cx
            .simulate_mouse_down(handle, button, Default::default());
        ui.cx.simulate_mouse_move(end, button, Default::default());
        ui.cx.simulate_mouse_up(end, button, Default::default());
        ui.advance_frame(30);
        assert!(ui.cx.debug_bounds("trace-inspector").unwrap().size.height < inspector.size.height);
        click(&mut ui, "close-event");
        click(&mut ui, "trace-fold-0");
        ui.session(|c, _, _| assert_eq!(c.trace.rows.len(), 1));
        click(&mut ui, "trace-fold-0");
        ui.session(|c, _, _| assert_eq!(c.trace.rows.len(), 3));
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn trace_follows_the_tail_until_the_reader_scrolls_away(cx: &mut TestAppContext) {
    use oven_app::{AgentEventEnvelope, TurnEvent};
    let mut ui = Ui::new(cx);
    let turn_id = TurnId::next();
    let append = |c: &mut Session, step: u32| {
        let agent_id = c.frame.levels.agent_id;
        let event = if step == 0 {
            TurnEvent::Started
        } else {
            TurnEvent::ProviderRetried {
                retry: step,
                waited_ms: 100,
                status: None,
            }
        };
        c.frame.trace.push(
            &AgentEventEnvelope {
                agent_id,
                turn_id,
                at: 0,
                elapsed_ms: 100 * u64::from(step),
                event: AgentEvent::Turn(event),
            },
            agent_id,
        );
    };
    ui.cx.simulate_resize(crate::minimum_size());
    ui.session(|c, _, cx| {
        cx.set_reduce_motion(true);
        c.frame.levels.phase = AppPhase::Running { turn_id };
        c.dock.select(Some(Tool::Trace));
        for step in 0..40 {
            append(c, step);
        }
    });
    ui.advance_frame(300);
    ui.session(|c, _, _| append(c, 40));
    ui.advance_frame(300);
    let last = ui.cx.debug_bounds("trace-event-40").unwrap();
    ui.cx.simulate_event(gpui::ScrollEvent {
        position: last.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(300.))),
        ..Default::default()
    });
    ui.advance_frame(30);
    let top = ui.session(|c, _, _| {
        assert_eq!(c.trace.scroll.is_scrolled_to_end(), Some(false));
        append(c, 41);
        c.trace.scroll.logical_scroll_top_index()
    });
    ui.advance_frame(300);
    ui.session(|c, _, _| {
        assert_eq!(c.trace.rows.len(), 42);
        assert_eq!(c.trace.scroll.logical_scroll_top_index(), top);
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn trace_picker_is_an_overlay_and_preserves_the_current_run(cx: &mut TestAppContext) {
    use crate::desktop::session::trace::TracePanel;
    use crate::model::timeline::Live;

    let mut ui = Ui::new(cx);
    let saved = |i: usize| {
        let mut run = Live::default().project();
        run.id = format!("saved-{i}");
        run.at = 1_798_000_000_000 + i as u64 * 60_000;
        run.stats.elapsed_ms = 282_000;
        run.stats.tools = 13;
        run
    };
    ui.session(|c, _, cx| {
        cx.set_reduce_motion(true);
        c.trace = TracePanel::from_runs(vec![saved(0)]);
        c.dock.select(Some(Tool::Trace));
    });
    ui.advance_frame(300);
    assert!(ui.cx.debug_bounds("single-trace").is_some());
    assert!(ui.cx.debug_bounds("history-trace").is_none());
    for width in [300., 400., 620.] {
        ui.cx.simulate_resize(gpui::size(px(1600.), px(760.)));
        ui.session(|c, _, _| {
            c.dock.width = px(width);
            c.trace = TracePanel::from_runs(vec![saved(0), saved(1)]);
        });
        ui.advance_frame(300);
        let strip = ui.cx.debug_bounds("trace-distribution").unwrap();
        let workbench = ui.cx.debug_bounds("workbench").unwrap();
        click(&mut ui, "history-trace");
        ui.advance_frame(30);
        let picker = ui.cx.debug_bounds("trace-picker").unwrap();
        assert!(
            picker.is_contained_within(&workbench),
            "{picker:?} {workbench:?}"
        );
        assert_eq!(ui.cx.debug_bounds("trace-distribution"), Some(strip));
        let newest = ui.cx.debug_bounds("pick-run-1").unwrap();
        let older = ui.cx.debug_bounds("pick-run-0").unwrap();
        assert!(newest.top() < older.top());
        assert_eq!(
            newest.size.height,
            if width < 440. { px(52.) } else { px(38.) }
        );
        click(&mut ui, "pick-run-0");
        ui.session(|c, _, _| {
            assert_eq!(c.trace.selected, 0);
            assert!(c.trace.picker.is_none());
        });
        click(&mut ui, "history-trace");
        ui.cx.simulate_keystrokes("escape");
        ui.session(|c, _, _| assert!(c.trace.picker.is_none() && c.dock.open));
        click(&mut ui, "history-trace");
        click(&mut ui, "history-trace");
        ui.session(|c, _, _| assert!(c.trace.picker.is_none()));
        click(&mut ui, "history-trace");
        ui.advance_frame(30);
        ui.cx.simulate_click(workbench.center(), Default::default());
        ui.session(|c, _, _| assert!(c.trace.picker.is_none()));
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn diff_layout_aligns_wrapped_rows_and_preserves_patch_copy(cx: &mut TestAppContext) {
    use crate::{desktop::commands::ThemeChoice, model::diff::Diff};
    use runtime::preferences::Appearance;
    let mut ui = Ui::new(cx);
    let long = "the original value ".repeat(5);
    let patch = format!(
        "diff --git a/demo.rs b/demo.rs\nindex 123..456 100644\n--- a/demo.rs\n+++ b/demo.rs\n@@ -10,2 +10,3 @@\n-{long}\n+新值\n+extra\n tail\n"
    );
    ui.session(|c, _, cx| {
        cx.set_reduce_motion(true);
        c.dock.select(Some(Tool::Patch));
        c.patch.loaded(Ok(Diff::git(patch.clone())), false);
    });
    for appearance in [Appearance::Light, Appearance::Dark] {
        ui.cx.dispatch_action(ThemeChoice(appearance));
        for size in [crate::minimum_size(), gpui::size(px(1080.), px(760.))] {
            ui.cx.simulate_resize(size);
            let panel = ui.cx.debug_bounds("workbench").unwrap();
            for id in ["diff-inline", "diff-split", "copy-patch"] {
                assert!(ui.cx.debug_bounds(id).unwrap().is_contained_within(&panel));
            }
            let inline = ui.cx.debug_bounds("text-0-2-0").unwrap();
            assert!(ui.cx.debug_bounds("text-0-3-0").unwrap().top() >= inline.bottom());
            click(&mut ui, "diff-split");
            let left = ui.cx.debug_bounds("text-0-2-0").unwrap();
            let right = ui.cx.debug_bounds("text-0-2-1").unwrap();
            assert_eq!(left.top(), right.top());
            assert!(left.right() < right.left() && right.right() <= panel.right());
            assert!(left.size.height > right.size.height, "{left:?} {right:?}");
            assert!(ui.cx.debug_bounds("text-0-3-0").is_none());
            assert!(ui.cx.debug_bounds("text-0-3-1").unwrap().top() >= left.bottom());
            assert_eq!(
                ui.cx.debug_bounds("text-0-4-0").unwrap().top(),
                ui.cx.debug_bounds("text-0-4-1").unwrap().top()
            );
            click(&mut ui, "copy-patch");
            assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), patch);
            click(&mut ui, "diff-inline");
            assert!(ui.cx.debug_bounds("text-0-2-1").is_none());
        }
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn diff_layout_is_shared_by_changes_and_git_in_one_session(cx: &mut TestAppContext) {
    use crate::model::{FileChange, diff::Diff};
    let mut ui = Ui::new(cx);
    ui.session(|c, _, cx| {
        cx.set_reduce_motion(true);
        let mut frame = c.frame.clone();
        let mut file = FileChange {
            path: "main.rs".into(),
            ..Default::default()
        };
        file.append("- old\n+ new", false);
        file.append("failed", true);
        Arc::make_mut(&mut frame.history).files = Arc::new(vec![file]);
        c.update(frame, cx);
        c.files.toggle("main.rs", &c.frame.history.files);
        c.dock.select(Some(Tool::Changes));
        c.patch
            .loaded(Ok(Diff::git("-old\n+new\n".repeat(48))), false);
    });
    click(&mut ui, "diff-split");
    assert!(ui.cx.debug_bounds("text-1-0-1").is_some());
    assert!(ui.cx.debug_bounds("text-2-0-1").is_none());
    click(&mut ui, "text-1-0-1");
    ui.cx.simulate_keystrokes("secondary-a secondary-c");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().as_deref(),
        Some("new")
    );
    ui.session(|c, _, _| {
        assert_eq!(c.patch.list.item_count(), 1);
        c.dock.select(Some(Tool::Patch));
    });
    assert!(ui.cx.debug_bounds("text-0-0-1").is_some());
    click(&mut ui, "diff-inline");
    ui.session(|c, _, _| assert_eq!(c.patch.list.item_count(), 2));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn turn_cards_open_changes_and_preview_undo_without_writing(cx: &mut TestAppContext) {
    use crate::model::{FileChange, outcome::Outcome};
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(gpui::size(px(1580.), px(940.)));
    ui.step(|_, _, cx| cx.set_reduce_motion(true));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(DOCUMENT);
    std::fs::write(&path, "one\nafter\n").unwrap();
    ui.session(|c, _, cx| {
        c.root = dir.path().to_owned();
        let mut frame = c.frame.clone();
        let history = Arc::make_mut(&mut frame.history);
        let mut file = FileChange {
            path: DOCUMENT.into(),
            ..Default::default()
        };
        file.append("- before\n+ after", false);
        history.files = Arc::new(vec![file]);
        let mut edit = Block::new(BlockKind::Tool("edit".into()), "ok");
        edit.file = Some((DOCUMENT.into(), true));
        edit.message_index = Some(1);
        edit.outcome = Some(Arc::new(Outcome::Edit {
            added: 1,
            removed: 1,
            undo: Some(vec![("before".into(), "after".into())].into()),
        }));
        let mut answer = Block::new(BlockKind::Assistant, "[P1] demo.txt:2");
        answer.outcome = Outcome::review(&answer.body).map(Arc::new);
        history.blocks = vec![
            Arc::new(Block::new(BlockKind::User, "edit")),
            Arc::new(edit),
            Arc::new(answer),
            Arc::new(Block::new(BlockKind::User, "hello")),
            Arc::new(Block::new(BlockKind::Assistant, "hello")),
        ];
        c.update(frame, cx);
    });
    let expanded = ui.cx.debug_bounds("turn-results-2").unwrap();
    click(&mut ui, "turn-toggle-2");
    let compact = ui.cx.debug_bounds("turn-results-2").unwrap();
    assert!(compact.size.height < expanded.size.height);
    assert!(ui.cx.debug_bounds("turn-file-1").is_none());
    assert!(ui.cx.debug_bounds("turn-undo-1").is_none());
    assert!(ui.cx.debug_bounds("turn-finding-0").is_some());
    assert!(ui.cx.debug_bounds("turn-changes-2").is_some());
    ui.session(|c, _, _| assert!(c.dock.active.is_none()));
    click(&mut ui, "turn-toggle-2");
    assert_eq!(
        ui.cx.debug_bounds("turn-results-2").unwrap().size,
        expanded.size
    );
    assert!(ui.cx.debug_bounds("turn-results-4").is_none());
    ui.cx.simulate_resize(crate::minimum_size());
    let card = ui.cx.debug_bounds("turn-results-2").unwrap();
    assert!(ui.cx.debug_bounds("turn-undo-1").unwrap().right() <= card.right());
    click(&mut ui, "turn-changes-2");
    ui.step(|d, w, cx| {
        assert!(d.dock_overlay(w));
        d.toggle_dock(w, cx);
    });
    ui.cx.simulate_resize(gpui::size(px(1580.), px(940.)));
    click(&mut ui, "turn-file-1");
    ui.session(|c, _, _| assert_eq!(c.dock.active, Some(Tool::Changes)));
    click(&mut ui, "turn-finding-0");
    ui.cx.run_until_parked();
    ui.session(|c, _, _| assert_eq!(c.dock.active, Some(Tool::Document(DOCUMENT.into()))));
    ui.session(|c, _, cx| {
        assert_eq!(
            c.dock.docs[Path::new(DOCUMENT)].field.read(cx).caret(),
            Some(4)
        )
    });
    click(&mut ui, "turn-undo-1");
    ui.cx.run_until_parked();
    ui.session(|c, _, cx| {
        let doc = &c.dock.docs[Path::new(DOCUMENT)];
        assert!(doc.dirty(cx));
        assert_eq!(doc.field.read(cx).text, "one\nbefore\n");
    });
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\nafter\n");
    click(&mut ui, "turn-undo-1");
    ui.step(|d, _, cx| {
        assert!(d.error.is_some());
        let doc = &d.active_session().unwrap().dock.docs[Path::new(DOCUMENT)];
        assert_eq!(doc.field.read(cx).text, "one\nbefore\n");
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn turn_files_expand_all_paths_independently(cx: &mut TestAppContext) {
    use crate::model::outcome::Outcome;
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(gpui::size(px(1400.), px(1280.)));
    ui.step(|_, _, cx| cx.set_reduce_motion(true));
    ui.session(|c, _, cx| {
        let mut frame = c.frame.clone();
        let blocks = &mut Arc::make_mut(&mut frame.history).blocks;
        blocks.clear();
        for count in [1, 9] {
            blocks.push(Arc::new(Block::new(BlockKind::User, "edit")));
            for n in 0..count {
                let mut edit = Block::new(BlockKind::Tool("edit".into()), "ok");
                edit.file = Some((format!("src/目录/file-{n}.rs"), true));
                edit.message_index = Some(blocks.len());
                edit.outcome = Some(Arc::new(Outcome::Edit {
                    added: n + 1,
                    removed: n,
                    undo: None,
                }));
                blocks.push(Arc::new(edit));
            }
            blocks.push(Arc::new(Block::new(BlockKind::Assistant, "done")));
        }
        c.update(frame, cx);
    });
    assert!(ui.cx.debug_bounds("turn-file-1").is_some());
    assert!(ui.cx.debug_bounds("turn-file-4").is_none());
    click(&mut ui, "turn-toggle-13");
    assert!(ui.cx.debug_bounds("turn-file-4").is_some());
    assert!(ui.cx.debug_bounds("turn-file-12").is_some());
    click(&mut ui, "turn-toggle-2");
    assert!(ui.cx.debug_bounds("turn-file-1").is_none());
    assert!(ui.cx.debug_bounds("turn-file-12").is_some());
    click(&mut ui, "turn-toggle-13");
    assert!(ui.cx.debug_bounds("turn-file-12").is_none());
}

#[gpui::test]
fn browser_is_obscured_while_search_is_open(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, w, cx| {
        d.select_tool(Some(Tool::Browser), w, cx);
        assert!(d.browser_unobscured());
        d.show_search(w, cx);
        assert!(!d.browser_unobscured());
    });
    ui.cx.simulate_keystrokes("escape");
    ui.step(|d, _, _| assert!(d.browser_unobscured()));
}

#[cfg(any(target_os = "macos", windows))]
#[gpui::test]
fn background_browser_request_cannot_replace_document_under_search(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let _dir = open_file(&mut ui, "draft");
    let (tx, requests) = mpsc::channel(1);
    let (enabled, _watch) = tokio::sync::watch::channel(false);
    ui.step(|d, w, cx| {
        d.listen_browser(
            d.active.unwrap(),
            runtime::BrowserConnection { requests, enabled },
            cx,
        );
        d.show_search(w, cx);
    });
    let (reply, mut result) = oneshot::channel();
    tx.try_send(oven_client::BrowserRequest {
        action: oven_app::browser::BrowserAction::Snapshot,
        reply,
    })
    .unwrap();
    ui.cx.run_until_parked();
    assert!(matches!(result.try_recv(), Ok(Err(e)) if e.contains("obscured")));
    ui.step(|d, w, cx| {
        assert_eq!(
            d.active_session().unwrap().dock.active,
            Some(Tool::Document(DOCUMENT.into()))
        );
        assert!(d.sidebar.search.read(cx).focus.is_focused(w));
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn turn_changes_keep_each_reply_scoped_and_hide_net_zero(cx: &mut TestAppContext) {
    use crate::model::{WorkspaceChanges, outcome::Outcome};
    use oven_app::{ChangeKind, ChangedFile, TurnChanges};
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(gpui::size(px(1580.), px(940.)));
    ui.step(|_, _, cx| cx.set_reduce_motion(true));
    ui.session(|c, _, cx| {
        let mut frame = c.frame.clone();
        let history = Arc::make_mut(&mut frame.history);
        history.blocks.clear();
        for (i, name) in ["first", "second", "zero"].iter().enumerate() {
            let mut edit = Block::new(BlockKind::Tool("edit".into()), "ok");
            edit.file = Some((DOCUMENT.into(), true));
            edit.message_index = Some(i * 3 + 1);
            edit.outcome = Some(Arc::new(Outcome::Edit {
                added: 7,
                removed: 1,
                undo: Some(vec![("old".into(), name.to_string())].into()),
            }));
            let mut reply = Block::new(BlockKind::Assistant, *name);
            reply.message_index = Some(i * 3 + 2);
            let files = if i == 2 {
                vec![]
            } else {
                vec![ChangedFile {
                    undo_fingerprint: None,
                    path: DOCUMENT.into(),
                    kind: ChangeKind::Modified,
                    lines: Some((1, 1)),
                    preview: Some(format!("- old\n+ {name}")),
                }]
            };
            reply.workspace = Some(WorkspaceChanges::new(
                &Arc::new(TurnChanges {
                    id: name.to_string(),
                    files: files.len(),
                    inline: Some(files.into()),
                    added: 1,
                    removed: 1,
                    ..Default::default()
                }),
                None,
            ));
            history.blocks.extend([
                Arc::new(Block::new(BlockKind::User, "edit")),
                Arc::new(edit),
                Arc::new(reply),
            ]);
        }
        c.update(frame, cx);
    });
    assert!(ui.cx.debug_bounds("turn-results-8").is_none());
    // A tool result and a preview alone cannot authorize workspace undo.
    assert!(ui.cx.debug_bounds("turn-undo-0").is_none());
    for (button, text) in [
        ("turn-changes-2", "first"),
        ("turn-changes-5", "second"),
        ("turn-changes-2", "first"),
    ] {
        click(&mut ui, button);
        ui.session(|c, _, _| {
            assert_eq!(c.dock.active, Some(Tool::Changes));
            assert_eq!(c.shown_files()[0].diff(), format!("- old\n+ {text}"));
        });
    }
    ui.step(|d, w, cx| d.select_tool(Some(Tool::Changes), w, cx));
    ui.session(|c, _, _| assert!(c.shown_files().is_empty()));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn workspace_undo_reverses_partial_edits_across_path_aliases(cx: &mut TestAppContext) {
    use crate::model::{WorkspaceChanges, outcome::Outcome};
    use oven_app::{ChangeKind, ChangedFile, Incomplete, TurnChanges};
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(gpui::size(px(1580.), px(940.)));
    ui.step(|_, _, cx| cx.set_reduce_motion(true));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(DOCUMENT);
    let final_text = "let x = 2;\nlet y = 4;\n";
    std::fs::write(&path, final_text).unwrap();
    ui.session(|c, _, cx| {
        c.root = dir.path().to_owned();
        let mut frame = c.frame.clone();
        let history = Arc::make_mut(&mut frame.history);
        history.blocks = vec![Arc::new(Block::new(BlockKind::User, "edit"))];
        for (file, before, after) in [
            (DOCUMENT.to_owned(), "1", "2"),
            (format!("./{DOCUMENT}"), "3", "4"),
        ] {
            let mut edit = Block::new(BlockKind::Tool("edit".into()), "ok");
            edit.file = Some((file, true));
            edit.message_index = Some(history.blocks.len());
            edit.outcome = Some(Arc::new(Outcome::Edit {
                added: 1,
                removed: 1,
                undo: Some(vec![(before.into(), after.into())].into()),
            }));
            history.blocks.push(Arc::new(edit));
        }
        let mut answer = Block::new(BlockKind::Assistant, "done");
        answer.message_index = Some(3);
        answer.workspace = Some(WorkspaceChanges::new(
            &Arc::new(TurnChanges {
                id: "partial".into(),
                files: 2,
                added: 3,
                removed: 3,
                incomplete: Some(Incomplete::Unsupported),
                inline: Some(
                    [DOCUMENT, "shell.txt"]
                        .map(|name| ChangedFile {
                            undo_fingerprint: (name == DOCUMENT).then(|| {
                                oven_app::session::changes::undo_fingerprint(
                                    final_text,
                                    "let x = 1;\nlet y = 3;\n",
                                )
                            }),
                            path: name.into(),
                            kind: ChangeKind::Modified,
                            lines: Some((1, 1)),
                            preview: None,
                        })
                        .into(),
                ),
                ..Default::default()
            }),
            None,
        ));
        history.blocks.push(Arc::new(answer));
        c.update(frame, cx);
    });
    ui.cx.run_until_parked();
    assert!(ui.cx.debug_bounds("turn-undo-1").is_none());
    // Even a unique replacement must not undo edits against a newer file.
    let later = format!("{final_text}unrelated\n");
    std::fs::write(&path, &later).unwrap();
    click(&mut ui, "turn-undo-0");
    ui.cx.run_until_parked();
    ui.session(|c, _, cx| {
        let doc = &c.dock.docs[Path::new(DOCUMENT)];
        assert!(!doc.dirty(cx));
        assert_eq!(doc.field.read(cx).text, later);
    });
    std::fs::write(&path, final_text).unwrap();
    // A matching end file is insufficient if history only provides one batch.
    ui.step(|s, w, cx| {
        let proof =
            oven_app::session::changes::undo_fingerprint(final_text, "let x = 1;\nlet y = 3;\n");
        let edits = vec![("1".into(), "2".into())].into();
        s.open_result(
            DOCUMENT.into(),
            crate::desktop::workbench::DocumentAction::Undo(vec![edits], Some(proof)),
            w,
            cx,
        );
    });
    ui.cx.run_until_parked();
    ui.session(|c, _, cx| {
        let doc = &c.dock.docs[Path::new(DOCUMENT)];
        assert!(!doc.dirty(cx));
        assert_eq!(doc.field.read(cx).text, final_text);
    });
    click(&mut ui, "turn-undo-0");
    ui.cx.run_until_parked();
    ui.session(|c, _, cx| {
        let doc = &c.dock.docs[Path::new(DOCUMENT)];
        assert!(doc.dirty(cx));
        assert_eq!(doc.field.read(cx).text, "let x = 1;\nlet y = 3;\n");
    });
    assert_eq!(std::fs::read_to_string(path).unwrap(), final_text);
}

#[cfg(debug_assertions)]
#[gpui::test]
fn workspace_manifest_waits_for_expansion_and_panel_uses_the_latest_request(
    cx: &mut TestAppContext,
) {
    use crate::model::WorkspaceChanges;
    use oven_app::{ChangeKind, ChangedFile, TurnChanges, session::changes::Source};

    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(gpui::size(px(1580.), px(940.)));
    ui.step(|_, _, cx| cx.set_reduce_motion(true));
    let dir = tempfile::tempdir().unwrap();
    let source = Source::session(dir.path(), "history").unwrap();
    let folder = dir.path().join("history.assets/changes");
    std::fs::create_dir_all(&folder).unwrap();
    let summary = Arc::new(TurnChanges {
        id: uuid::Uuid::now_v7().to_string(),
        files: 9,
        added: 9,
        ..Default::default()
    });
    let turn = WorkspaceChanges::new(&summary, Some(&source));
    ui.session(|c, _, cx| {
        let mut frame = c.frame.clone();
        let mut reply = Block::new(BlockKind::Assistant, "done");
        reply.workspace = Some(turn.clone());
        Arc::make_mut(&mut frame.history).blocks = vec![
            Arc::new(Block::new(BlockKind::User, "edit")),
            Arc::new(reply),
        ];
        c.update(frame, cx);
    });
    ui.cx.run_until_parked();
    ui.session(|c, _, _| assert!(c.manifests.get(&turn).is_none()));
    let files = (0..9)
        .map(|i| ChangedFile {
            undo_fingerprint: None,
            path: format!("file-{i}"),
            kind: ChangeKind::Added,
            lines: Some((1, 0)),
            preview: Some(format!("@@ -0,0 +1 @@\n+line {i}\n")),
        })
        .collect::<Vec<_>>();
    std::fs::write(
        folder.join(&summary.id),
        serde_json::to_vec(&files).unwrap(),
    )
    .unwrap();
    click(&mut ui, "turn-toggle-1");
    ui.cx.run_until_parked();
    ui.session(|c, _, _| {
        assert_eq!(c.manifests.get(&turn).unwrap().len(), 9);
        assert!(c.workspace_changes.is_none());
    });
    click(&mut ui, "workspace-file-0");
    ui.cx.run_until_parked();
    ui.session(|c, _, _| {
        assert_eq!(c.shown_files()[0].diff(), "@@ -0,0 +1 @@\n+line 0");
        assert_eq!(c.files.state.item_count(), 10);
    });
    ui.step(|app, _, cx| {
        let id = app.active.unwrap();
        app.open_workspace_changes(id, turn.clone(), None, cx);
        app.open_workspace_changes(id, turn.clone(), Some("file-0".into()), cx);
    });
    ui.cx.run_until_parked();
    ui.session(|c, _, _| assert_eq!(c.files.state.item_count(), 10));
    ui.step(|app, w, cx| {
        app.open_workspace_changes(app.active.unwrap(), turn.clone(), None, cx);
        app.select_tool(Some(Tool::Changes), w, cx);
    });
    ui.cx.run_until_parked();
    ui.session(|c, _, _| assert!(c.workspace_changes.is_none()));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn workspace_undo_stays_disabled_in_a_rewound_execution(cx: &mut TestAppContext) {
    use crate::model::Projection;
    use oven_app::{HistoryEntry, TurnChanges};
    use oven_llm::{ContentBlock, Message};

    let mut ui = Ui::new(cx);
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(DOCUMENT), "a=1\nb=2\nc=3\n").unwrap();
    let mut state = fixture::state();
    state.history = [
        Message::user_text("edit"),
        Message::assistant(vec![ContentBlock::tool_use(
            "edit",
            "file_edit",
            serde_json::json!({"path": DOCUMENT, "edit": [{"old_string":"1", "new_string":"2"}]}),
        )]),
        Message::tool_result("edit", "ok", false),
        Message::assistant(vec![
            ContentBlock::text("running a script"),
            ContentBlock::tool_use("script", "bash", serde_json::json!({"command":"script"})),
        ]),
        Message::tool_result("script", "ok", false),
    ]
    .map(|message| HistoryEntry {
        message: Arc::new(message),
        timestamp: 1,
        model: None,
        thinking_ms: None,
    })
    .into();
    let summary = TurnChanges {
        message_count: 7,
        files: 1,
        ..Default::default()
    };
    for truncated in [false, true] {
        if truncated {
            state.turn_changes = Arc::new([(4, summary.retained_prefix(2).unwrap())].into());
        }
        let frame = Projection::new(state.clone(), None).snapshot();
        ui.session(|c, _, cx| {
            c.root = dir.path().into();
            c.update(frame, cx);
        });
        ui.cx.run_until_parked();
        assert!(ui.cx.debug_bounds("turn-results-2").is_some());
        assert_eq!(ui.cx.debug_bounds("turn-undo-1").is_none(), truncated);
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn workspace_undo_uses_the_execution_span_across_injected_inputs(cx: &mut TestAppContext) {
    use crate::model::{WorkspaceChanges, outcome::Outcome};
    use oven_app::{ChangeKind, ChangedFile, TurnChanges, session::changes::undo_fingerprint};
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(gpui::size(px(1580.), px(940.)));
    ui.step(|_, _, cx| cx.set_reduce_motion(true));
    let dir = tempfile::tempdir().unwrap();
    let original = "x=1\ny=3\n";
    let current = "x=2\ny=4\n";
    std::fs::write(dir.path().join(DOCUMENT), current).unwrap();
    std::fs::write(dir.path().join("mixed"), "a=1\nb=2\nc=3\n").unwrap();
    ui.session(|c, _, cx| {
        c.root = dir.path().into();
        let mut frame = c.frame.clone();
        let history = Arc::make_mut(&mut frame.history);
        let block = |index, kind, text: &str| {
            let mut row = Block::new(kind, text);
            row.message_index = Some(index);
            row
        };
        let edit = |index, path: &str, before: &str, after: &str| {
            let mut row = block(index, BlockKind::Tool("edit".into()), "ok");
            row.file = Some((path.into(), true));
            row.outcome = Some(Arc::new(Outcome::Edit {
                added: 1,
                removed: 1,
                undo: Some(vec![(before.into(), after.into())].into()),
            }));
            Arc::new(row)
        };
        let mut answer = block(10, BlockKind::Assistant, "done");
        answer.workspace = Some(WorkspaceChanges::new(
            &Arc::new(TurnChanges {
                id: "with-notice".into(),
                message_count: 11,
                files: 2,
                inline: Some(
                    [DOCUMENT, "mixed"]
                        .map(|path| ChangedFile {
                            path: path.into(),
                            kind: ChangeKind::Modified,
                            lines: Some((1, 1)),
                            preview: None,
                            undo_fingerprint: (path == DOCUMENT)
                                .then(|| undo_fingerprint(current, original)),
                        })
                        .into(),
                ),
                ..Default::default()
            }),
            None,
        ));
        history.blocks = vec![
            Arc::new(block(0, BlockKind::User, "edit")),
            edit(1, "mixed", "1", "2"),
            edit(3, DOCUMENT, "1", "2"),
            Arc::new(block(5, BlockKind::Assistant, "running a script")),
            Arc::new(block(5, BlockKind::Tool("shell".into()), "ok")),
            Arc::new(block(7, BlockKind::User, "[subagent notice] ready")),
            edit(8, DOCUMENT, "3", "4"),
            Arc::new(answer),
        ];
        c.update(frame, cx);
    });
    ui.cx.run_until_parked();
    // The intermediate reply must never expose the unverified legacy action.
    assert!(ui.cx.debug_bounds("turn-undo-1").is_none());
    assert!(ui.cx.debug_bounds("turn-results-3").is_none());
    click(&mut ui, "turn-undo-0");
    ui.cx.run_until_parked();
    ui.session(|c, _, cx| {
        let doc = &c.dock.docs[Path::new(DOCUMENT)];
        assert!(doc.dirty(cx));
        assert_eq!(doc.field.read(cx).text, original);
    });
    assert_eq!(
        std::fs::read_to_string(dir.path().join(DOCUMENT)).unwrap(),
        current
    );
}
