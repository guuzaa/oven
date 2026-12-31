use super::{AppPhase, Command, Key, TestAppContext, TurnId, Ui, fixture, px};
use crate::model::{BlockKind, Projection, agent_event};
use crate::ui::input::inline::{Item, OBJECT};
use gpui::EntityInputHandler;
use oven_app::{
    AgentEvent, AppEventKind, AppState, CommandResult, Delivery, HistoryEntry, Input, InputId,
    QueuedInput, StreamEvent, TurnEvent, WATCH_MARK,
};
use oven_llm::Message;
use std::sync::Arc;
use tokio::sync::mpsc;

fn reconcile(ui: &mut Ui, projection: &mut Projection, state: &AppState) {
    projection.reconcile(state);
    ui.session(|s, _, cx| s.update(projection.snapshot(), cx));
}

fn observed_composer(cx: &mut TestAppContext) -> (Ui, mpsc::UnboundedReceiver<Command>) {
    let mut ui = Ui::new(cx);
    let (tx, rx) = mpsc::unbounded_channel();
    ui.step(|d, _, cx| {
        let id = d.active.unwrap();
        d.sessions.get_mut(&id).unwrap().tx = tx;
        d.observe_composer(id, cx);
    });
    (ui, rx)
}

fn submit(ui: &mut Ui, running: bool) -> (Projection, AppState, QueuedInput) {
    let mut state = fixture::state();
    state.levels.provider.has_api_key = true;
    if running {
        state.levels.phase = AppPhase::Running {
            turn_id: TurnId::next(),
        };
    }
    let projection = Projection::new(state.clone(), None);
    let input = ui.session(|session, _, cx| {
        cx.set_reduce_motion(false);
        let (tx, mut rx) = mpsc::unbounded_channel();
        session.tx = tx;
        session.update(projection.snapshot(), cx);
        session.set_draft("repeat", cx);
        session.send(cx);
        match rx.try_recv().unwrap() {
            Command::Submit { input } if !running => input,
            Command::Schedule { input, .. } if running => input,
            _ => panic!("unexpected command"),
        }
    });
    (projection, state, QueuedInput::new(input))
}

#[gpui::test]
fn local_commands_can_be_sent_without_provider_setup(cx: &mut TestAppContext) {
    for (command, args) in [("watch", " after 1h"), ("permissions", "")] {
        let (mut ui, mut rx) = observed_composer(cx);
        ui.cx.simulate_input(&format!("/{command}x"));
        ui.session(|c, _, cx| assert!(c.draft_needs_setup(cx)));
        ui.cx.simulate_keystrokes("backspace");
        if !args.is_empty() {
            ui.cx.simulate_input(args);
        }
        ui.session(|c, _, cx| assert!(!c.draft_needs_setup(cx), "{command}"));
        ui.click("send");
        if command == "permissions" {
            ui.session(|s, _, _| assert!(s.permission_menu.is_some()));
        } else {
            fixture::assert_slash(&mut rx, command, args.trim());
        }
        assert!(rx.try_recv().is_err());
        ui.session(|session, _, cx| assert!(session.draft(cx).text.is_empty()));
    }
}

#[gpui::test]
fn an_invalid_or_disabled_watch_preserves_the_draft_without_sending(cx: &mut TestAppContext) {
    for (enabled, draft) in [
        (true, "/watch after 0m"),
        (true, "/watch change .env"),
        (false, "/watch after 1h"),
    ] {
        let mut ui = Ui::new(cx);
        let mut rx = ui.capture_commands(|s, _, cx| {
            s.frame.levels.watch_available = enabled;
            s.set_draft(draft, cx);
            s.send(cx);
            assert_eq!(s.draft(cx).text, draft);
            assert!(s.error().is_some());
        });
        assert!(rx.try_recv().is_err());
    }
}

#[gpui::test]
fn watch_completion_accepts_a_file_argument_only_after_the_verb(cx: &mut TestAppContext) {
    let (mut ui, mut rx) = observed_composer(cx);
    ui.cx.simulate_input("/wat");
    ui.step(|d, _, cx| {
        let lang = d.lang;
        let c = d.active_session_mut().unwrap();
        c.frame.levels.watch_available = false;
        assert!(c.command_suggestions(lang, cx).is_empty());
        c.frame.levels.watch_available = true;
        assert!(c.command_argument(cx).is_none());
    });
    ui.cx.simulate_keystrokes("tab");
    ui.session(|s, _, cx| {
        assert_eq!(s.draft(cx).text, "/watch ");
        assert!(s.command_argument(cx).is_none());
    });
    ui.cx.simulate_input("ch");
    ui.cx.simulate_keystrokes("enter");
    ui.session(|s, _, cx| {
        assert_eq!(s.draft(cx).text, "/watch change ");
        assert!(matches!(
            s.command_argument(cx),
            Some((_, Key::CommandFile))
        ));
    });
    assert!(rx.try_recv().is_err());
    ui.cx.simulate_input("test result.txt");
    ui.cx.simulate_keystrokes("enter");
    fixture::assert_slash(&mut rx, "watch", "change test result.txt");
    assert!(rx.try_recv().is_err());
}

#[gpui::test]
fn a_running_watch_command_does_not_queue_or_capture_attachments(cx: &mut TestAppContext) {
    const TEXT: &str = "/watch change result.txt";
    let mut ui = Ui::new(cx);
    let mut rx = ui.capture_commands(|session, _, cx| {
        let mut frame = session.frame.clone();
        frame.start_turn();
        frame.levels.provider.has_api_key = true;
        session.update(frame, cx);
        session.set_draft(TEXT, cx);
    });
    assert!(!ui.visible("queue-stop-hint"));
    ui.session(|session, _, cx| {
        session.send(cx);
        assert!(session.draft(cx).text.is_empty());
        assert!(session.frame.outbox.waiting.is_empty());
    });
    fixture::assert_slash(&mut rx, "watch", "change result.txt");
    assert!(!ui.visible("waiting-clock-0"));
    ui.session(|session, _, cx| {
        let image = fixture::button_image();
        session.composer.draft.update(cx, |f, cx| {
            f.set(TEXT.into(), cx);
            f.insert_item(Item::Image(image), cx);
        });
        session.send(cx);
    });
    assert!(matches!(rx.try_recv(), Ok(Command::Schedule {
        input: Input::Images { text, images },
        delivery: Delivery::NextTurn
    }) if text.starts_with(TEXT) && images.len() == 1));
    assert!(rx.try_recv().is_err());
}

#[gpui::test]
fn only_the_confirmed_user_bubble_moves_and_repeated_frames_do_not_restart_it(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::new(cx);
    let (mut projection, mut state, input) = submit(&mut ui, false);
    assert!(!ui.visible("user-bubble-0"));
    projection.applied(Ok(CommandResult::Submitted(input)));
    projection.reconcile(&state);
    let list = ui.session(|s, _, cx| {
        s.update(projection.snapshot(), cx);
        s.list.clone()
    });
    let start = ui.bounds("user-bubble-0");
    let slot = list.bounds_for_item(0).unwrap();
    let card = ui.bounds("composer");
    assert!(ui.visible("sending-bubble-0"));
    ui.advance_frame(70);
    state.levels.phase = AppPhase::Running {
        turn_id: TurnId::next(),
    };
    reconcile(&mut ui, &mut projection, &state);
    let halfway = ui.bounds("user-bubble-0");
    assert!(halfway.top() < start.top());
    ui.advance_frame(70);
    ui.session(|s, _, cx| s.update(projection.snapshot(), cx));
    let end = ui.bounds("user-bubble-0");
    assert_eq!(start.top() - end.top(), px(4.));
    assert_eq!(start.size, end.size);
    assert_eq!(list.bounds_for_item(0), Some(slot));
    assert_eq!(ui.cx.debug_bounds("composer"), Some(card));
    assert!(!ui.visible("sending-bubble-0"));
}

#[gpui::test]
fn hiding_the_session_or_reducing_motion_skips_the_transition(cx: &mut TestAppContext) {
    for hidden in [false, true] {
        let mut ui = Ui::new(cx);
        let (mut projection, state, input) = submit(&mut ui, false);
        projection.applied(Ok(CommandResult::Submitted(input)));
        projection.reconcile(&state);
        ui.session(|s, _, cx| {
            cx.set_reduce_motion(!hidden);
            s.set_visible(!hidden);
            s.update(projection.snapshot(), cx);
            s.set_visible(true);
        });
        assert!(ui.visible("user-bubble-0"));
        assert!(!ui.visible("sending-bubble-0"));
        ui.step(|_, _, cx| cx.set_reduce_motion(false));
        ui.advance_frame(16);
        assert!(!ui.visible("sending-bubble-0"));
    }
}

fn appended(state: &AppState, id: InputId) -> AppEventKind {
    agent_event(
        state.levels.agent_id,
        state.levels.phase.turn_id().unwrap(),
        1,
        AgentEvent::Turn(TurnEvent::UserAppended {
            id: Some(id),
            text: "repeat".into(),
        }),
    )
}

#[gpui::test]
fn watch_events_remain_clock_rows_after_history_reconciliation(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let mut state = fixture::state();
    let turn_id = TurnId::next();
    state.levels.phase = AppPhase::Running { turn_id };
    let mut projection = Projection::new(state.clone(), None);
    let text = "Watch #12 · changed";
    projection.event(&agent_event(
        state.levels.agent_id,
        turn_id,
        1,
        AgentEvent::Turn(TurnEvent::NoticeAppended { text: text.into() }),
    ));
    let before = projection.snapshot();
    assert_eq!(before.live[0].kind, BlockKind::Watch(12, Key::WatchChanged));
    state.levels.phase = AppPhase::Idle;
    state.history = Arc::from([HistoryEntry {
        timestamp: 1,
        message: Arc::new(Message::user_text(format!("{WATCH_MARK} {text}"))),
        thinking_ms: None,
        model: None,
    }]);
    projection.reconcile(&state);
    let after = projection.snapshot();
    assert_eq!(after.history.blocks[0].kind, before.live[0].kind);
    assert_eq!(after.history.blocks[0].branch_action(), None);
    for frame in [before, after] {
        ui.session(|s, _, cx| s.update(frame, cx));
        ui.advance_frame(16);
        assert!(ui.visible("watch-notice-0"));
        assert!(!ui.visible("sending-bubble-0"));
    }
}

#[gpui::test]
fn queued_bubbles_appear_immediately_and_only_the_matching_id_settles(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (mut projection, state, input) = submit(&mut ui, true);
    ui.assert_visible(&["user-bubble-0", "sending-bubble-0", "waiting-clock-0"]);
    assert!(!ui.visible("unqueue-0"));
    ui.advance_frame(150);
    projection.applied(Ok(CommandResult::Accepted(input.id)));
    reconcile(&mut ui, &mut projection, &state);
    assert!(ui.visible("unqueue-0"));
    let remote = QueuedInput::new(Input::Chat("repeat".into()));
    for id in [remote.id, input.id] {
        projection.event(&appended(&state, id));
        reconcile(&mut ui, &mut projection, &state);
        assert!(ui.visible("user-bubble-0"));
        assert!(!ui.visible("sending-bubble-0"));
        assert_eq!(ui.visible("waiting-clock-0"), id == remote.id);
        ui.session(|s, _, _| {
            assert_eq!(s.frame.live.len() + s.frame.outbox.waiting.len(), 2);
            assert_eq!(s.list.item_count(), s.activity.len());
        });
    }
    assert!(!ui.visible("sending-bubble-1"));
}

#[gpui::test]
fn same_length_replacement_does_not_replay_queued_bubbles(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (mut projection, state, first) = submit(&mut ui, true);
    let second = ui.session(|session, _, cx| {
        let (tx, mut rx) = mpsc::unbounded_channel();
        session.tx = tx;
        session.set_draft("repeat", cx);
        session.send(cx);
        let Command::Schedule { input, .. } = rx.try_recv().unwrap() else {
            panic!("expected a queued follow-up")
        };
        QueuedInput::new(input)
    });
    for id in [first.id, second.id] {
        projection.applied(Ok(CommandResult::Accepted(id)));
    }
    let playing = |ui: &mut Ui| {
        ["sending-bubble-0", "sending-bubble-1", "sending-bubble-2"].map(|name| ui.visible(name))
    };
    assert_eq!(playing(&mut ui), [true, true, false]);
    ui.advance_frame(150);
    for _ in 0..3 {
        projection.event(&appended(&state, InputId::next()));
    }
    reconcile(&mut ui, &mut projection, &state);
    assert_eq!(playing(&mut ui), [false; 3]);

    // A coalesced frame can discard the previous suffix and replace all its rows.
    projection.lagged();
    for id in [second.id, InputId::next(), first.id] {
        projection.event(&appended(&state, id));
    }
    reconcile(&mut ui, &mut projection, &state);
    let immediate = playing(&mut ui);
    ui.advance_frame(150);
    projection.event(&appended(&state, InputId::next()));
    reconcile(&mut ui, &mut projection, &state);
    assert_eq!((immediate, playing(&mut ui)), ([false; 3], [false; 3]));
}

#[gpui::test]
fn deferred_image_keeps_its_thumbnail_and_never_replays(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let mut state = fixture::state();
    state.levels.provider.has_api_key = true;
    state.levels.phase = AppPhase::Running {
        turn_id: TurnId::next(),
    };
    let mut projection = Projection::new(state.clone(), None);
    let queued = ui.session(|session, _, cx| {
        let (tx, mut rx) = mpsc::unbounded_channel();
        session.tx = tx;
        session.update(projection.snapshot(), cx);
        let image = fixture::button_image();
        session
            .composer
            .draft
            .update(cx, |f, cx| f.insert_item(Item::Image(image), cx));
        session.send(cx);
        let Command::Schedule { input, .. } = rx.try_recv().unwrap() else {
            panic!()
        };
        assert!(matches!(input, Input::Images { .. }));
        QueuedInput::new(input)
    });
    projection.applied(Ok(CommandResult::Accepted(queued.id)));
    reconcile(&mut ui, &mut projection, &state);
    ui.advance_frame(500);
    assert!(ui.visible("waiting-clock-0"));
    let image = ui.bounds("history-image-0-0");
    projection.event(&AppEventKind::InputStarted(queued));
    reconcile(&mut ui, &mut projection, &state);
    assert!(!ui.visible("waiting-clock-0"));
    ui.advance_frame(150);
    assert!(!ui.visible("sending-bubble-0"));
    assert_eq!(image.size, ui.bounds("history-image-0-0").size);
}

#[gpui::test]
fn deliver_now_targets_one_id_and_keeps_the_clock_until_claimed(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (mut projection, mut state, queued) = submit(&mut ui, true);
    let turn_id = state.levels.phase.turn_id().unwrap();
    let id = queued.id;
    let (tx, mut commands) = mpsc::unbounded_channel();
    ui.session(|s, _, _| s.tx = tx);
    assert!(!ui.visible("deliver-now-0"));
    projection.applied(Ok(CommandResult::Accepted(id)));
    state.queued_inputs = Arc::new(vec![fixture::deferred(
        id,
        "repeat",
        Some(Delivery::NextTurn),
    )]);
    reconcile(&mut ui, &mut projection, &state);
    let send = ui.bounds("deliver-now-0");
    let clock = ui.bounds("waiting-clock-0");
    let cancel = ui.bounds("unqueue-0");
    assert!(clock.right() <= send.left() && send.right() <= cancel.left());
    ui.cx.simulate_click(send.center(), Default::default());
    assert_eq!(
        commands.try_recv().unwrap(),
        Command::DeliverNow { id, turn_id }
    );
    assert!(commands.try_recv().is_err());
    Arc::make_mut(&mut state.queued_inputs)[0].delivery = Some(Delivery::CurrentTurn);
    projection.applied(Ok(CommandResult::Applied));
    projection.reconcile(&state);
    ui.session(|s, _, cx| {
        s.update(projection.snapshot(), cx);
        s.deliver_now(id, turn_id);
        assert!(commands.try_recv().is_err());
        assert!(s.frame.live.is_empty());
    });
    assert!(!ui.visible("deliver-now-0"));
    ui.assert_visible(&["waiting-clock-0", "unqueue-0"]);
    projection.event(&appended(&state, id));
    projection.reconcile(&state);
    ui.session(|s, _, cx| {
        s.update(projection.snapshot(), cx);
        assert!(s.frame.outbox.waiting.is_empty());
        assert_eq!(s.frame.live.len(), 1);
        assert_eq!(s.frame.live[0].body, "repeat");
    });
    assert!(!ui.visible("waiting-clock-0"));
}

#[gpui::test]
fn an_echo_paused_by_a_handoff_is_visible_once_and_can_be_recalled(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (mut projection, mut state, queued) = submit(&mut ui, false);
    let id = queued.id;
    state.queued_inputs = Arc::new(vec![fixture::deferred(id, "repeat", None)]);
    projection.applied(Ok(CommandResult::Submitted(queued.clone())));
    projection.reconcile(&state);
    let mut commands = ui.capture_commands(|s, _, cx| {
        s.update(projection.snapshot(), cx);
        assert!(s.frame.history.blocks.is_empty());
        assert_eq!(s.frame.outbox.waiting.len(), 1);
    });
    assert!(!ui.visible("deliver-now-0"));
    ui.click("unqueue-0");
    assert_eq!(commands.try_recv().unwrap(), Command::Withdraw { id });
    projection.withdrawn(id, queued.input);
    projection.applied(Ok(CommandResult::Applied));
    projection.reconcile(&state);
    ui.session(|s, _, cx| {
        s.update(projection.snapshot(), cx);
        assert!(s.idle() && s.frame.outbox.waiting.is_empty());
        assert_eq!(s.draft(cx).text, "repeat");
        assert_eq!(s.list.item_count(), 0);
    });
}

#[gpui::test]
fn a_rejected_followup_returns_to_the_draft_during_the_current_reply(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (mut projection, state, _) = submit(&mut ui, true);
    projection.scheduled(Ok(CommandResult::Refused));
    projection.reconcile(&state);
    ui.session(|s, _, cx| {
        s.update(projection.snapshot(), cx);
        assert!(s.frame.levels.phase.is_active());
        assert_eq!(s.draft(cx).text, "repeat");
        assert!(s.frame.outbox.waiting.is_empty());
        assert!(s.error().is_some());
    });
}

#[gpui::test]
fn withdrawal_waits_for_the_receipt_and_never_repeats_an_already_started_prompt(
    cx: &mut TestAppContext,
) {
    for accepted in [true, false] {
        let mut ui = Ui::new(cx);
        let (mut projection, mut state, queued) = submit(&mut ui, true);
        let (tx, mut commands) = mpsc::unbounded_channel();
        state.queued_inputs = Arc::new(vec![fixture::deferred(queued.id, "repeat", None)]);
        projection.applied(Ok(CommandResult::Accepted(queued.id)));
        projection.reconcile(&state);
        ui.session(|s, _, cx| {
            s.tx = tx;
            s.update(projection.snapshot(), cx);
            s.set_draft("typing", cx);
        });
        ui.click("unqueue-0");
        assert_eq!(
            commands.try_recv().unwrap(),
            Command::Withdraw { id: queued.id }
        );
        ui.session(|s, _, cx| assert_eq!(s.draft(cx).text, "typing"));
        if accepted {
            projection.withdrawn(queued.id, queued.input);
            projection.applied(Ok(CommandResult::Applied));
        } else {
            projection.event(&AppEventKind::InputStarted(queued));
            projection.applied(Ok(CommandResult::Refused));
        }
        // A shared session can still have the old queue in its state snapshot.
        for _ in 0..2 {
            projection.reconcile(&state);
            ui.session(|s, _, cx| {
                s.update(projection.snapshot(), cx);
                assert!(s.frame.outbox.waiting.is_empty());
                let field = s.draft(cx);
                assert_eq!(field.selection(), field.text.len()..field.text.len());
                assert_eq!(
                    field.text,
                    if accepted {
                        "repeat\n\ntyping"
                    } else {
                        "typing"
                    }
                );
            });
            assert!(!ui.visible("unqueue-0"));
            assert_eq!(ui.visible("user-bubble-0"), !accepted);
        }
    }
}

#[gpui::test]
fn inherited_message_recovers_its_image_after_ime_composition(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, _, cx| d.observe_composer(d.active.unwrap(), cx));
    let mut state = fixture::state();
    state.levels.provider.has_api_key = true;
    let id = InputId::next();
    state.queued_inputs = Arc::new(vec![fixture::deferred(id, "[1 image(s)]", None)]);
    let mut projection = Projection::new(state.clone(), None);
    let mut commands = ui.capture_commands(|s, _, cx| {
        s.update(projection.snapshot(), cx);
    });
    let button = ui.bounds("unqueue-0");
    ui.cx.simulate_click(button.center(), Default::default());
    assert_eq!(commands.try_recv().unwrap(), Command::Withdraw { id });
    let image = fixture::button_image();
    projection.withdrawn(
        id,
        Input::Images {
            text: "看[Image 1]右侧".into(),
            images: vec![image.clone()],
        },
    );
    projection.applied(Ok(CommandResult::Applied));
    projection.reconcile(&state);
    ui.session(|s, w, cx| {
        s.composer.draft.update(cx, |f, cx| {
            f.replace_and_mark_text_in_range(None, "ni", None, w, cx);
        });
        s.update(projection.snapshot(), cx);
        assert!(s.frame.outbox.waiting.is_empty());
        assert_eq!(s.draft(cx).text, "ni");
    });
    ui.edit_draft(|f, w, cx| {
        f.replace_text_in_range(None, "你", w, cx);
    });
    ui.session(|s, _, cx| {
        let f = s.draft(cx);
        assert_eq!(f.text, format!("看{OBJECT}右侧\n\n你"));
        assert_eq!(f.items[0].at, "看".len());
        assert_eq!(f.items[0].item, Item::Image(image));
        assert_eq!(f.selection(), f.text.len()..f.text.len());
    });
}

#[gpui::test]
fn stop_keeps_the_partial_answer_and_recovers_only_unsent_fragments_in_order(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::new(cx);
    let (mut projection, mut state, taken) = submit(&mut ui, true);
    let (tx, mut commands) = mpsc::unbounded_channel();
    let turn_id = state.levels.phase.turn_id().unwrap();
    let agent_id = state.levels.agent_id;
    let event = |event| agent_event(agent_id, turn_id, 1, event);
    projection.applied(Ok(CommandResult::Accepted(taken.id)));
    projection.event(&appended(&state, taken.id));
    let partial = "保留这部分回答\n\n```rust\nlet a =";
    projection.event(&event(AgentEvent::Stream(StreamEvent::TextDelta {
        text: partial.into(),
    })));
    projection.reconcile(&state);
    let image = fixture::button_image();
    let quote = Item::Quote("引用".into());
    let drafts = [
        ("repeat", quote.clone()),
        ("对照截图", Item::Image(image.clone())),
    ];
    let queued = ui.session(|s, _, cx| {
        s.tx = tx;
        s.update(projection.snapshot(), cx);
        drafts.map(|(text, item)| {
            s.composer.draft.update(cx, |f, cx| {
                f.set(text.into(), cx);
                f.insert_item(item, cx);
            });
            s.send(cx);
            let Command::Schedule { input, .. } = commands.try_recv().unwrap() else {
                panic!()
            };
            QueuedInput::new(input)
        })
    });
    assert!(ui.visible("waiting-clock-1"));
    ui.click("cancel");
    assert_eq!(commands.try_recv().unwrap(), Command::Cancel { turn_id });
    for input in &queued {
        projection.applied(Ok(CommandResult::Accepted(input.id)));
    }
    for input in queued {
        projection.withdrawn(input.id, input.input);
    }
    projection.applied(Ok(CommandResult::Applied));
    projection.event(&event(AgentEvent::Turn(TurnEvent::Cancelled {
        duration_ms: 100,
    })));
    state.levels.phase = AppPhase::Idle;
    projection.reconcile(&state);
    for _ in 0..2 {
        ui.session(|s, _, cx| {
            s.update(projection.snapshot(), cx);
            let field = s.draft(cx);
            assert_eq!(field.text, format!("repeat{OBJECT}\n\n对照截图{OBJECT}"));
            assert_eq!(field.items[0].item, quote);
            assert_eq!(field.items[1].item, Item::Image(image.clone()));
            assert_eq!(field.items[1].end(), field.text.len());
            assert!(s.frame.live.is_empty() && s.frame.outbox.waiting.is_empty());
            let reply = s.frame.history.blocks.last().unwrap();
            assert_eq!(reply.kind, BlockKind::Stopped);
            assert_eq!(reply.body, partial);
            assert!(!reply.running);
            assert!(s.idle() && !s.can_restore(cx));
        });
    }
    assert!(ui.visible("reply-stopped-0"));
    assert!(!ui.visible("waiting-clock-0"));
    assert!(ui.visible("send"));
    assert!(commands.try_recv().is_err());
}

#[gpui::test]
fn abandoned_queue_and_refusal_do_not_animate_an_identical_later_message(cx: &mut TestAppContext) {
    for queued in [false, true] {
        let mut ui = Ui::new(cx);
        let (mut projection, mut state, input) = submit(&mut ui, queued);
        let response = if queued {
            CommandResult::Accepted(input.id)
        } else {
            CommandResult::Refused
        };
        projection.applied(Ok(response));
        state.levels.phase = AppPhase::Idle;
        reconcile(&mut ui, &mut projection, &state);
        assert!(!ui.visible("user-bubble-0"));
        projection.event(&AppEventKind::InputStarted(QueuedInput::new(Input::Chat(
            "repeat".into(),
        ))));
        state.levels.phase = AppPhase::Running {
            turn_id: TurnId::next(),
        };
        reconcile(&mut ui, &mut projection, &state);
        assert!(ui.visible("user-bubble-0"));
        assert!(!ui.visible("sending-bubble-0"));
    }
}
