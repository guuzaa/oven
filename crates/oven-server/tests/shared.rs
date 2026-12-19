//! Re-exec the real server with an isolated home, just like either frontend.
use oven_app::{AgentEvent, AnswerResponse, Command, Input, ToolEvent, UserResponse};
use serde_json::json;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    time::Duration,
};

fn main() {
    oven_app::init_plugin_processes();
    oven_server::init();
    if std::env::var_os("OVEN_SESSION_TEST_HOME").is_none() {
        let dir = tempfile::tempdir().unwrap();
        assert!(
            std::process::Command::new(std::env::current_exe().unwrap())
                .env_clear()
                .env("OVEN_SESSION_TEST_HOME", dir.path())
                .env("HOME", dir.path())
                .env("USERPROFILE", dir.path())
                .envs(std::env::vars_os().filter(|(key, _)| matches!(
                    key.to_string_lossy().to_uppercase().as_str(),
                    "SYSTEMROOT" | "COMSPEC" | "TEMP" | "TMP" | "PATH" | "WINDIR"
                )))
                .env("NO_PROXY", "127.0.0.1")
                .current_dir(dir.path())
                .status()
                .unwrap()
                .success()
        );
        return;
    }
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        tokio::time::timeout(Duration::from_secs(25), run())
            .await
            .unwrap()
    });
}

fn provider(listener: TcpListener) {
    let mut step = 0;
    while step < 2 {
        let (mut socket, _) = listener.accept().unwrap();
        let mut input = BufReader::new(&socket);
        let mut len = 0;
        let mut get = false;
        loop {
            let mut line = String::new();
            assert_ne!(input.read_line(&mut line).unwrap(), 0);
            get |= line.starts_with("GET ");
            if line == "\r\n" {
                break;
            }
            if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                len = size.trim().parse().unwrap()
            }
        }
        if get {
            write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{{\"data\":[]}}").unwrap();
            continue;
        }
        let mut body = vec![0; len];
        input.read_exact(&mut body).unwrap();
        let delta = if step == 0 {
            json!({"tool_calls":[{"index":0,"id":"one","type":"function","function":{"name":"answer","arguments":r#"{"question":"Proceed?","options":[{"label":"proceed"}]}"#}}]})
        } else {
            assert!(String::from_utf8_lossy(&body).contains("proceed"));
            json!({"content":"transfer complete"})
        };
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let finish = if step == 0 { "tool_calls" } else { "stop" };
        for (delta, why) in [(delta, None), (json!({}), Some(finish))] {
            let data = json!({"id":"reply","model":"local","choices":[{"index":0,"delta":delta,"finish_reason":why}]});
            write!(socket, "data: {data}\n\n").unwrap();
        }
        step += 1;
        write!(socket, "data: [DONE]\n\n").unwrap();
    }
}

async fn run() {
    let root = std::env::current_dir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    std::fs::create_dir(".oven").unwrap();
    std::fs::write(".oven/config.toml",format!("[provider]\nname='deepseek'\nmodel='deepseek-v4-flash'\napi_key='fixture-secret'\nbase_url='http://{}'\n",listener.local_addr().unwrap())).unwrap();
    let fixture = std::thread::spawn(move || provider(listener));
    let a = oven_client::open(&root, None, false).await.unwrap();
    let id = a.session_id().unwrap();
    let mut events = a.subscribe();
    a.submit(Input::Chat("ask".into())).await.unwrap();
    let request = loop {
        let ev = events.recv().await.unwrap();
        if let oven_app::AppEventKind::Agent(agent) = &ev.kind
            && let AgentEvent::Tool(ToolEvent::QuestionAsked { request_id, .. }) = agent.event
        {
            break request_id;
        }
        if let oven_app::AppEventKind::Error { message } = &ev.kind {
            panic!("{message}")
        }
    };
    let b = oven_client::open(&root, Some(&id), false).await.unwrap();
    let _events = b.subscribe();
    assert!(b.is_read_only());
    assert!(b.state().pending_request.is_some());
    assert!(b.apply(Command::Rewind).await.is_err());
    // Rename travels through the transport even from a read-only client.
    assert!(b.rename_session(&id, Some("denied".into())).await.is_err());
    let mut state = b.watch_state();
    a.shutdown().await;
    state
        .wait_for(|s| !s.levels.session.read_only)
        .await
        .unwrap();
    let returning = oven_client::open(&root, Some(&id), false).await.unwrap();
    assert!(returning.is_read_only());
    returning.shutdown().await;
    b.shutdown().await;
    let c = oven_client::open(&root, Some(&id), false).await.unwrap();
    let _events = c.subscribe();
    let mut state = c.watch_state();
    state
        .wait_for(|s| !s.levels.session.read_only)
        .await
        .unwrap();
    assert!(
        c.respond(
            request,
            UserResponse::Answer(AnswerResponse::Answered {
                answer: "proceed".into()
            })
        )
        .await
    );
    state
        .wait_for(|s| s.levels.phase.is_idle() && !s.history.is_empty())
        .await
        .unwrap();
    c.shutdown().await;
    fixture.join().unwrap();
    while std::path::Path::new(".oven/run/pid").exists() {
        tokio::time::sleep(Duration::from_millis(5)).await
    }
    // Two simultaneous cold restores must agree on the writer and replay
    // the durable history without contacting the now stopped provider.
    let (x, y) = tokio::join!(
        oven_client::open(&root, Some(&id), false),
        oven_client::open(&root, Some(&id), false)
    );
    let (x, y) = (x.unwrap(), y.unwrap());
    assert_ne!(x.is_read_only(), y.is_read_only());
    assert!(!x.state().history.is_empty());
    assert_eq!(x.state().history.len(), y.state().history.len());
    x.shutdown().await;
    y.shutdown().await;
    while std::path::Path::new(".oven/run/pid").exists() {
        tokio::time::sleep(Duration::from_millis(5)).await
    }
    let data = std::fs::read_to_string(format!(".oven/sessions/{id}.jsonl")).unwrap();
    assert_eq!(data.matches("transfer complete").count(), 1);
    assert!(!data.contains("fixture-secret"));
}
