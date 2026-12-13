use super::*;
use serde_json::json;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
};

// Isolate the actual app's global config, session directory and recent index.
// Set HOME on the child process before Tokio starts any threads.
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
    if std::env::var_os("OVEN_TEST_CHILD").is_some() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            tokio::time::timeout(Duration::from_secs(15), run())
                .await
                .unwrap()
        });
        return;
    }
    let home = tempdir::TempDir::new("oven-desktop").unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "runtime::tests::conversation", "--nocapture"])
        .env("OVEN_TEST_CHILD", "1")
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("NO_PROXY", "127.0.0.1")
        .current_dir(home.path())
        .status()
        .unwrap();
    assert!(status.success())
}

fn serve(listener: TcpListener) {
    let mut posts = 0;
    for stream in listener.incoming() {
        let mut stream = stream.unwrap();
        let mut reader = BufReader::new(&stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let get = line.starts_with("GET ");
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
        write!(stream, "data: {}\n\n", chunk(delta, None)).unwrap();
        std::thread::sleep(Duration::from_millis(150));
        if posts == 3 {
            continue;
        }
        let reason = if posts == 1 { "tool_calls" } else { "stop" };
        write!(
            stream,
            "data: {}\n\ndata: [DONE]\n\n",
            chunk(json!({}), Some(reason))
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
    std::fs::write(
        root.join(".oven.toml"),
        format!(
            r#"active = "fixture"
[providers.fixture]
model = "local"
protocol = "completions"
base_url = "http://{url}/v1"
api_key = "dummy"
"#
        ),
    )
    .unwrap();
    let (quit, rx) = watch::channel(false);
    let (tx, ready) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(connect(root.clone(), None, rx, tx));
    let mut conn = ready.await.unwrap().unwrap();
    conn.send
        .send(Command::Submit {
            input: Input::Chat("开始".into()),
        })
        .unwrap();
    let mut answered = false;
    let mut streamed = false;
    loop {
        conn.frames.changed().await.unwrap();
        let f = conn.frames.borrow_and_update().clone();
        assert!(f.error.is_none(), "{:?}", f.error);
        if let Some(p) = f.pending
            && !answered
        {
            assert_eq!(p.text.render(crate::i18n::Locale::En), "选择语言");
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
        streamed |= f.live.contains("已收到");
        if f.levels.phase.is_idle() && f.history.rows.iter().any(|r| r.body == "已收到") {
            break;
        }
    }
    assert!(streamed && answered);
    let id = conn.frames.borrow().levels.session.id.clone().unwrap();
    let probe = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "runtime::tests::conversation"])
        .env("OVEN_LOCK_PROBE", id)
        .status()
        .unwrap();
    assert!(probe.success());
    quit.send(true).unwrap();
    task.await.unwrap();
    let entries = saved(&root).await.unwrap();
    assert_eq!(recent().await, vec![root.canonicalize().unwrap()]);
    // Opening a folder before the first prompt must also make it switchable.
    let other = root.parent().unwrap().join("项目 B");
    std::fs::create_dir(&other).unwrap();
    projects::remember(other.clone()).await.unwrap();
    assert_eq!(
        recent().await,
        vec![other.clone(), root.canonicalize().unwrap()]
    );
    projects::remember(root.canonicalize().unwrap())
        .await
        .unwrap();
    projects::remember(root.canonicalize().unwrap())
        .await
        .unwrap();
    assert_eq!(recent().await, vec![root.canonicalize().unwrap(), other]);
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
    preferences::save(crate::i18n::Locale::Zh).await.unwrap();
    assert_eq!(preferences::load(), crate::i18n::Locale::Zh);
    preferences::save(crate::i18n::Locale::En).await.unwrap();
    assert_eq!(preferences::load(), crate::i18n::Locale::En);
    assert_eq!(entries.len(), 1);
    let (tx, ready) = tokio::sync::oneshot::channel();
    let (quit, rx) = watch::channel(false);
    let task = tokio::spawn(connect(root, Some(entries[0].0.clone()), rx, tx));
    let mut conn = ready.await.unwrap().unwrap();
    assert_eq!(
        conn.frames.borrow().history.rows.last().unwrap().body,
        "已收到"
    );
    conn.send
        .send(Command::Submit {
            input: Input::Chat("中断测试".into()),
        })
        .unwrap();
    let mut stopped = false;
    loop {
        conn.frames.changed().await.unwrap();
        let f = conn.frames.borrow_and_update().clone();
        if !stopped && f.live.contains("已收到") {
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
    quit.send(true).unwrap();
    task.await.unwrap();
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
    file.append(&diff);
    file.append("- 删除\n+ 替换");
    assert_eq!((file.edits, file.added, file.removed), (2, 5001, 1));
    assert!(file.chunks.iter().all(|chunk| chunk.lines().count() <= 48));
    assert_eq!(file.chunks.join("\n"), format!("{diff}\n- 删除\n+ 替换"));
}
