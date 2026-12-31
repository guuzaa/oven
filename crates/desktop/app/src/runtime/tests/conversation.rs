use super::*;
use std::net::TcpStream;

fn serve_requests(listener: TcpListener, mut reply: impl FnMut(TcpStream, Vec<u8>)) {
    for stream in listener.incoming() {
        let mut stream = stream.unwrap();
        let mut reader = BufReader::new(&stream);
        let mut line = String::new();
        // A cancelled model lookup can close TCP before sending a request.
        if reader.read_line(&mut line).unwrap() == 0 {
            continue;
        }
        let get = line.starts_with("GET ");
        assert!(get || line.starts_with("POST /v1/chat/completions "));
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
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        reply(stream, body);
    }
}

fn chunk(delta: serde_json::Value, reason: Option<&str>) -> serde_json::Value {
    json!({"id":"reply","model":"local","choices":[{"index":0,"delta":delta,"finish_reason":reason}]})
}

fn serve(listener: TcpListener) {
    let mut posts = 0;
    serve_requests(listener, |mut stream, body| {
        posts += 1;
        let delta = if posts == 1 {
            json!({"tool_calls":[{"index":0,"id":"q1","type":"function","function":{"name":"answer","arguments":json!({"question":"选择语言","options":[{"label":"中文"}]}).to_string()}}]})
        } else if posts == 6 {
            assert!(String::from_utf8_lossy(&body).contains("继续对话"));
            json!({"content":"压缩摘要"})
        } else if posts == 7 {
            let body = String::from_utf8_lossy(&body);
            assert!(body.contains("压缩摘要") && body.contains("压缩后追问"));
            assert!(!body.contains("继续对话"));
            json!({"content":"同一会话"})
        } else {
            assert!(String::from_utf8_lossy(&body).contains("中文"));
            json!({"content":"已收到"})
        };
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
            return;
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
    });
}

#[test]
fn send_now_interrupts_an_open_http_stream() {
    isolated(
        "runtime::tests::conversation::send_now_interrupts_an_open_http_stream",
        async {
            const PREFIX: &str = "先用 Python";
            const CORRECTION: &str = "改用 Rust";
            const ANSWER: &str = "使用 Rust 实现";
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = listener.local_addr().unwrap();
            std::thread::spawn(move || {
                let mut stalled = None;
                serve_requests(listener, |mut stream, body| {
                    if stalled.is_none() {
                        write!(
                            stream,
                            "data: {}\n\n",
                            chunk(json!({"content":PREFIX}), None)
                        )
                        .unwrap();
                        // Leave the first body open. Only steering can start the second request.
                        stalled = Some(stream);
                        return;
                    }
                    let request = String::from_utf8(body).unwrap();
                    assert!(request.contains(PREFIX) && request.contains(CORRECTION));
                    write!(
                        stream,
                        "data: {}\n\ndata: [DONE]\n\n",
                        chunk(json!({"content":ANSWER}), Some("stop"))
                    )
                    .unwrap();
                });
            });
            let (quit, rx) = watch::channel(false);
            let (tx, ready) = tokio::sync::oneshot::channel();
            let worker = tokio::spawn(connect(std::env::current_dir().unwrap(), None, rx, tx));
            let mut conn = ready.await.unwrap().unwrap();
            configure_provider(&mut conn, url).await;
            conn.send
                .send(Command::Submit {
                    input: Input::Chat("写一个服务".into()),
                })
                .unwrap();
            let turn_id = conn
                .frames
                .wait_for(|f| f.live.iter().any(|r| r.running && r.body == PREFIX))
                .await
                .unwrap()
                .levels
                .phase
                .turn_id()
                .unwrap();
            conn.send
                .send(Command::Schedule {
                    input: Input::Chat(CORRECTION.into()),
                    delivery: Delivery::NextTurn,
                })
                .unwrap();
            let id = conn
                .frames
                .wait_for(|f| !f.queued_inputs.is_empty())
                .await
                .unwrap()
                .queued_inputs[0]
                .id;
            conn.send.send(Command::DeliverNow { id, turn_id }).unwrap();
            let frame = conn
                .frames
                .wait_for(|f| {
                    f.levels.phase.is_idle() && f.history.blocks.iter().any(|r| r.body == ANSWER)
                })
                .await
                .unwrap()
                .clone();
            assert!(frame.queued_inputs.is_empty());
            assert!(frame.outbox.scheduled.is_empty());
            assert!(frame.error.is_none());
            let rows: Vec<_> = frame
                .history
                .blocks
                .iter()
                .map(|r| (&r.kind, r.body.as_str()))
                .collect();
            assert_eq!(
                rows,
                [
                    (&BlockKind::User, "写一个服务"),
                    (&BlockKind::Assistant, PREFIX),
                    (&BlockKind::User, CORRECTION),
                    (&BlockKind::Assistant, ANSWER),
                ]
            );
            quit.send(true).unwrap();
            worker.await.unwrap();
        },
    );
}

pub(super) async fn run() {
    let (root, id) = first_turn().await;
    check_history_and_preferences(root.clone(), id.clone()).await;
    resume_and_cancel(root.clone(), id.clone()).await;
    reopen_and_branch(root, id).await;
}
async fn first_turn() -> (PathBuf, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = listener.local_addr().unwrap();
    std::thread::spawn(move || serve(listener));
    // Exercise cancellation deterministically before the first real request.
    drop(std::net::TcpStream::connect(url).unwrap());
    let root = std::env::current_dir().unwrap().join("示例 项目");
    std::fs::create_dir(&root).unwrap();
    let (quit, rx) = watch::channel(false);
    let (tx, ready) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(connect(root.clone(), None, rx, tx));
    let mut conn = ready.await.unwrap().unwrap();
    configure_provider(&mut conn, url).await;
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
            let trace = f.trace.project();
            assert!(
                trace
                    .spans
                    .iter()
                    .any(|span| span.status == Some(crate::i18n::Key::Running))
            );
            assert!(trace.stats.steps > 0);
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
                .wait_for(|f| f.levels.ask_restricted)
                .await
                .unwrap();
            assert!(other.frames.borrow().pending.is_none());
            assert_eq!(other.frames.borrow().commands_processed, 1);
            let restored = conn.frames.borrow().pending.clone().unwrap();
            assert_eq!(restored.id, p.id);
            // Skip is a separate control. Restoring a question must preserve
            // the original choices and their text in either interface language.
            assert!(restored.free);
            assert_eq!(restored.options.len(), 1);
            for locale in [crate::i18n::Locale::En, crate::i18n::Locale::Zh] {
                assert_eq!(restored.options[0].0.render(locale), "中文");
            }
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
            r.kind == BlockKind::Thinking(None) && r.running && r.body == "检查输入"
        });
        streamed |= f
            .live
            .last()
            .is_some_and(|r| r.kind == BlockKind::Assistant && r.body.contains("已收到"));
        if f.levels.phase.is_idle() && f.history.blocks.iter().any(|r| r.body == "已收到") {
            break;
        }
    }
    assert!(streamed && answered && thinking);
    assert!(conn.frames.borrow().trace.events.is_empty());
    let metrics = conn.frames.borrow().response.unwrap();
    assert_eq!(metrics.usage.cache_read_tokens, Some(50));
    assert_eq!(metrics.usage.output_tokens, 20);
    assert!(metrics.provider_ms > 0);
    let before = conn.frames.borrow().history.clone();
    assert!(before.blocks.windows(2).any(
        |pair| matches!(&pair[0].kind, BlockKind::Question(options) if options.len()==1)
            && pair[0].body == "选择语言"
            && pair[1].kind == BlockKind::Reply
            && pair[1].body == "中文"
    ));
    assert!(conn.frames.borrow().live.is_empty());
    conn.send
        .send(Command::SetMode {
            mode: AgentMode::Plan,
        })
        .unwrap();
    conn.frames.wait_for(|f| f.levels.planning).await.unwrap();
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
    (root, id)
}
async fn check_history_and_preferences(root: PathBuf, id: String) {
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
        assert_eq!(entries.get_index(0).unwrap().0, &id);
        assert_eq!(entries[0].title, "开始");
    }
    assert_eq!(recent().await, vec![root.canonicalize().unwrap()]);
    // Opening a folder before the first prompt must also make it switchable.
    let other = root.parent().unwrap().join("项目 B");
    std::fs::create_dir(&other).unwrap();
    workspaces::update_recent(other.clone(), true)
        .await
        .unwrap();
    assert_eq!(
        recent().await,
        vec![other.clone(), root.canonicalize().unwrap()]
    );
    workspaces::update_recent(root.canonicalize().unwrap(), true)
        .await
        .unwrap();
    workspaces::update_recent(root.canonicalize().unwrap(), true)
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
    assert!(!root.join(".oven/trace").exists());
    assert!(
        oven_app::dirs::traces_dir()
            .unwrap()
            .join(format!("{id}.jsonl"))
            .is_file()
    );
    let traces = std::fs::read_dir(oven_app::dirs::traces_dir().unwrap())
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
        preferences::save_language(lang).await.unwrap();
        assert_eq!(preferences::load().0, lang);
    }
}
async fn desktop_observes_a_session_open_in_the_terminal(root: &std::path::Path, id: &str) {
    let mut builder = AppBuilder::new(root);
    builder.load_config().await.unwrap();
    let writer = builder.open_session(Some(id)).await.unwrap();
    assert!(!writer.is_read_only());
    let (tx, ready) = tokio::sync::oneshot::channel();
    let (_quit, rx) = watch::channel(false);
    let task = tokio::spawn(connect(root.to_owned(), Some(id.to_owned()), rx, tx));
    let mut reader = ready.await.unwrap().unwrap();
    assert!(reader.frames.borrow().levels.session.read_only);
    // The second rename changes neither the file length nor the activity time.
    for title in ["同步标题", "再次改名"] {
        writer.rename_session(id, Some(title.into())).await.unwrap();
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            reader
                .frames
                .wait_for(|f| f.levels.session.title.as_deref() == Some(title)),
        )
        .await
        .unwrap()
        .unwrap();
    }
    assert_eq!(
        reader.frames.borrow().history.blocks.last().unwrap().body,
        "已收到"
    );
    reader.send.send(Command::Rewind).unwrap();
    reader.frames.wait_for(|f| f.error.is_some()).await.unwrap();
    assert!(!writer.state().history.is_empty());
    assert!(builder.try_resume_writer(id).await.unwrap().is_none());
    writer.shutdown().await;
    reader.retry_writer.notify_one();
    reader
        .frames
        .wait_for(|f| !f.levels.session.read_only)
        .await
        .unwrap();
    assert_eq!(
        reader.frames.borrow().levels.session.id.as_deref(),
        Some(id)
    );
    assert!(builder.try_resume_writer(id).await.unwrap().is_none());
    let (result, saved) = tokio::sync::oneshot::channel();
    reader
        .rename
        .send(Rename {
            id: id.into(),
            title: Some("窗口标题".into()),
            result,
        })
        .unwrap();
    saved.await.unwrap().unwrap();
    drop(reader);
    task.await.unwrap();
}

async fn resume_and_cancel(root: PathBuf, id: String) {
    desktop_observes_a_session_open_in_the_terminal(&root, &id).await;
    let (tx, ready) = tokio::sync::oneshot::channel();
    let (quit, rx) = watch::channel(false);
    let task = tokio::spawn(connect(root.clone(), Some(id.clone()), rx, tx));
    let mut conn = ready.await.unwrap().unwrap();
    assert!(!conn.frames.borrow().levels.session.read_only);
    assert_eq!(
        conn.frames.borrow().levels.session.title.as_deref(),
        Some("窗口标题")
    );
    assert_eq!(
        conn.frames.borrow().history.blocks.last().unwrap().body,
        "已收到"
    );
    assert!(conn.frames.borrow().history.blocks.windows(2).any(
        |pair| matches!(pair[0].kind, BlockKind::Thinking(Some(ms)) if ms>0)
            && pair[0].body == "检查输入"
            && !pair[0].running
            && pair[1].kind == BlockKind::Assistant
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
                .is_some_and(|r| r.kind == BlockKind::Assistant && r.body.contains("已收到"))
        {
            assert!(f.live.last().unwrap().running);
            for text in ["先写测试", "再改代码"] {
                conn.send
                    .send(Command::Schedule {
                        input: Input::Chat(text.into()),
                        delivery: Delivery::NextTurn,
                    })
                    .unwrap();
            }
            conn.send
                .send(Command::Cancel {
                    turn_id: f.levels.phase.turn_id().unwrap(),
                })
                .unwrap();
            stopped = true;
        }
        if stopped && f.levels.phase.is_idle() {
            assert!(f.queued_inputs.is_empty());
            assert_eq!(f.commands_processed, 4);
            assert_eq!(
                f.outbox.take_returns(f.commands_processed),
                vec![ReturnedDraft::Local(2), ReturnedDraft::Local(3)]
            );
            assert!(f.outbox.take_returns(f.commands_processed).is_empty());
            assert!(
                f.history
                    .blocks
                    .iter()
                    .any(|r| r.kind == BlockKind::Stopped && r.body.contains("已收到"))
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
            f.levels.phase.is_idle() && f.history.blocks.iter().any(|r| r.body == "继续对话")
        })
        .await
        .unwrap();
    let resumed = conn.frames.borrow().history.clone();
    assert_eq!(resumed.blocks.last().unwrap().body, "已收到");
    assert_eq!(
        resumed
            .blocks
            .iter()
            .filter(|r| r.kind == BlockKind::Stopped)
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
                .any(|row| row.running && row.kind == BlockKind::Assistant)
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
}
async fn reopen_and_branch(root: PathBuf, id: String) {
    let (tx, ready) = tokio::sync::oneshot::channel();
    let (quit, rx) = watch::channel(false);
    let task = tokio::spawn(connect(root.clone(), Some(id.clone()), rx, tx));
    let mut reopened = ready.await.unwrap().unwrap();
    let rows = reopened.frames.borrow().history.blocks.clone();
    assert_eq!(rows.last().unwrap().body, "关闭窗口");
    assert_eq!(rows.last().unwrap().kind, BlockKind::User);
    assert!(rows.iter().any(|r| r.body == "继续对话"));
    assert!(reopened.frames.borrow().pending.is_none());
    let dir = dirs::sessions_dir().unwrap();
    let source = session::Session::open(&dir, &id).await.unwrap();
    let answer = rows
        .iter()
        .find(|r| r.kind == BlockKind::Assistant && r.body == "已收到")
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
    assert_eq!(history.blocks.last().unwrap().body, "分支回答");
    assert!(!history.blocks.iter().any(|r| r.body == "继续对话"));
    assert!(history.blocks.iter().any(|r| r.body == "中文"));
    compact_and_continue(&mut reopened, &id).await;
    quit.send(true).unwrap();
    task.await.unwrap();
    branch_task.await.unwrap();
    assert_eq!(session::delete_project(&dir, &root).await.unwrap().len(), 2);
    workspaces::update_recent(root.canonicalize().unwrap(), false)
        .await
        .unwrap();
    assert_eq!(recent().await, vec![root.parent().unwrap().join("项目 B")]);
    assert!(saved(std::slice::from_ref(&root)).await.unwrap()[&root].is_empty());
}

async fn configure_provider(conn: &mut Connection, url: std::net::SocketAddr) {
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
}

async fn compact_and_continue(conn: &mut Connection, id: &str) {
    conn.send
        .send(Command::Submit {
            input: Input::Slash {
                name: "compact".into(),
                args: String::new(),
            },
        })
        .unwrap();
    let cursor = {
        let frame = conn
            .frames
            .wait_for(|f| {
                f.error.is_some() || f.levels.phase.is_idle() && f.levels.session.archive.is_some()
            })
            .await
            .unwrap();
        assert!(frame.error.is_none(), "{:?}", frame.error);
        assert_eq!(frame.levels.session.id.as_deref(), Some(id));
        assert_eq!(frame.levels.session.title.as_deref(), Some("窗口标题"));
        assert_eq!(frame.history.blocks.len(), 1);
        assert!(frame.history.blocks[0].summary);
        session::ArchiveCursor::latest(frame.levels.session.archive.as_ref().unwrap())
    };
    let page = session::Session::archive_page(&dirs::sessions_dir().unwrap(), id, cursor).unwrap();
    assert!(page.messages.iter().any(|r| r.message.text() == "继续对话"));
    conn.send
        .send(Command::Submit {
            input: Input::Chat("压缩后追问".into()),
        })
        .unwrap();
    let frame = conn
        .frames
        .wait_for(|f| f.error.is_some() || f.levels.phase.is_idle() && f.history.message_count == 3)
        .await
        .unwrap();
    assert!(frame.error.is_none(), "{:?}", frame.error);
    assert_eq!(frame.levels.session.id.as_deref(), Some(id));
    assert_eq!(frame.history.blocks.last().unwrap().body, "同一会话");
}
