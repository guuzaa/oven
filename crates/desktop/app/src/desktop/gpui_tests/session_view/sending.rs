use super::{AppPhase, Command, TestAppContext, TurnId, Ui, fixture, px};
use crate::model::Projection;
use crate::ui::input::inline::Item;
use oven_app::{
    AgentEvent, AgentEventEnvelope, AppEventKind, AppState, CommandResult, Input, InputId,
    QueuedInput, TurnEvent,
};
use tokio::sync::mpsc;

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
        session
            .composer
            .draft
            .update(cx, |f, cx| f.set("repeat".into(), cx));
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
fn only_the_confirmed_user_bubble_moves_and_repeated_frames_do_not_restart_it(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::new(cx);
    let (mut projection, mut state, input) = submit(&mut ui, false);
    assert!(ui.cx.debug_bounds("user-bubble-0").is_none());
    projection.applied(Ok(CommandResult::Submitted(input)));
    projection.reconcile(&state);
    let list = ui.session(|s, _, cx| {
        s.update(projection.snapshot(), cx);
        s.list.clone()
    });
    let start = ui.cx.debug_bounds("user-bubble-0").unwrap();
    let slot = list.bounds_for_item(0).unwrap();
    let card = ui.cx.debug_bounds("composer").unwrap();
    assert!(ui.cx.debug_bounds("sending-bubble-0").is_some());
    ui.advance_frame(70);
    state.levels.phase = AppPhase::Running {
        turn_id: TurnId::next(),
    };
    projection.reconcile(&state);
    ui.session(|s, _, cx| s.update(projection.snapshot(), cx));
    let halfway = ui.cx.debug_bounds("user-bubble-0").unwrap();
    assert!(halfway.top() < start.top());
    ui.advance_frame(70);
    ui.session(|s, _, cx| s.update(projection.snapshot(), cx));
    let end = ui.cx.debug_bounds("user-bubble-0").unwrap();
    assert_eq!(start.top() - end.top(), px(4.));
    assert_eq!(start.size, end.size);
    assert_eq!(list.bounds_for_item(0), Some(slot));
    assert_eq!(ui.cx.debug_bounds("composer"), Some(card));
    assert!(ui.cx.debug_bounds("sending-bubble-0").is_none());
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
        assert!(ui.cx.debug_bounds("user-bubble-0").is_some());
        assert!(ui.cx.debug_bounds("sending-bubble-0").is_none());
        ui.step(|_, _, cx| cx.set_reduce_motion(false));
        ui.advance_frame(16);
        assert!(ui.cx.debug_bounds("sending-bubble-0").is_none());
    }
}

fn appended(state: &AppState, id: InputId) -> AppEventKind {
    AppEventKind::Agent(AgentEventEnvelope {
        agent_id: state.levels.agent_id,
        turn_id: state.levels.phase.turn_id().unwrap(),
        elapsed_ms: 0,
        at: 1,
        event: AgentEvent::Turn(TurnEvent::UserAppended {
            id: Some(id),
            text: "repeat".into(),
        }),
    })
}

#[gpui::test]
fn queued_bubbles_wait_for_the_local_input_id(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (mut projection, state, input) = submit(&mut ui, true);
    projection.applied(Ok(CommandResult::Accepted(input.id)));
    projection.reconcile(&state);
    ui.session(|s, _, cx| s.update(projection.snapshot(), cx));
    assert!(ui.cx.debug_bounds("user-bubble-0").is_none());
    let remote = QueuedInput::new(Input::Chat("repeat".into()));
    for id in [remote.id, input.id] {
        projection.event(&appended(&state, id));
        projection.reconcile(&state);
        ui.session(|s, _, cx| s.update(projection.snapshot(), cx));
        assert!(ui.cx.debug_bounds("user-bubble-0").is_some());
        assert!(ui.cx.debug_bounds("sending-bubble-0").is_none());
    }
    assert!(ui.cx.debug_bounds("sending-bubble-1").is_some());
    ui.advance_frame(150);
    assert!(ui.cx.debug_bounds("sending-bubble-1").is_none());
}

#[gpui::test]
fn same_length_replacement_plays_batched_echoes_now_and_never_on_a_later_append(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::new(cx);
    let (mut projection, state, first) = submit(&mut ui, true);
    let second = ui.session(|session, _, cx| {
        let (tx, mut rx) = mpsc::unbounded_channel();
        session.tx = tx;
        session
            .composer
            .draft
            .update(cx, |f, cx| f.set("repeat".into(), cx));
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
        ["sending-bubble-0", "sending-bubble-1", "sending-bubble-2"]
            .map(|name| ui.cx.debug_bounds(name).is_some())
    };
    for _ in 0..3 {
        projection.event(&appended(&state, InputId::next()));
    }
    projection.reconcile(&state);
    ui.session(|s, _, cx| s.update(projection.snapshot(), cx));
    assert_eq!(playing(&mut ui), [false; 3]);

    // A coalesced frame can discard the previous suffix and replace all its rows.
    projection.lagged();
    for id in [second.id, InputId::next(), first.id] {
        projection.event(&appended(&state, id));
    }
    projection.reconcile(&state);
    ui.session(|s, _, cx| s.update(projection.snapshot(), cx));
    let immediate = playing(&mut ui);
    ui.advance_frame(150);
    projection.event(&appended(&state, InputId::next()));
    projection.reconcile(&state);
    ui.session(|s, _, cx| s.update(projection.snapshot(), cx));
    assert_eq!(
        (immediate, playing(&mut ui)),
        ([true, false, true], [false; 3])
    );
}

#[gpui::test]
fn deferred_image_starts_only_when_dequeued_and_never_replays(cx: &mut TestAppContext) {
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
        let image =
            oven_app::images::from_bytes(include_bytes!("../../../../tests/scenarios/button.png"))
                .unwrap();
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
    projection.reconcile(&state);
    ui.session(|s, _, cx| s.update(projection.snapshot(), cx));
    ui.advance_frame(500);
    assert!(ui.cx.debug_bounds("user-bubble-0").is_none());
    projection.event(&AppEventKind::InputStarted(queued));
    projection.reconcile(&state);
    ui.session(|s, _, cx| s.update(projection.snapshot(), cx));
    assert!(ui.cx.debug_bounds("sending-bubble-0").is_some());
    let image = ui.cx.debug_bounds("history-image-0-0").unwrap();
    ui.advance_frame(150);
    assert!(ui.cx.debug_bounds("sending-bubble-0").is_none());
    assert_eq!(
        image.size,
        ui.cx.debug_bounds("history-image-0-0").unwrap().size
    );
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
        projection.reconcile(&state);
        ui.session(|s, _, cx| s.update(projection.snapshot(), cx));
        assert!(ui.cx.debug_bounds("user-bubble-0").is_none());
        projection.event(&AppEventKind::InputStarted(QueuedInput::new(Input::Chat(
            "repeat".into(),
        ))));
        state.levels.phase = AppPhase::Running {
            turn_id: TurnId::next(),
        };
        projection.reconcile(&state);
        ui.session(|s, _, cx| s.update(projection.snapshot(), cx));
        assert!(ui.cx.debug_bounds("user-bubble-0").is_some());
        assert!(ui.cx.debug_bounds("sending-bubble-0").is_none());
    }
}
