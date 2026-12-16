use super::*;
#[test]
fn lag_recovery() {
    isolated("runtime::tests::recovery::lag_recovery", async {
        let app = AppBuilder::new(std::env::current_dir().unwrap())
            .with_trace_mode(trace::TraceMode::Quiet)
            .open_interactive()
            .await
            .unwrap();
        let (sender, mut events) = broadcast::channel(1);
        let mut state = app.state();
        let mut projection = Projection::new(state.clone(), None);
        let turn_id = TurnId::next();
        let agent_id = state.levels.agent_id;
        let delta = |text: &str| {
            AppEventKind::Agent(AgentEventEnvelope {
                agent_id,
                turn_id,
                elapsed_ms: 0,
                at: 0,
                event: AgentEvent::Stream(StreamEvent::TextDelta { text: text.into() }),
            })
        };
        state.levels.phase = AppPhase::Running { turn_id };
        projection.reconcile(&state);
        projection.event(&delta("prefix"));
        assert_eq!(projection.snapshot().live.len(), 1);
        // Overwrite the delta and leave a stale notice for resubscription to skip.
        sender
            .send(Arc::new(AppEvent::new(delta("missing"))))
            .unwrap();
        sender
            .send(Arc::new(AppEvent::notification("stale")))
            .unwrap();
        drain_events(&mut events, &mut projection);
        assert!(projection.snapshot().recovering);
        assert!(projection.snapshot().live.is_empty());
        assert!(projection.snapshot().notice.is_none());
        assert!(events.is_empty());
        sender
            .send(Arc::new(AppEvent::notification("fresh")))
            .unwrap();
        drain_events(&mut events, &mut projection);
        assert_eq!(projection.snapshot().notice.unwrap().0, "fresh");
        let request_id = UserRequestId::next();
        state.pending_request = Some((
            turn_id,
            AgentEvent::Turn(TurnEvent::LoopLimitReached {
                request_id,
                max_iters: 10,
            }),
        ));
        state.levels.phase = AppPhase::Awaiting { turn_id };
        projection.reconcile(&state);
        assert_eq!(projection.snapshot().pending.unwrap().id, request_id);
        projection.event(&delta("suffix"));
        assert!(projection.snapshot().live.is_empty());
        state.levels.phase = AppPhase::Idle;
        state.pending_request = None;
        state.history = Arc::from([HistoryEntry {
            message: Arc::new(oven_llm::Message::assistant_text(
                "prefix + missing + suffix",
            )),
            timestamp: 42,
            thinking_ms: None,
        }]);
        projection.reconcile(&state);
        let frame = projection.snapshot();
        assert!(!frame.recovering && frame.pending.is_none() && frame.live.is_empty());
        assert_eq!(frame.history.rows.len(), 1);
        assert_eq!(frame.history.rows[0].body, "prefix + missing + suffix");
        app.shutdown().await;
    });
}

#[test]
fn live_checklist_follows_only_the_driver_until_idle() {
    isolated(
        "runtime::tests::recovery::live_checklist_follows_only_the_driver_until_idle",
        async {
            let app = AppBuilder::new(std::env::current_dir().unwrap())
                .with_trace_mode(trace::TraceMode::Quiet)
                .open_interactive()
                .await
                .unwrap();
            let mut state = app.state();
            let mut projection = Projection::new(state.clone(), None);
            let turn_id = TurnId::next();
            state.levels.phase = AppPhase::Running { turn_id };
            let changed = |agent_id, content: &str| {
                AppEventKind::Agent(AgentEventEnvelope {
                    agent_id,
                    turn_id,
                    elapsed_ms: 0,
                    at: 0,
                    event: AgentEvent::TodosChanged {
                        todos: TodoList {
                            items: vec![TodoItem {
                                id: "1".into(),
                                content: content.into(),
                                status: TodoStatus::InProgress,
                            }],
                        },
                    },
                })
            };
            projection.event(&changed(state.levels.agent_id, "driver"));
            projection.reconcile(&state);
            projection.event(&changed(AgentId::next(), "child"));
            projection.reconcile(&state);
            assert_eq!(
                projection.snapshot().levels.todos.items[0].content,
                "driver"
            );
            state.levels.phase = AppPhase::Idle;
            projection.reconcile(&state);
            assert!(projection.snapshot().levels.todos.is_empty());
            app.shutdown().await;
        },
    );
}

#[test]
fn submitted_prompt_survives_idle_discovery_until_history_catches_up() {
    isolated(
        "runtime::tests::recovery::submitted_prompt_survives_idle_discovery_until_history_catches_up",
        async {
            let app = AppBuilder::new(std::env::current_dir().unwrap())
                .with_trace_mode(trace::TraceMode::Quiet)
                .open_interactive()
                .await
                .unwrap();
            let initial = app.state();
            for command in ["loop", "review"] {
                let mut state = initial.clone();
                let mut projection = Projection::new(state.clone(), None);
                let input = QueuedInput::new(Input::Slash {
                    name: command.into(),
                    args: "first".into(),
                });
                projection.applied(Ok(CommandResult::Submitted(input.clone())));
                assert!(projection.snapshot().history.rows.is_empty());
                projection.event(&AppEventKind::InputStarted(input));
                state.levels.phase = AppPhase::Running {
                    turn_id: TurnId::next(),
                };
                projection.reconcile(&state);
                let frame = projection.snapshot();
                assert_eq!(frame.history.rows.len(), 1);
                assert_eq!(frame.history.rows[0].body, format!("/{command} first"));
                state.levels.phase = AppPhase::Idle;
                state.history = Arc::from([HistoryEntry {
                    message: Arc::new(oven_llm::Message::user_text("first")),
                    timestamp: 1,
                    thinking_ms: None,
                }]);
                projection.reconcile(&state);
                let frame = projection.snapshot();
                assert_eq!(frame.history.rows.len(), 1);
                assert_eq!(frame.history.rows[0].body, "first");
                assert!(!frame.awaiting_turn);
            }
            for fast in [false, true] {
                let mut state = initial.clone();
                let mut projection = Projection::new(state.clone(), None);
                let input = QueuedInput::new(Input::Chat("first".into()));
                state.queued_inputs = Arc::new(vec![QueuedInputView {
                    id: input.id,
                    label: "first".into(),
                    deferred: false,
                }]);
                projection.applied(Ok(CommandResult::Submitted(input)));
                let check = |frame: Frame, waiting| {
                    assert_eq!(frame.awaiting_turn, waiting);
                    assert_eq!(frame.history.rows.len(), 1);
                    assert_eq!(frame.history.rows[0].body, "first");
                };
                for _ in 0..2 {
                    projection.reconcile(&state);
                    check(projection.snapshot(), true);
                }
                state.queued_inputs = Default::default();
                projection.reconcile(&state);
                check(projection.snapshot(), true);
                if !fast {
                    state.levels.phase = AppPhase::Running {
                        turn_id: TurnId::next(),
                    };
                    projection.reconcile(&state);
                    check(projection.snapshot(), false);
                }
                state.levels.phase = AppPhase::Idle;
                state.history = Arc::from([HistoryEntry {
                    message: Arc::new(oven_llm::Message::user_text("first")),
                    timestamp: 1,
                    thinking_ms: None,
                }]);
                projection.reconcile(&state);
                check(projection.snapshot(), false);
                assert_eq!(projection.snapshot().history.rows[0].message_index, Some(0));
            }
            app.shutdown().await;
        },
    );
}
