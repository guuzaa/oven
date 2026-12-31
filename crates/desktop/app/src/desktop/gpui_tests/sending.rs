use super::{AppPhase, Arc, Command, TestAppContext, TurnId, Ui, fixture};
use crate::model::Projection;
use oven_app::{CommandResult, HistoryEntry, Input, QueuedInput};
use oven_llm::Message;
use tokio::sync::mpsc;

#[gpui::test]
fn local_send_is_not_replayed_after_switching_or_recycling_a_row(cx: &mut TestAppContext) {
    for (switch_before_ack, reading) in [(false, false), (true, false), (false, true)] {
        let mut ui = Ui::new(cx);
        let mut state = fixture::state();
        state.levels.provider.has_api_key = true;
        state.history = (0..40)
            .map(|i| HistoryEntry {
                timestamp: 1,
                model: None,
                thinking_ms: None,
                message: Arc::new(if i % 2 == 0 {
                    Message::user_text("identical")
                } else {
                    Message::assistant_text(format!("answer {i}"))
                }),
            })
            .collect();
        let mut projection = Projection::new(state.clone(), None);
        let (tx, mut commands) = mpsc::unbounded_channel();
        let (other_tx, _other_commands) = mpsc::unbounded_channel();
        let (a, b) = ui.step(|d, _, cx| {
            cx.set_reduce_motion(false);
            let a = d.active.unwrap();
            let s = d.sessions.get_mut(&a).unwrap();
            s.tx = tx;
            s.update(projection.snapshot(), cx);
            let b = fixture::add_session(d, cx);
            let other = d.sessions.get_mut(&b).unwrap();
            other.tx = other_tx;
            other.set_draft("keep second chat", cx);
            d.activate(a, cx);
            (a, b)
        });
        ui.session(|s, _, cx| {
            s.set_draft("identical", cx);
            s.send(cx);
        });
        let Command::Submit {
            input: Input::Chat(text),
        } = commands.try_recv().unwrap()
        else {
            panic!("expected one local submission")
        };
        let round_trip = |ui: &mut Ui| {
            for id in [b, a] {
                ui.step(|d, _, cx| {
                    d.activate(id, cx);
                    assert_eq!(d.active, Some(id));
                });
            }
        };
        if switch_before_ack {
            round_trip(&mut ui);
        }
        let anchor = reading.then(|| {
            ui.session(|s, _, _| s.list.scroll_to(Default::default()));
            ui.advance_frame(16);
            ui.bounds("user-bubble-0")
        });
        let queued = QueuedInput::new(Input::Chat(text));
        projection.applied(Ok(CommandResult::Submitted(queued)));
        state.levels.phase = AppPhase::Running {
            turn_id: TurnId::next(),
        };
        projection.reconcile(&state);
        let list = ui.session(|s, _, cx| {
            s.update(projection.snapshot(), cx);
            s.list.clone()
        });
        ui.advance_frame(0);
        if let Some(before) = anchor {
            assert!(!list.is_following_tail());
            assert_eq!(ui.cx.debug_bounds("user-bubble-0"), Some(before));
            assert!(!ui.visible("user-bubble-40"));
            ui.session(|_, _, _| list.scroll_to_end());
            ui.advance_frame(16);
        }
        assert!(ui.visible("user-bubble-40"));
        assert_eq!(
            ui.visible("sending-bubble-40"),
            !switch_before_ack && !reading
        );
        assert!(!ui.visible("sending-bubble-38"));
        round_trip(&mut ui);
        ui.session(|s, _, cx| s.update(projection.snapshot(), cx));
        assert!(!ui.visible("sending-bubble-40"));
        ui.advance_frame(240);
        ui.session(|_, _, _| list.scroll_to(Default::default()));
        ui.advance_frame(16);
        assert!(ui.visible("user-bubble-0"));
        assert!(!ui.visible("user-bubble-40"));
        ui.session(|_, _, _| list.scroll_to_end());
        ui.advance_frame(16);
        assert!(ui.visible("user-bubble-40"));
        assert!(!ui.visible("sending-bubble-40"));
        assert!(commands.is_empty());
    }
}
