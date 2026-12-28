use super::*;
#[test]
fn workspace_blocks_existing_plugins_even_without_a_provider() {
    isolated(
        "runtime::tests::plugins::workspace_blocks_existing_plugins_even_without_a_provider",
        async {
            let root = std::env::current_dir().unwrap();
            let package = root.join(".oven/plugins/review");
            let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../examples/plugins/review");
            for file in [
                "plugin.toml",
                "init.js",
                "js/count.js",
                "prompts/explain.md",
                "skills/review/SKILL.md",
            ] {
                let dest = package.join(file);
                std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
                std::fs::copy(fixture.join(file), dest).unwrap();
            }
            let (shutdown, rx) = watch::channel(false);
            let (tx, ready) = tokio::sync::oneshot::channel();
            let task = tokio::spawn(connect(root, None, rx, tx));
            let mut conn = ready.await.unwrap().unwrap();
            let send = |args: String| {
                conn.send
                    .send(Command::Submit {
                        input: Input::Chat(format!("/plugins {args}")),
                    })
                    .unwrap()
            };
            assert!(conn.frames.borrow().plugins.is_empty());
            send("reload".into());
            conn.frames
                .wait_for(|f| f.commands_processed > 0)
                .await
                .unwrap();
            let frame = conn.frames.borrow().clone();
            assert!(frame.plugins.is_empty() && frame.plugin_review.is_none());
            shutdown.send(true).unwrap();
            task.await.unwrap();
        },
    );
}

#[test]
fn review_hook_rollback_removes_live_candidate_and_usage() {
    isolated(
        "runtime::tests::plugins::review_hook_rollback_removes_live_candidate_and_usage",
        async {
            let app = AppBuilder::new(std::env::current_dir().unwrap())
                .open_interactive()
                .await
                .unwrap();
            let mut state = app.state();
            let mut projection = Projection::new(state.clone(), None);
            let turn_id = TurnId::next();
            let agent_id = state.levels.agent_id;
            let event = |event| {
                AppEventKind::Agent(AgentEventEnvelope {
                    agent_id,
                    turn_id,
                    at: 0,
                    elapsed_ms: 0,
                    event,
                })
            };
            state.levels.phase = AppPhase::Running { turn_id };
            state.plugin_status = Arc::new([("loop".into(), "Review".into())].into());
            projection.reconcile(&state);
            assert_eq!(projection.snapshot().plugin_status["loop"], "Review");
            projection.event(&event(AgentEvent::Stream(StreamEvent::TextDelta {
                text: "candidate".into(),
            })));
            let breakdown = Some(oven_llm::ContextBreakdown {
                system: 0,
                tools: 0,
                messages: 1,
            });
            projection.event(&event(AgentEvent::Usage {
                breakdown,
                usage: oven_llm::Usage {
                    input_tokens: 1,
                    ..Default::default()
                },
            }));
            assert_eq!(projection.snapshot().live.len(), 1);
            assert_eq!(projection.snapshot().metrics().breakdown, breakdown);
            projection.event(&event(AgentEvent::Turn(TurnEvent::StepFinished {
                index: 1,
                stop: StepStop::CandidateDiscarded,
                sources: vec![],
                provider_ms: 5,
            })));
            assert!(projection.snapshot().live.is_empty());
            assert!(projection.snapshot().response.is_none());
            assert!(projection.snapshot().metrics().breakdown.is_none());
            projection.event(&event(AgentEvent::Turn(TurnEvent::Cancelled {
                duration_ms: 5,
            })));
            state.levels.phase = AppPhase::Idle;
            state.plugin_status = Default::default();
            projection.reconcile(&state);
            assert!(projection.snapshot().plugin_status.is_empty());
            assert!(projection.snapshot().history.blocks.is_empty());
            app.shutdown().await;
        },
    );
}
