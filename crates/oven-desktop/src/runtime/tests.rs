use super::*;
use serde_json::json;
use std::sync::Arc;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
};
use tokio::sync::broadcast;

// Isolate the actual app's global config, session directory and recent index.
// Set HOME on the child process before Tokio starts any threads.
fn isolated(test: &str, run: impl Future<Output = ()>) {
    if std::env::var_os("OVEN_TEST_CHILD").is_some() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            tokio::time::timeout(Duration::from_secs(15), run)
                .await
                .unwrap()
        });
        return;
    }
    let home = tempdir::TempDir::new("oven-desktop").unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env_remove("OVEN_API_KEY")
        .env_remove("OVEN_MODEL")
        .env_remove("OVEN_BASE_URL")
        .env("OVEN_TEST_CHILD", "1")
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("NO_PROXY", "127.0.0.1")
        .current_dir(home.path())
        .status()
        .unwrap();
    assert!(status.success())
}

#[test]
fn startup() {
    isolated("runtime::tests::startup", async {
        let app = AppBuilder::new(std::env::current_dir().unwrap())
            .with_trace_mode(trace::TraceMode::Quiet)
            .open_interactive()
            .await
            .unwrap();
        let mut state = app.watch_state();
        let _events = app.subscribe_bounded();
        let mode = if state.borrow().levels.mode == AgentMode::Plan {
            AgentMode::Agent
        } else {
            AgentMode::Plan
        };
        app.apply(Command::SetMode { mode }).await.unwrap();
        assert_eq!(state.borrow_and_update().levels.mode, mode);
        assert_eq!(app.shutdown().await, 0);
        assert!(app.session_id().is_none());
        assert!(app.state().pending_request.is_none());
    });
}

#[test]
fn conversation() {
    if let Some(id) = std::env::var_os("OVEN_LOCK_PROBE") {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let builder = AppBuilder::new(std::env::current_dir().unwrap())
                .with_trace_mode(trace::TraceMode::Quiet);
            let err = builder.open_session(id.to_str()).await.err().unwrap();
            assert!(err.to_string().contains("already open for writing"));
        });
        return;
    }
    isolated("runtime::tests::conversation", run());
}

fn serve(listener: TcpListener) {
    let mut posts = 0;
    for stream in listener.incoming() {
        let mut stream = stream.unwrap();
        let mut reader = BufReader::new(&stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let get = line.starts_with("GET ");
        let reject = line.starts_with("GET /reject/");
        let mut len = 0;
        loop {
            line.clear();
            if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                break;
            }
            if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                len = n.trim().parse().unwrap()
            }
        }
        let mut body = vec![0; len];
        reader.read_exact(&mut body).unwrap();
        if reject {
            write!(
                stream,
                "HTTP/1.1 401 Unauthorized\r\nConnection: close\r\n\r\nrejected"
            )
            .unwrap();
            continue;
        }
        if get {
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{{\"data\":[{{\"id\":\"local\"}}]}}").unwrap();
            continue;
        }
        posts += 1;
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let delta = if posts == 1 {
            json!({"tool_calls":[{"index":0,"id":"q1","type":"function","function":{"name":"answer","arguments":json!({"question":"选择语言","options":[{"label":"中文"}]}).to_string()}}]})
        } else {
            assert!(String::from_utf8_lossy(&body).contains("中文"));
            json!({"content":"已收到"})
        };
        let chunk = |delta: serde_json::Value, reason: Option<&str>| json!({"id":"reply","model":"local","choices":[{"index":0,"delta":delta,"finish_reason":reason}]});
        if posts == 2 {
            for part in ["检查", "输入"] {
                write!(
                    stream,
                    "data: {}\n\n",
                    chunk(json!({"reasoning_content":part}), None)
                )
                .unwrap();
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        write!(stream, "data: {}\n\n", chunk(delta, None)).unwrap();
        std::thread::sleep(Duration::from_millis(150));
        if posts == 3 || posts == 5 {
            continue;
        }
        let reason = if posts == 1 { "tool_calls" } else { "stop" };
        write!(
            stream,
            "data: {}\n\ndata: [DONE]\n\n",
            {
                let mut last = chunk(json!({}), Some(reason));
                last["usage"] = json!({"prompt_tokens": 80, "completion_tokens": 20, "total_tokens": 100, "prompt_tokens_details": {"cached_tokens": 50}});
                last
            }
        )
        .unwrap();
    }
}

async fn run() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = listener.local_addr().unwrap();
    std::thread::spawn(move || serve(listener));
    let root = std::env::current_dir().unwrap().join("示例 项目");
    std::fs::create_dir(&root).unwrap();
    let (quit, rx) = watch::channel(false);
    let (tx, ready) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(connect(root.clone(), None, rx, tx));
    let mut conn = ready.await.unwrap().unwrap();
    // Start from an empty home and exercise the same commands as the form.
    assert!(conn.frames.borrow().levels.provider.needs_setup());
    let slash = |name: &str, args: String| Command::Submit {
        input: Input::Slash {
            name: name.into(),
            args,
        },
    };
    conn.send
        .send(slash("setup", "name=fixture api_key=dummy".into()))
        .unwrap();
    conn.frames.wait_for(|f| f.error.is_some()).await.unwrap();
    assert!(conn.frames.borrow().levels.provider.needs_setup());
    conn.send
        .send(slash(
            "setup",
            format!("name=fixture api_key=dummy base_url=http://{url}/v1 protocol=completions model=local context_window=64000 max_output_tokens=4096"),
        ))
        .unwrap();
    conn.frames
        .wait_for(|f| {
            !f.levels.provider.needs_setup()
                && f.commands_processed >= 2
                && f.notice
                    .as_ref()
                    .is_some_and(|(text, _)| text.contains("saved to "))
        })
        .await
        .unwrap();
    assert_eq!(conn.frames.borrow().error, None);
    assert_eq!(conn.frames.borrow().levels.model, "fixture/local");
    assert_eq!(conn.frames.borrow().levels.context_window, Some(64000));
    let config = std::env::current_dir().unwrap().join(".oven/config.toml");
    let original = std::fs::read(&config).unwrap();
    conn.send.send(slash("setup",format!("name=fixture api_key=invalid base_url=http://{url}/reject protocol=completions model=wrong"))).unwrap();
    conn.frames
        .wait_for(|f| f.commands_processed >= 3 && f.error.is_some())
        .await
        .unwrap();
    assert_eq!(conn.frames.borrow().levels.model, "fixture/local");
    assert_eq!(std::fs::read(config).unwrap(), original);

    conn.send
        .send(slash("model", "fixture/local".into()))
        .unwrap();
    conn.frames
        .wait_for(|f| f.commands_processed >= 4 && f.levels.model == "fixture/local")
        .await
        .unwrap();
    assert_eq!(conn.frames.borrow().error, None);
    assert!(saved(std::slice::from_ref(&root)).await.unwrap()[&root].is_empty());
    conn.send
        .send(Command::Submit {
            input: Input::Chat("开始".into()),
        })
        .unwrap();
    let mut answered = false;
    let mut streamed = false;
    let mut thinking = false;
    loop {
        conn.frames.changed().await.unwrap();
        let f = conn.frames.borrow_and_update().clone();
        assert!(f.error.is_none(), "{:?}", f.error);
        if let Some(p) = &f.pending
            && !answered
        {
            assert_eq!(p.text.render(crate::i18n::Locale::En), "选择语言");
            assert!(f.live.is_empty());
            // Keep the first window subscribed while working in another chat.
            let (other_quit, rx) = watch::channel(false);
            let (tx, ready) = tokio::sync::oneshot::channel();
            let second = tokio::spawn(connect(root.clone(), None, rx, tx));
            let mut other = ready.await.unwrap().unwrap();
            other
                .send
                .send(Command::SetMode {
                    mode: AgentMode::Ask,
                })
                .unwrap();
            other
                .frames
                .wait_for(|f| f.levels.mode == AgentMode::Ask)
                .await
                .unwrap();
            assert!(other.frames.borrow().pending.is_none());
            assert_eq!(other.frames.borrow().commands_processed, 1);
            let restored = conn.frames.borrow().pending.clone().unwrap();
            assert_eq!(restored.id, p.id);
            assert_eq!(
                restored
                    .options
                    .last()
                    .unwrap()
                    .0
                    .render(crate::i18n::Locale::En),
                "Skip"
            );
            assert_eq!(
                restored
                    .options
                    .last()
                    .unwrap()
                    .0
                    .render(crate::i18n::Locale::Zh),
                "跳过"
            );
            assert_eq!(restored.options[0].1, p.options[0].1);
            other_quit.send(true).unwrap();
            second.await.unwrap();
            conn.send
                .send(Command::Respond {
                    request_id: p.id,
                    response: p.options[0].1.clone(),
                })
                .unwrap();
            answered = true;
        }
        thinking |= f.live.last().is_some_and(|r| {
            r.kind == RowKind::Thinking(None) && r.running && r.body == "检查输入"
        });
        streamed |= f
            .live
            .last()
            .is_some_and(|r| r.kind == RowKind::Assistant && r.body.contains("已收到"));
        if f.levels.phase.is_idle() && f.history.rows.iter().any(|r| r.body == "已收到") {
            break;
        }
    }
    assert!(streamed && answered && thinking);
    let metrics = conn.frames.borrow().response.unwrap();
    assert_eq!(metrics.usage.cache_read_tokens, 50);
    assert_eq!(metrics.usage.output_tokens, 20);
    assert!(metrics.provider_ms > 0);
    let before = conn.frames.borrow().history.clone();
    assert!(before.rows.windows(2).any(
        |pair| matches!(&pair[0].kind, RowKind::Question(options) if options.len()==1)
            && pair[0].body == "选择语言"
            && pair[1].kind == RowKind::Reply
            && pair[1].body == "中文"
    ));
    assert!(conn.frames.borrow().live.is_empty());
    conn.send
        .send(Command::SetMode {
            mode: AgentMode::Plan,
        })
        .unwrap();
    conn.frames
        .wait_for(|f| f.levels.mode == AgentMode::Plan)
        .await
        .unwrap();
    assert!(Arc::ptr_eq(&before, &conn.frames.borrow().history));
    let id = conn.frames.borrow().levels.session.id.clone().unwrap();
    let probe = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "runtime::tests::conversation"])
        .env("OVEN_LOCK_PROBE", &id)
        .status()
        .unwrap();
    assert!(probe.success());
    // Closing one chat must release its writer even while the window and
    // frame subscription stay alive. The same session is reopened below.
    drop(conn.send);
    task.await.unwrap();
    assert!(conn.frames.has_changed().is_err());
    assert!(!*quit.borrow());
    // Exercise different spellings even where canonicalize adds no prefix.
    let alias = root.join("..").join(root.file_name().unwrap());
    let other_root = root.parent().unwrap().join("另一项目");
    let groups = saved(&[root.clone(), alias.clone(), other_root.clone()])
        .await
        .unwrap();
    assert!(groups[&other_root].is_empty());
    for path in [&root, &alias] {
        let entries = &groups[path];
        assert_eq!(entries.len(), 1, "expected one saved chat for {path:?}");
        assert_eq!(entries[0].id, id);
        assert_eq!(entries[0].title, "开始");
    }
    assert_eq!(recent().await, vec![root.canonicalize().unwrap()]);
    // Opening a folder before the first prompt must also make it switchable.
    let other = root.parent().unwrap().join("项目 B");
    std::fs::create_dir(&other).unwrap();
    projects::update_recent(other.clone(), true).await.unwrap();
    assert_eq!(
        recent().await,
        vec![other.clone(), root.canonicalize().unwrap()]
    );
    projects::update_recent(root.canonicalize().unwrap(), true)
        .await
        .unwrap();
    projects::update_recent(root.canonicalize().unwrap(), true)
        .await
        .unwrap();
    assert_eq!(recent().await, vec![root.canonicalize().unwrap(), other]);
    let runs = crate::model::timeline::load(&root, &id).await.unwrap();
    assert!(
        runs.iter()
            .any(|run| run.stats.steps > 0 && !run.spans.is_empty())
    );
    assert!(
        crate::model::timeline::load(&root, "unrelated-session")
            .await
            .unwrap()
            .is_empty()
    );
    let recorded = runs.iter().find(|r| r.stats.input > 0).unwrap();
    assert_eq!(recorded.tasks.len(), 1);
    let task = &recorded.tasks[0].total;
    assert_eq!(
        (task.input, task.output),
        (recorded.stats.input, recorded.stats.output)
    );
    assert_eq!(task.cost(), None); // Loopback provider has no catalog price.
    let traces = std::fs::read_dir(trace::trace_dir(&root))
        .unwrap()
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "jsonl"))
        .map(|entry| std::fs::read_to_string(entry.path()).unwrap())
        .collect::<Vec<_>>();
    assert!(traces.iter().any(|trace| trace.lines().count() > 1));
    for line in traces.iter().flat_map(|trace| trace.lines()) {
        serde_json::from_str::<serde_json::Value>(line).unwrap();
    }
    let pins = std::collections::BTreeSet::from([id.clone()]);
    preferences::save_pins(&pins).await.unwrap();
    assert_eq!(preferences::pins(), pins);
    preferences::save_pins(&Default::default()).await.unwrap();
    assert!(preferences::pins().is_empty());
    for lang in crate::i18n::Locale::ALL {
        preferences::save(lang).await.unwrap();
        assert_eq!(preferences::load(), lang);
    }
    let (tx, ready) = tokio::sync::oneshot::channel();
    let (quit, rx) = watch::channel(false);
    let task = tokio::spawn(connect(root.clone(), Some(id.clone()), rx, tx));
    let mut conn = ready.await.unwrap().unwrap();
    assert_eq!(
        conn.frames.borrow().history.rows.last().unwrap().body,
        "已收到"
    );
    assert!(conn.frames.borrow().history.rows.windows(2).any(
        |pair| matches!(pair[0].kind, RowKind::Thinking(Some(ms)) if ms>0)
            && pair[0].body == "检查输入"
            && !pair[0].running
            && pair[1].kind == RowKind::Assistant
            && pair[1].body == "已收到"
    ));
    conn.send
        .send(Command::Submit {
            input: Input::Chat("中断测试".into()),
        })
        .unwrap();
    let mut stopped = false;
    loop {
        conn.frames.changed().await.unwrap();
        let f = conn.frames.borrow_and_update().clone();
        if !stopped
            && f.live
                .last()
                .is_some_and(|r| r.kind == RowKind::Assistant && r.body.contains("已收到"))
        {
            assert!(f.live.last().unwrap().running);
            conn.send
                .send(Command::Cancel {
                    turn_id: f.levels.phase.turn_id().unwrap(),
                })
                .unwrap();
            stopped = true;
        }
        if stopped && f.levels.phase.is_idle() {
            assert!(
                f.history
                    .rows
                    .iter()
                    .any(|r| r.kind == RowKind::Stopped && r.body.contains("已收到"))
            );
            break;
        }
    }
    conn.send
        .send(Command::Submit {
            input: Input::Chat("继续对话".into()),
        })
        .unwrap();
    conn.frames
        .wait_for(|f| {
            f.levels.phase.is_idle() && f.history.rows.iter().any(|r| r.body == "继续对话")
        })
        .await
        .unwrap();
    let resumed = conn.frames.borrow().history.clone();
    assert_eq!(resumed.rows.last().unwrap().body, "已收到");
    assert_eq!(
        resumed
            .rows
            .iter()
            .filter(|r| r.kind == RowKind::Stopped)
            .count(),
        1
    );
    // Quit during a provider call. The final prompt and cancelled trace
    // must be durable before another worker acquires this session.
    conn.send
        .send(Command::Submit {
            input: Input::Chat("关闭窗口".into()),
        })
        .unwrap();
    conn.frames
        .wait_for(|f| {
            f.live
                .iter()
                .any(|row| row.running && row.kind == RowKind::Assistant)
        })
        .await
        .unwrap();
    quit.send(true).unwrap();
    task.await.unwrap();
    assert!(conn.frames.has_changed().is_err());
    let runs = crate::model::timeline::load(&root, &id).await.unwrap();
    assert!(
        runs.iter()
            .any(|r| r.damaged == 0 && r.stats.cancelled >= 2)
    );
    let (tx, ready) = tokio::sync::oneshot::channel();
    let (quit, rx) = watch::channel(false);
    let task = tokio::spawn(connect(root.clone(), Some(id.clone()), rx, tx));
    let reopened = ready.await.unwrap().unwrap();
    let rows = reopened.frames.borrow().history.rows.clone();
    assert_eq!(rows.last().unwrap().body, "关闭窗口");
    assert_eq!(rows.last().unwrap().kind, RowKind::User);
    assert!(rows.iter().any(|r| r.body == "继续对话"));
    assert!(reopened.frames.borrow().pending.is_none());
    let dir = dirs::sessions_dir().unwrap();
    let source = session::Session::open(&dir, &id).await.unwrap();
    let answer = rows
        .iter()
        .find(|r| r.kind == RowKind::Assistant && r.body == "已收到")
        .unwrap();
    let fork = source
        .branch(
            &root,
            answer.message_index.unwrap(),
            Some("分支回答".into()),
        )
        .await
        .unwrap()
        .unwrap();
    let (tx, ready) = tokio::sync::oneshot::channel();
    let branch_task = tokio::spawn(connect(root.clone(), Some(fork), quit.subscribe(), tx));
    let branch = ready.await.unwrap().unwrap();
    let history = branch.frames.borrow().history.clone();
    assert_eq!(history.rows.last().unwrap().body, "分支回答");
    assert!(!history.rows.iter().any(|r| r.body == "继续对话"));
    assert!(history.rows.iter().any(|r| r.body == "中文"));
    quit.send(true).unwrap();
    task.await.unwrap();
    branch_task.await.unwrap();
    assert_eq!(session::delete_project(&dir, &root).await.unwrap().len(), 2);
    projects::update_recent(root.canonicalize().unwrap(), false)
        .await
        .unwrap();
    assert_eq!(recent().await, vec![root.parent().unwrap().join("项目 B")]);
    assert!(saved(std::slice::from_ref(&root)).await.unwrap()[&root].is_empty());
}

#[test]
fn approvals_default_to_reject_and_keep_the_request_id() {
    let request_id = UserRequestId::next();
    let prompt = Prompt::from_event(AgentEvent::Tool(ToolEvent::ApprovalRequested {
        request_id,
        call_id: ToolCallId::next(),
        name: "example".into(),
        view: ToolView::named("example"),
    }))
    .unwrap();
    assert_eq!(prompt.id, request_id);
    assert!(!prompt.free);
    assert_eq!(
        prompt.options[0].1,
        UserResponse::Approval(ApprovalDecision::Rejected)
    );
    let limit = Prompt::from_event(AgentEvent::Turn(TurnEvent::LoopLimitReached {
        request_id,
        max_iters: 10,
    }))
    .unwrap();
    assert_eq!(
        limit.options[1].1,
        UserResponse::LoopLimit(LoopLimitDecision::Continue)
    );
}

#[test]
fn large_edits_keep_order_and_counts_across_chunk_boundaries() {
    let mut file = FileChange::default();
    let diff = (0..5000)
        .map(|i| format!("+ 中文行 {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    file.append(&diff, false);
    file.append("- 删除\n+ 替换", false);
    assert_eq!((file.edits, file.added, file.removed), (2, 5001, 1));
    assert!(
        file.chunks
            .iter()
            .all(|chunk| chunk.body.lines().count() <= 48)
    );
    assert_eq!(file.diff(), format!("{diff}\n- 删除\n+ 替换"));
}

#[test]
fn lag_recovery() {
    isolated("runtime::tests::lag_recovery", async {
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
        "runtime::tests::live_checklist_follows_only_the_driver_until_idle",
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
        "runtime::tests::submitted_prompt_survives_idle_discovery_until_history_catches_up",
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

#[test]
fn plugin_inspection_and_activation_without_a_provider() {
    isolated(
        "runtime::tests::plugin_inspection_and_activation_without_a_provider",
        async {
            let root = std::env::current_dir().unwrap();
            let package = root.join(".oven/plugins/review");
            let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples/plugins/review");
            for file in [
                "plugin.toml",
                "init.lua",
                "lua/count.lua",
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
            assert!(review.text.contains("register_command"));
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
                assert_eq!(plugin.tools, ["count_characters"]);
                assert_eq!(plugin.hooks, ["session_start"]);
            }
            send("disable review".into());
            conn.frames
                .wait_for(|f| f.plugins[0].generation.is_none())
                .await
                .unwrap();
            assert!(conn.frames.borrow().plugins[0].commands.is_empty());
            assert!(conn.frames.borrow().plugins[0].tools.is_empty());
            assert!(conn.frames.borrow().plugins[0].hooks.is_empty());
            shutdown.send(true).unwrap();
            task.await.unwrap();
        },
    );
}

#[test]
fn review_hook_rollback_removes_live_candidate_and_usage() {
    isolated(
        "runtime::tests::review_hook_rollback_removes_live_candidate_and_usage",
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
            projection.event(&event(AgentEvent::Usage {
                usage: oven_llm::Usage {
                    input_tokens: 1,
                    ..Default::default()
                },
            }));
            assert_eq!(projection.snapshot().live.len(), 1);
            assert!(projection.snapshot().response.is_some());
            projection.event(&event(AgentEvent::Turn(TurnEvent::StepFinished {
                index: 1,
                stop: StepStop::CandidateDiscarded,
                sources: vec![],
                provider_ms: 5,
            })));
            assert!(projection.snapshot().live.is_empty());
            assert!(projection.snapshot().response.is_none());
            projection.event(&event(AgentEvent::Turn(TurnEvent::Cancelled {
                duration_ms: 5,
            })));
            state.levels.phase = AppPhase::Idle;
            state.plugin_status = Default::default();
            projection.reconcile(&state);
            assert!(projection.snapshot().plugin_status.is_empty());
            assert!(projection.snapshot().history.rows.is_empty());
            app.shutdown().await;
        },
    );
}
