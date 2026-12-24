use super::*;
#[test]
fn plugin_inspection_and_activation_without_a_provider() {
    isolated(
        "runtime::tests::plugins::plugin_inspection_and_activation_without_a_provider",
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
            assert_eq!(conn.frames.borrow().plugins.len(), 1);
            send("inspect review".into());
            let review = conn
                .frames
                .wait_for(|f| f.plugin_review.is_some())
                .await
                .unwrap()
                .plugin_review
                .clone()
                .unwrap();
            assert!(review.text.contains("registerCommand"));
            send(review.action.clone().unwrap());
            conn.frames
                .wait_for(|f| f.plugins[0].generation.is_some())
                .await
                .unwrap();
            {
                let state = conn.frames.borrow();
                let plugin = &state.plugins[0];
                for command in ["review", "explain"] {
                    assert!(plugin.commands.iter().any(|(name, _)| name == command));
                }
                assert_eq!(plugin.panels, [("review".into(), "Code review".into())]);
                assert_eq!(plugin.tools, ["count_characters"]);
                assert_eq!(plugin.hooks, ["session_start"]);
            }
            send("disable review".into());
            conn.frames
                .wait_for(|f| f.plugins[0].generation.is_none())
                .await
                .unwrap();
            assert_eq!(
                conn.frames.borrow().plugins[0].description,
                "Review current changes"
            );
            assert!(conn.frames.borrow().plugins[0].commands.is_empty());
            assert!(conn.frames.borrow().plugins[0].panels.is_empty());
            assert!(conn.frames.borrow().plugins[0].tools.is_empty());
            assert!(conn.frames.borrow().plugins[0].hooks.is_empty());
            send("reload".into());
            conn.frames
                .wait_for(|f| f.commands_processed >= 4)
                .await
                .unwrap();
            {
                let state = conn.frames.borrow();
                let plugin = &state.plugins[0];
                assert_eq!(plugin.description, "Review current changes");
                assert!(plugin.generation.is_none());
                assert!(plugin.commands.is_empty());
            }
            // An edited, unapproved snapshot must not inherit the previous description.
            let entry = package.join("init.js");
            let source = std::fs::read_to_string(&entry).unwrap();
            std::fs::write(entry, format!("{source}\n// edit")).unwrap();
            let digest = conn.frames.borrow().plugins[0].digest.clone();
            send("reload".into());
            conn.frames
                .wait_for(|f| f.plugins[0].digest != digest)
                .await
                .unwrap();
            assert!(conn.frames.borrow().plugins[0].description.is_empty());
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
