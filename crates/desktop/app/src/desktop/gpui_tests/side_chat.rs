use super::{
    questions::{ask_question, request_approval},
    *,
};
use crate::runtime::preferences::{Appearance, General};
use gpui::size;
use oven_app::{InputId, PluginProgress, QueuedInputView};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

fn add_child(
    d: &mut Desktop,
    cx: &mut Context<Desktop>,
) -> (LocalSessionId, LocalSessionId, UnboundedReceiver<Command>) {
    let parent = d.active.unwrap();
    let main = d.sessions.get_mut(&parent).unwrap();
    main.frame.levels.session.id = Some("parent".into());
    main.frame.levels.session.persisted = true;
    let child = fixture::add_session(d, cx);
    let c = d.sessions.get_mut(&child).unwrap();
    let (tx, rx) = unbounded_channel();
    c.tx = tx;
    c.chat.origin = Some(Arc::new(oven_store::chat::Anchor {
        session: "parent".to_owned(),
        message: oven_store::chat::MessageKey {
            index: 1,
            timestamp: 20,
            block: 0,
            digest: [0; 32],
        },
        start: 0,
        text: "excerpt".into(),
    }));
    (parent, child, rx)
}

fn show_popup(ui: &mut Ui, question: bool) -> (LocalSessionId, UnboundedReceiver<Command>) {
    ui.step(|d, w, cx| {
        let (parent, child, rx) = add_child(d, cx);
        if question {
            ask_question(d, cx);
        }
        d.active = Some(parent);
        d.show_side(child, point(px(400.), w.viewport_size().height * 0.5), cx);
        (child, rx)
    })
}

#[gpui::test]
fn loop_stages_fit_above_the_side_composer(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (child, _rx) = show_popup(&mut ui, false);
    ui.step(|d, _, cx| {
        let c = d.sessions.get_mut(&child).unwrap();
        let mut frame = c.frame.clone();
        frame.plugin_status = Arc::new([("loop".into(), "Review 12".into())].into());
        frame.plugin_progress = Arc::new(
            [(
                "loop".into(),
                PluginProgress {
                    current: 2,
                    total: 2,
                    detail: Some("checking ".repeat(14)),
                },
            )]
            .into(),
        );
        c.update(frame, cx);
    });
    for window in [crate::minimum_size(), size(px(1080.), px(760.))] {
        ui.cx.simulate_resize(window);
        for appearance in [Appearance::Light, Appearance::Dark] {
            for lang in Locale::ALL {
                ui.step(|d, _, cx| {
                    d.lang = lang;
                    cx.set_global(lang);
                    cx.global_mut::<General>().appearance = appearance;
                });
                ui.advance_frame(16);
                let popup = ui.cx.debug_bounds("side-popup").unwrap();
                let row = ui.cx.debug_bounds("workflow-0").unwrap();
                let editor = ui.cx.debug_bounds("side-composer").unwrap();
                let review = ui.cx.debug_bounds("loop-review").unwrap();
                assert!(row.is_contained_within(&popup) && row.bottom() <= editor.top());
                assert!(
                    review.is_contained_within(&row),
                    "{lang:?} {row:?} {review:?}"
                );
                assert!(ui.cx.debug_bounds("workflow-meter-0").is_none());
            }
        }
    }
}

fn long_popup_reply(ui: &mut Ui, child: LocalSessionId) -> gpui::ListState {
    ui.step(|d, _, cx| {
        let c = d.sessions.get_mut(&child).unwrap();
        let mut frame = c.frame.clone();
        Arc::make_mut(&mut frame.history).blocks = vec![
            Arc::new(Block::new(BlockKind::User, "Question")),
            Arc::new(Block::new(
                BlockKind::Assistant,
                "Long reply\n\n".repeat(160),
            )),
        ];
        c.update(frame, cx);
        c.list.scroll_to(gpui::ListOffset {
            item_ix: 1,
            offset_in_item: px(0.),
        });
        c.list.clone()
    })
}

#[gpui::test]
fn popup_count_reveals_its_own_waiting_messages(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (child, _rx) = show_popup(&mut ui, false);
    let list = ui.step(|d, _, cx| {
        let c = d.sessions.get_mut(&child).unwrap();
        let mut frame = c.frame.clone();
        frame.levels.phase = AppPhase::Running {
            turn_id: TurnId::next(),
        };
        frame.live = vec![Arc::new(Block::new(
            BlockKind::Assistant,
            "Answer\n\n".repeat(40),
        ))];
        frame.queued_inputs = Arc::new(
            (0..8)
                .map(|i| QueuedInputView {
                    id: InputId::next(),
                    label: format!("follow-up {i}"),
                    deferred: true,
                    delivery: Some(oven_app::Delivery::NextTurn),
                })
                .collect(),
        );
        c.update(frame, cx);
        c.list.clone()
    });
    ui.advance_frame(16);
    assert!(!list.is_following_tail());
    let jump = ui.cx.debug_bounds("jump-latest").unwrap();
    assert!(jump.is_contained_within(&ui.cx.debug_bounds("side-popup").unwrap()));
    ui.cx.simulate_click(jump.center(), Default::default());
    ui.advance_frame(16);
    assert!(list.is_following_tail());
    let last = ui.cx.debug_bounds("waiting-message-7").unwrap();
    assert!(last.bottom() <= ui.cx.debug_bounds("side-composer").unwrap().top());
    assert!(ui.cx.debug_bounds("jump-latest").is_none());
}

#[gpui::test]
fn short_popup_scrolls_a_long_reply(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (child, _rx) = show_popup(&mut ui, false);
    let list = long_popup_reply(&mut ui, child);
    ui.step(|d, _, cx| {
        d.sessions[&child].composer.draft.update(cx, |field, cx| {
            field.set("line\n".repeat(10), cx);
        });
    });
    ui.advance_frame(16);
    let viewport = list.viewport_bounds();
    assert!(
        viewport.size.height > px(0.) && viewport.size.height < px(crate::ui::HEADER),
        "{viewport:?}"
    );
    for (reduce_motion, delta) in [
        (false, gpui::ScrollDelta::Pixels(point(px(0.), -px(8.)))),
        (true, gpui::ScrollDelta::Lines(point(0., -1.))),
    ] {
        ui.step(|_, _, cx| cx.set_reduce_motion(reduce_motion));
        let before = list.bounds_for_item(1).unwrap().top();
        ui.cx.simulate_event(gpui::ScrollEvent {
            position: viewport.center(),
            delta,
            ..Default::default()
        });
        assert!(list.bounds_for_item(1).unwrap().top() < before);
    }
}

#[gpui::test]
fn popup_quote_reveals_the_line_without_the_main_header(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (child, _rx) = show_popup(&mut ui, false);
    let list = long_popup_reply(&mut ui, child);
    assert_eq!(
        list.bounds_for_item(1).unwrap().top(),
        list.viewport_bounds().top()
    );
    let block = "text-1-0-1";
    let position = ui.cx.debug_bounds(block).unwrap().origin + point(px(5.), px(8.));
    ui.cx.simulate_event(gpui::MouseDownEvent {
        position,
        button: gpui::MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    ui.cx
        .simulate_mouse_up(position, gpui::MouseButton::Left, Default::default());
    let quote = ui.cx.debug_bounds("selection-quote").unwrap();
    ui.cx.simulate_click(quote.center(), Default::default());
    ui.step(|_, _, _| list.scroll_to_end());
    assert!(ui.cx.debug_bounds(block).is_none());
    let chip = ui.cx.debug_bounds("quote-0").unwrap();
    ui.cx.simulate_click(chip.center(), Default::default());
    ui.advance_frame(32);
    let line = ui.cx.debug_bounds(block).unwrap();
    assert!((line.top() - list.viewport_bounds().top() - px(24.)).abs() < px(1.));
}

#[gpui::test]
fn long_question_fits_popup_and_supports_keyboard_selection(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (child, _rx) = show_popup(&mut ui, true);
    ui.cx.simulate_keystrokes("down");
    ui.step(|d, _, cx| {
        assert_eq!(d.sessions[&child].prompt.selected, Some(0));
        d.sessions[&child]
            .prompt
            .answer
            .update(cx, |field, cx| field.set("line\n".repeat(10), cx));
    });
    // With a nonempty answer, arrows move the caret instead of changing the option.
    ui.cx.simulate_keystrokes("up");
    let (answer, selected) = ui.step(|d, _, cx| {
        let c = &d.sessions[&child];
        (c.prompt.answer.read(cx).bounds(), c.prompt.selected)
    });
    let popup = ui.cx.debug_bounds("side-popup").unwrap();
    let send = ui.cx.debug_bounds("side-send").unwrap();
    assert!(answer.size.height > px(24.));
    assert!(answer.bottom() <= popup.bottom() && send.bottom() <= popup.bottom());
    assert_eq!(selected, None);
}

#[gpui::test]
fn popup_fits_the_whole_question_and_requires_confirmation(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (child, mut rx) = show_popup(&mut ui, false);
    ui.step(|d, _, cx| questions::set_question(d, child, questions::formats(2), cx));
    let (question, options) = ui.step(|d, _, _| {
        let prompt = &d.sessions[&child].prompt;
        (prompt.question.bounds(), prompt.options.bounds())
    });
    let line = ui.cx.debug_bounds("text-0-0-0").unwrap();
    assert_eq!(line.intersect(&question), line);
    for choice in ["option-0", "option-1"] {
        let row = ui.cx.debug_bounds(choice).unwrap();
        assert_eq!(row.intersect(&options), row);
        ui.cx.simulate_click(row.center(), Default::default());
        assert!(rx.try_recv().is_err());
    }
    let skip = ui.cx.debug_bounds("skip-question").unwrap();
    let send = ui.cx.debug_bounds("side-send").unwrap();
    let stop = ui.cx.debug_bounds("side-cancel").unwrap();
    assert!(skip.right() <= send.left() && send.right() <= stop.left());
    ui.cx.simulate_click(send.center(), Default::default());
    assert!(matches!(rx.try_recv(), Ok(Command::Respond {
        response: UserResponse::Answer(AnswerResponse::Answered { answer }), ..
    }) if answer == "HTML"));
    assert!(rx.try_recv().is_err());
}

#[gpui::test]
fn popup_approval_requires_an_explicit_keyboard_choice(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (child, mut rx) = show_popup(&mut ui, false);
    let request = request_approval(&mut ui, child);
    ui.cx.simulate_keystrokes("enter");
    assert!(rx.try_recv().is_err());
    ui.cx.simulate_keystrokes("down enter");
    assert!(matches!(rx.try_recv(), Ok(Command::Respond {
        request_id,
        response: UserResponse::Approval(oven_app::ApprovalDecision::Rejected),
    }) if request_id == request));
}

#[gpui::test]
fn simultaneous_approvals_follow_focus_from_side_chat_back_to_parent(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (child, mut side_rx) = show_popup(&mut ui, false);
    let (tx, mut main_rx) = unbounded_channel();
    let parent = ui.step(|d, _, _| {
        d.active_session_mut().unwrap().tx = tx;
        d.active.unwrap()
    });
    let side_request = request_approval(&mut ui, child);
    ui.cx.simulate_keystrokes("down");
    let main_request = request_approval(&mut ui, parent);
    ui.step(|d, w, cx| {
        assert!(
            d.sessions[&child]
                .prompt
                .answer
                .read(cx)
                .focus
                .is_focused(w)
        );
        assert_eq!(d.sessions[&parent].prompt.selected, None);
    });
    assert!(main_rx.is_empty() && side_rx.is_empty());
    ui.cx.simulate_keystrokes("enter");
    assert!(matches!(side_rx.try_recv(), Ok(Command::Respond {
        request_id,
        response: UserResponse::Approval(oven_app::ApprovalDecision::Rejected),
    }) if request_id == side_request));
    assert!(main_rx.is_empty());
    ui.cx.simulate_keystrokes("escape enter");
    ui.step(|d, w, cx| {
        assert!(d.side_id().is_none());
        assert!(
            d.sessions[&parent]
                .prompt
                .answer
                .read(cx)
                .focus
                .is_focused(w)
        );
    });
    assert!(main_rx.is_empty());
    ui.cx.simulate_keystrokes("up enter");
    assert!(matches!(main_rx.try_recv(), Ok(Command::Respond {
        request_id,
        response: UserResponse::Approval(oven_app::ApprovalDecision::Approved),
    }) if request_id == main_request));
    assert!(main_rx.is_empty() && side_rx.is_empty());
}

#[gpui::test]
fn usage_and_schedule_editor_leave_side_approval_for_explicit_review(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (child, mut rx) = show_popup(&mut ui, false);
    let request = request_approval(&mut ui, child);
    ui.cx.dispatch_action(crate::desktop::commands::Usage);
    let period = ui.step(|d, _, _| d.usage.as_ref().unwrap().period);
    ui.cx.simulate_keystrokes("left up enter");
    ui.step(|d, _, _| {
        assert_ne!(d.usage.as_ref().unwrap().period, period);
        assert!(d.side_id().is_none());
        assert_eq!(d.sessions[&child].prompt.selected, None);
    });
    assert!(rx.is_empty());
    ui.cx.simulate_keystrokes("escape");
    ui.step(|d, _, cx| d.show_side(child, point(px(400.), px(300.)), cx));
    ui.cx
        .dispatch_action(crate::desktop::commands::ScheduledTasks);
    ui.cx
        .simulate_keystrokes("n r e p o r t tab a down enter b");
    ui.step(|d, _, cx| {
        let form = d.schedules.as_ref().unwrap().form.as_ref().unwrap();
        assert_eq!(form.name.read(cx).text, "report");
        assert_eq!(form.prompt.read(cx).text, "a\nb");
        assert!(d.side_id().is_none());
        assert_eq!(d.sessions[&child].prompt.selected, None);
    });
    ui.cx.simulate_keystrokes("escape escape");
    assert!(rx.is_empty());
    ui.step(|d, _, cx| {
        assert!(d.schedules.is_none());
        d.show_side(child, point(px(400.), px(300.)), cx);
    });
    ui.cx.simulate_keystrokes("up enter");
    assert!(matches!(rx.try_recv(), Ok(Command::Respond {
        request_id,
        response: UserResponse::Approval(oven_app::ApprovalDecision::Approved),
    }) if request_id == request));
    assert!(rx.is_empty());
}

#[gpui::test]
fn side_chat_setup_opens_only_for_a_nonempty_draft(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (child, rx) = show_popup(&mut ui, false);
    ui.cx.simulate_keystrokes("enter");
    ui.step(|d, _, _| assert_eq!(d.side_id(), Some(child)));
    ui.cx.simulate_input("Explain the quote");
    ui.cx.simulate_keystrokes("enter");
    ui.step(|d, _, cx| {
        assert!(d.side_id().is_none());
        assert_eq!(d.active, Some(child));
        let session = &d.sessions[&child];
        assert_eq!(session.panel(), Panel::Providers);
        assert_eq!(session.composer.draft.read(cx).text, "Explain the quote");
        assert!(rx.is_empty());
    });
}

#[gpui::test]
fn a_first_side_chat_quote_keeps_watch_text_in_the_user_message(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (child, mut rx) = show_popup(&mut ui, false);
    ui.step(|d, _, cx| {
        let c = d.sessions.get_mut(&child).unwrap();
        c.composer.draft.update(cx, |f, cx| f.set("/".into(), cx));
        assert!(c.command_suggestions(d.lang, cx).is_empty());
        c.composer
            .draft
            .update(cx, |f, cx| f.set("/watch after 1h".into(), cx));
        assert!(c.draft_needs_setup(cx));
        c.frame.levels.provider.has_api_key = true;
        d.submit_side(child, false, cx);
    });
    assert!(matches!(rx.try_recv(), Ok(Command::Submit {
        input: oven_app::Input::Chat(text)
    }) if text == "> /watch after 1h\n> excerpt\n"));
    assert!(rx.is_empty());
}

#[gpui::test]
fn switching_away_waits_for_the_first_side_chat_message_before_detaching(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (visibility, _rx) = tokio::sync::watch::channel(true);
    ui.step(|d, _, cx| {
        let (parent, child, mut rx) = add_child(d, cx);
        let c = d.sessions.get_mut(&child).unwrap();
        c.visible = Some(visibility);
        c.frame.levels.session.id = Some("child".to_string());
        c.frame.levels.provider.has_api_key = true;
        c.composer.draft.update(cx, |f, cx| f.set("why".into(), cx));
        c.send(cx);
        let Command::Submit {
            input: oven_app::Input::Chat(text),
        } = rx.try_recv().unwrap()
        else {
            panic!()
        };
        assert_eq!(text, "why\n> excerpt\n");
        let mut summary = oven_client::Summary {
            root: c.root.clone(),
            id: "child".into(),
            title: None,
            active: true,
            persisted: false,
            waiting: false,
            message_count: 0,
            end: None,
        };
        d.apply_directory(vec![summary.clone()], cx);
        d.set_active(Some(parent), cx);
        assert!(!d.sessions[&child].detached());
        summary.active = false;
        summary.persisted = true;
        summary.message_count = 2;
        summary.end = Some(oven_client::TurnEnd::Completed(TurnId::next()));
        d.apply_directory(vec![summary], cx);
        d.sync_saved_sessions(cx);
        let c = d.sessions.get_mut(&child).unwrap();
        let mut frame = c.frame.clone();
        frame.levels.session.persisted = true;
        frame.commands_processed = 1;
        let mut row = Block::new(BlockKind::User, text);
        row.message_index = Some(0);
        row.timestamp_ms = Some(100);
        let history = Arc::make_mut(&mut frame.history);
        history.message_count = 2;
        history.blocks = vec![
            Arc::new(row),
            Arc::new(Block::new(BlockKind::Assistant, "detail")),
        ];
        d.apply_frame(child, frame, cx);
        assert_eq!(d.sessions[&child].chat.links.len(), 1);
        assert!(d.sessions[&child].detached());
    });
}

#[gpui::test]
fn dismissed_popup_keeps_its_running_subagent_until_completion(cx: &mut TestAppContext) {
    use oven_app::{AgentId, NodeInfo, NodeStatus};
    let mut ui = Ui::new(cx);
    let (child, _commands) = show_popup(&mut ui, false);
    let (visible, _visibility) = tokio::sync::watch::channel(true);
    ui.step(|d, _, cx| {
        let session = d.sessions.get_mut(&child).unwrap();
        session.visible = Some(visible);
        let mut frame = session.frame.clone();
        frame.levels.session.id = Some("side".into());
        frame.levels.session.persisted = true;
        frame.levels.subagents = Arc::new(vec![NodeInfo {
            id: AgentId(42),
            dialog: Default::default(),
            name: "explore#1".into(),
            role: "explore".into(),
            label: "review".into(),
            background: true,
            parent: frame.levels.agent_id,
            status: NodeStatus::Pending,
            usage: Default::default(),
            tool_calls: 0,
            steps: 0,
            started_at: 0,
            finished_at: None,
        }]);
        d.apply_frame(child, frame.clone(), cx);
        d.close_side(cx);
        assert!(!d.sessions[&child].detached());
        Arc::make_mut(&mut frame.levels.subagents)[0].status = NodeStatus::Running {
            turn_id: TurnId::next(),
        };
        d.apply_frame(child, frame.clone(), cx);
        assert!(!d.sessions[&child].detached());
        assert!(!d.sidebar.can_evict(&d.sessions[&child], cx));
        Arc::make_mut(&mut frame.levels.subagents)[0].status = NodeStatus::Completed;
        d.apply_frame(child, frame, cx);
        assert!(d.sessions[&child].detached());
        assert!(d.sidebar.can_evict(&d.sessions[&child], cx));
    });
}

#[gpui::test]
fn popup_changes_open_the_child_workbench(cx: &mut TestAppContext) {
    use crate::{desktop::Tool, model::outcome::Outcome};
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(gpui::size(px(1080.), px(900.)));
    let (child, _rx) = show_popup(&mut ui, false);
    let parent = ui.step(|d, _, cx| {
        let c = d.sessions.get_mut(&child).unwrap();
        let mut frame = c.frame.clone();
        let mut edit = Block::new(BlockKind::Tool("edit".into()), "ok");
        edit.file = Some(("demo.txt".into(), true));
        edit.message_index = Some(1);
        edit.outcome = Some(Arc::new(Outcome::Edit {
            added: 1,
            removed: 0,
            undo: None,
        }));
        Arc::make_mut(&mut frame.history).blocks = vec![
            Arc::new(Block::new(BlockKind::User, "edit")),
            Arc::new(edit),
            Arc::new(Block::new(BlockKind::Assistant, "done")),
        ];
        c.update(frame, cx);
        d.active.unwrap()
    });
    let changes = ui.cx.debug_bounds("turn-changes-2").unwrap();
    ui.cx.simulate_click(changes.center(), Default::default());
    ui.step(|d, _, _| {
        assert_eq!(d.active, Some(child));
        assert!(d.side_id().is_none());
        assert_eq!(d.sessions[&child].dock.active, Some(Tool::Changes));
        assert!(d.sessions[&parent].dock.active.is_none());
    });
}

#[gpui::test]
fn attachment_picker_in_popup_only_updates_the_child(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (child, _rx) = show_popup(&mut ui, false);
    ui.step(|d, w, cx| {
        assert!(
            d.sessions[&child]
                .composer
                .draft
                .read(cx)
                .focus
                .is_focused(w)
        )
    });
    ui.cx.simulate_keystrokes("secondary-shift-i");
    assert!(cx.did_prompt_for_paths());
    let file = tempfile::NamedTempFile::new().unwrap();
    ui.step(|d, _, _| {
        d.sessions.get_mut(&child).unwrap().root = file.path().parent().unwrap().to_owned()
    });
    cx.simulate_path_prompt_response(|_| Some(vec![file.path().to_owned()]));
    ui.cx.run_until_parked();
    ui.step(|d, _, cx| {
        let get = |id: LocalSessionId| d.sessions[&id].composer.draft.read(cx).items.len();
        assert_eq!((get(d.active.unwrap()), get(child)), (0, 1));
    });
}

#[gpui::test]
fn escape_stops_only_the_side_reply_and_preserves_its_followup(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (child, mut rx) = show_popup(&mut ui, false);
    let turn = TurnId::next();
    ui.step(|d, _, cx| {
        let c = d.sessions.get_mut(&child).unwrap();
        c.frame.levels.provider.has_api_key = true;
        c.frame.levels.phase = AppPhase::Running { turn_id: turn };
        c.composer
            .draft
            .update(cx, |f, cx| f.set("保留追问".into(), cx));
    });
    assert!(ui.cx.debug_bounds("side-queue-stop-hint").is_some());
    assert!(ui.cx.debug_bounds("side-send").is_some());
    assert!(ui.cx.debug_bounds("side-cancel").is_none());
    assert!(ui.cx.debug_bounds("queue-stop-hint").is_none());
    ui.cx.simulate_keystrokes("escape");
    assert!(matches!(rx.try_recv(), Ok(Command::Cancel { turn_id }) if turn_id == turn));
    ui.step(|d, _, cx| {
        assert_eq!(d.side_id(), Some(child));
        let c = d.sessions.get_mut(&child).unwrap();
        assert_eq!(c.composer.draft.read(cx).text, "保留追问");
        c.frame.levels.phase = AppPhase::Idle;
    });
    assert!(ui.cx.debug_bounds("side-queue-stop-hint").is_none());
    ui.cx.simulate_keystrokes("escape");
    ui.step(|d, _, _| assert!(d.side_id().is_none()));
    assert!(rx.try_recv().is_err());
}

#[gpui::test]
fn popup_stop_targets_focused_chat(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (child, mut child_rx) = show_popup(&mut ui, false);
    let (tx, mut rx) = unbounded_channel();
    ui.step(|d, _, cx| {
        let c = d.active_session_mut().unwrap();
        c.tx = tx;
        c.frame.levels.phase = AppPhase::Running {
            turn_id: TurnId::next(),
        };
        d.sessions.get_mut(&child).unwrap().frame.levels.phase = AppPhase::Running {
            turn_id: TurnId::next(),
        };
        cx.notify();
    });
    ui.step(|d, w, cx| {
        assert!(
            d.sessions[&child]
                .composer_field()
                .read(cx)
                .focus
                .is_focused(w)
        )
    });
    ui.cx.dispatch_action(crate::desktop::commands::Stop);
    let parent_cancel = matches!(rx.try_recv(), Ok(Command::Cancel { .. }));
    let child_cancel = matches!(child_rx.try_recv(), Ok(Command::Cancel { .. }));
    assert_eq!((parent_cancel, child_cancel), (false, true));
}

#[gpui::test]
fn popup_mode_targets_focused_chat(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (child, mut child_rx) = show_popup(&mut ui, false);
    let (tx, mut rx) = unbounded_channel();
    ui.session(|c, _, cx| {
        c.tx = tx;
        cx.notify();
    });
    ui.step(|d, w, cx| {
        assert!(
            d.sessions[&child]
                .composer_field()
                .read(cx)
                .focus
                .is_focused(w)
        )
    });
    ui.cx
        .dispatch_action(crate::desktop::commands::Mode(oven_app::AgentMode::Ptc));
    let parent_mode = matches!(rx.try_recv(), Ok(Command::SetMode { .. }));
    let child_mode = matches!(child_rx.try_recv(), Ok(Command::SetMode { .. }));
    assert_eq!((parent_mode, child_mode), (false, true));
}

#[gpui::test]
fn popup_file_opens_editor(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (child, _rx) = show_popup(&mut ui, false);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("doc.txt");
    std::fs::write(&path, "hello").unwrap();
    ui.step(|d, _, cx| {
        for s in d.sessions.values_mut() {
            s.root = dir.path().to_owned();
        }
        d.attach_paths(vec![path], cx)
    });
    ui.cx.run_until_parked();
    let tile = ui.cx.debug_bounds("attachment-file-0").unwrap();
    ui.cx.simulate_click(tile.center(), Default::default());
    ui.cx.run_until_parked();
    ui.step(|d, _, _| {
        assert_eq!(d.active, Some(child));
        assert!(d.text_preview.is_none() && d.side_id().is_none());
        assert_eq!(
            d.sessions[&child].dock.docs[std::path::Path::new("doc.txt")]
                .original
                .as_deref(),
            Some("hello")
        );
    });
}

#[gpui::test]
fn search_dismisses_popup(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (_child, _rx) = show_popup(&mut ui, false);
    ui.cx.dispatch_action(crate::desktop::commands::Find);
    ui.step(|d, w, cx| {
        assert!(d.sidebar.filtering && d.sidebar.search.read(cx).focus.is_focused(w));
        assert!(d.side_id().is_none(), "side popover still above search");
    });
}

#[gpui::test]
fn settings_take_focus_away_from_side_approvals(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (child, mut rx) = show_popup(&mut ui, false);
    request_approval(&mut ui, child);
    ui.cx.dispatch_action(crate::desktop::commands::Settings);
    ui.step(|d, _, _| {
        assert!(d.preferences.open);
        assert!(d.side_id().is_none());
    });
    ui.cx.simulate_keystrokes("down down enter");
    assert!(rx.try_recv().is_err());
}

#[gpui::test]
fn search_must_not_approve_tools(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (child, mut rx) = show_popup(&mut ui, false);
    request_approval(&mut ui, child);
    ui.cx.simulate_keystrokes("secondary-f");
    ui.step(|d, w, cx| {
        assert!(d.sidebar.filtering && d.sidebar.search.read(cx).focus.is_focused(w));
    });
    ui.cx.simulate_keystrokes("down down enter");
    assert!(rx.try_recv().is_err());
}

#[gpui::test]
fn unfocused_approval_ignores_navigation_and_enter(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (child, mut rx) = show_popup(&mut ui, false);
    request_approval(&mut ui, child);
    ui.step(|d, w, cx| d.focus.focus(w, cx));
    ui.cx.simulate_keystrokes("down down enter");
    ui.step(|d, _, _| assert_eq!(d.sessions[&child].prompt.selected, None));
    assert!(rx.try_recv().is_err());
}

#[gpui::test]
fn quit_checks_hidden_side_input_without_showing_its_contents(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (child, _rx) = show_popup(&mut ui, false);
    ui.step(|d, _, cx| {
        d.sessions[&child]
            .composer
            .draft
            .update(cx, |f, cx| f.set("private draft".into(), cx));
        d.close_side(cx);
    });
    ui.cx.dispatch_action(crate::desktop::commands::Quit);
    let (_, detail) = ui.cx.pending_prompt().unwrap();
    assert!(detail.contains(Locale::En.get(Key::SideChat)));
    assert!(!detail.contains("private draft"));
    ui.cx.simulate_prompt_answer("Cancel");
    ui.step(|d, _, cx| {
        assert_eq!(
            d.sessions[&child].composer.draft.read(cx).text,
            "private draft"
        )
    });
}

#[gpui::test]
fn escape_closes_preview_then_popup_and_restores_each_input(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (child, mut rx) = show_popup(&mut ui, false);
    ui.step(|d, _, cx| {
        d.sessions[&child].composer.draft.update(cx, |f, cx| {
            f.set("question".into(), cx);
            f.insert_item(
                crate::ui::input::inline::Item::Paste {
                    text: "excerpt".into(),
                    lines: 1,
                },
                cx,
            );
        });
    });
    let paste = ui.cx.debug_bounds("paste-0").unwrap();
    ui.cx.simulate_click(paste.center(), Default::default());
    ui.step(|d, _, _| assert!(d.text_preview.is_some()));
    ui.cx.simulate_keystrokes("escape");
    ui.step(|d, w, cx| {
        assert!(d.text_preview.is_none());
        assert_eq!(d.side_id(), Some(child));
        assert!(
            d.sessions[&child]
                .composer_field()
                .read(cx)
                .focus
                .is_focused(w)
        );
    });
    ui.cx.simulate_keystrokes("escape");
    ui.step(|d, w, cx| {
        assert!(d.side_id().is_none());
        assert_eq!(
            d.sessions[&child].composer.draft.read(cx).text,
            "question\u{fffc}"
        );
        assert!(
            d.active_session()
                .unwrap()
                .composer_field()
                .read(cx)
                .focus
                .is_focused(w)
        );
    });
    assert!(rx.try_recv().is_err());
}

#[gpui::test]
fn escape_clears_side_selection_before_closing_the_popup(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (child, mut rx) = show_popup(&mut ui, false);
    ui.step(|d, _, cx| {
        let mut frame = d.sessions[&child].frame.clone();
        frame.live = vec![Arc::new(Block::new(BlockKind::Assistant, "select this"))];
        d.apply_frame(child, frame, cx);
    });
    let position = ui.cx.debug_bounds("text-0-0-0").unwrap().origin + point(px(2.), px(6.));
    ui.cx.simulate_event(gpui::MouseDownEvent {
        position,
        button: gpui::MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    ui.cx
        .simulate_mouse_up(position, gpui::MouseButton::Left, Default::default());
    ui.step(|d, _, _| assert!(d.sessions[&child].reading.has_selection()));
    ui.cx.simulate_keystrokes("escape");
    ui.step(|d, _, _| {
        assert_eq!(d.side_id(), Some(child));
        assert!(!d.sessions[&child].reading.has_selection());
    });
    ui.cx.simulate_keystrokes("escape");
    ui.step(|d, _, _| assert!(d.side_id().is_none()));
    assert!(rx.try_recv().is_err());
}
