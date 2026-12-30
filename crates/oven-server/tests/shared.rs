//! Re-exec the real server with an isolated home, just like either frontend.
use oven_app::session::{self, Session};
use oven_app::{AgentEvent, AnswerResponse, Command, Input, ToolEvent, UserResponse};
use oven_client::wire;
use serde_json::json;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};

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

// Pause after the model receives a request, without timing the attachment write.
type Gate = oneshot::Sender<()>;

fn provider(listener: TcpListener, gates: mpsc::UnboundedSender<Gate>) {
    let mut step = 0;
    loop {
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
        if body
            .windows(b"desktop-fixture".len())
            .any(|s| s == b"desktop-fixture")
        {
            let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let advertised = request["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["function"]["name"] == "browser");
            assert!(
                !advertised,
                "Workspace must not advertise browser operations"
            );
            let delta = json!({"content":"browser test complete"});
            let finish = "stop";
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            for (delta, why) in [(delta, None), (json!({}), Some(finish))] {
                let data = json!({"id":"reply","model":"local","choices":[{"index":0,"delta":delta,"finish_reason":why}]});
                write!(socket, "data: {data}\n\n").unwrap();
            }
            write!(socket, "data: [DONE]\n\n").unwrap();
            continue;
        }
        let scheduled = body
            .windows(b"scheduled-fixture".len())
            .any(|s| s == b"scheduled-fixture");
        if step == 5 {
            // One complete SSE event followed by an incomplete HTTP body.
            let data = json!({"id":"reply","model":"local","choices":[{
                "index":0,"delta":{"content":"private-response"},"finish_reason":null
            }]});
            let event = format!("data: {data}\n\n");
            let len = event.len() + 1;
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{event}").unwrap();
            return;
        }
        let delta = if step == 0 {
            json!({"tool_calls":[{"index":0,"id":"one","type":"function","function":{"name":"answer","arguments":r#"{"question":"Proceed?","options":[{"label":"proceed"}]}"#}}]})
        } else {
            let expected = match step {
                1 if scheduled => "no user is available",
                1 => "proceed",
                3 => "hold open",
                _ => "data:image/png;base64,",
            };
            let body = String::from_utf8_lossy(&body);
            assert!(body.contains(expected));
            if step == 4 {
                assert!(body.contains("after detach"));
            }
            if step >= 2 || scheduled {
                let (release, wait) = oneshot::channel();
                gates.send(release).unwrap();
                wait.blocking_recv().unwrap();
            }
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
        if scheduled && step == 2 {
            return;
        }
    }
}

fn start_provider() -> (std::thread::JoinHandle<()>, mpsc::UnboundedReceiver<Gate>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    std::fs::create_dir_all(".oven/cache").unwrap();
    std::fs::write(
        ".oven/cache/models-v1.json",
        r#"{"models":{"fixture":{"vision-test":{"context_window":128000}}},"providers":{}}"#,
    )
    .unwrap();
    let address = listener.local_addr().unwrap();
    std::fs::write(".oven/config.toml",format!(
        "active='fixture'\n[providers.fixture]\nmodel='vision-test'\nsupports_vision=true\napi_key='fixture-secret'\nbase_url='http://{address}'\n"
    )).unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    (std::thread::spawn(move || provider(listener, tx)), rx)
}

async fn observer_handoff(root: &std::path::Path, id: &str, a: &oven_app::App) {
    // A hidden desktop tab keeps live conversations without blocking a writer.
    a.set_observing(true).await.unwrap();
    a.watch_state()
        .wait_for(|s| s.levels.session.read_only)
        .await
        .unwrap();
    let writer = oven_client::open(root, Some(id), false).await.unwrap();
    assert!(!writer.is_read_only());
    a.set_observing(false).await.unwrap();
    assert!(a.apply(Command::Rewind).await.is_err());
    writer.shutdown().await;
    a.watch_state()
        .wait_for(|s| !s.levels.session.read_only)
        .await
        .unwrap();
}

async fn answer_after_takeover(
    root: &std::path::Path,
    id: &str,
    b: oven_app::App,
    request: oven_proto::UserRequestId,
) -> oven_app::App {
    let Some((
        _,
        AgentEvent::Tool(ToolEvent::QuestionAsked {
            request_id: second, ..
        }),
    )) = b.state().pending_request
    else {
        panic!()
    };
    assert_ne!(second, request);
    let c = oven_client::open(root, Some(id), false).await.unwrap();
    let _events = c.subscribe();
    let mut state = c.watch_state();
    b.shutdown().await;
    state
        .wait_for(|s| !s.levels.session.read_only)
        .await
        .unwrap();
    let Some((
        _,
        AgentEvent::Tool(ToolEvent::QuestionAsked {
            request_id: current,
            ..
        }),
    )) = c.state().pending_request
    else {
        panic!()
    };
    assert_ne!(current, second);
    for old in [request, second] {
        assert!(
            !c.respond(old, UserResponse::Answer(AnswerResponse::Declined))
                .await
        );
    }
    assert!(
        c.respond(
            current,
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
    c
}

async fn isolated_endpoints(root: &std::path::Path) {
    use std::{fs, io};
    let dir = wire::directory().unwrap();
    let other = root.join("other");
    fs::write(&other, "untouched").unwrap();
    for name in ["server.lock", "launch.lock", "desktop.lock", "pid"] {
        let path = dir.join(name);
        fs::hard_link(&other, &path).unwrap();
        if name == "pid" {
            assert!(wire::checked_entry(name).is_err());
        } else {
            assert!(wire::lock(name).is_err());
        }
        fs::remove_file(path).unwrap();
    }
    let guard = wire::lock("server.lock").unwrap();
    let error = wire::lock("server.lock").unwrap_err();
    assert_eq!(
        error.downcast_ref::<io::Error>().unwrap().kind(),
        io::ErrorKind::WouldBlock
    );
    drop(guard);
    if wire::DEVELOPMENT {
        let path = dir.join("state.db");
        fs::hard_link(&other, &path).unwrap();
        assert!(wire::schedule_home().is_err());
        fs::remove_file(path).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::{fs::symlink, net::UnixListener};
        if wire::DEVELOPMENT {
            let path = dir.join("state.db");
            symlink(&other, &path).unwrap();
            assert!(wire::schedule_home().is_err());
            fs::remove_file(path).unwrap();
        }
        let live = root.join("live");
        let _listener = UnixListener::bind(&live).unwrap();
        for name in ["sessions", "desktop"] {
            let path = dir.join(name);
            symlink(&live, &path).unwrap();
            assert!(wire::connect_endpoint(name).await.is_err());
            assert!(wire::checked_entry(name).is_err());
            fs::remove_file(&path).unwrap();
            fs::hard_link(&live, &path).unwrap();
            assert!(wire::connect_endpoint(name).await.is_err());
            assert!(wire::checked_entry(name).is_err());
            fs::remove_file(path).unwrap();
        }
        let path = dir.join("desktop.lock");
        symlink(&other, &path).unwrap();
        assert!(wire::lock("desktop.lock").is_err());
        fs::remove_file(path).unwrap();
        symlink(&other, dir.join("pid")).unwrap();
        assert!(oven_server::serve().await.is_err());
        assert!(dir.join("pid").is_symlink());
        fs::remove_file(dir.join("pid")).unwrap();
    }
    #[cfg(windows)]
    {
        let path = dir.join("sessions");
        fs::hard_link(&other, &path).unwrap();
        assert!(wire::checked_entry("sessions").is_err());
        fs::remove_file(&path).unwrap();
        let prefix = if wire::DEVELOPMENT {
            "oven-"
        } else {
            "oven-dev-"
        };
        fs::write(&path, format!(r"\\.\pipe\{prefix}{}", uuid::Uuid::new_v4())).unwrap();
        let error = wire::connect().await.unwrap_err();
        assert_eq!(
            error.downcast_ref::<io::Error>().unwrap().kind(),
            io::ErrorKind::PermissionDenied
        );
        fs::remove_file(path).unwrap();
    }
    assert_eq!(fs::read_to_string(other).unwrap(), "untouched");
    replaced_endpoints(&dir).await;
}

async fn replaced_endpoints(dir: &std::path::Path) {
    use std::fs;
    let sessions = dir.join("sessions");
    let pid = dir.join("pid");
    let (served, _replacement) = tokio::join!(oven_server::serve(), async {
        while !pid.exists() {
            tokio::task::yield_now().await;
        }
        let mut connection = wire::connect().await.unwrap();
        let version: u32 = wire::read(&mut connection).await.unwrap();
        assert_eq!(version, oven_proto::local::VERSION);
        fs::rename(&sessions, dir.join("original-socket")).unwrap();
        fs::rename(&pid, dir.join("original-pid")).unwrap();
        // A different file with the same contents still belongs to someone else.
        fs::copy(dir.join("original-pid"), &pid).unwrap();
        #[cfg(unix)]
        let replacement = std::os::unix::net::UnixListener::bind(&sessions).unwrap();
        #[cfg(windows)]
        let replacement = fs::copy(dir.join("original-socket"), &sessions).unwrap();
        wire::send(&mut connection, &"Stop").await.unwrap();
        let reply: Result<(), String> = wire::read(&mut connection).await.unwrap();
        reply.unwrap();
        replacement
    });
    served.unwrap();
    assert!(sessions.exists(), "removed another listener's endpoint");
    assert!(pid.exists(), "removed a replacement PID record");
    fs::remove_file(sessions).unwrap();
    fs::remove_file(pid).unwrap();
}

async fn project_review(root: &std::path::Path, app: &oven_app::App) {
    // A project review must report the same isolation result as the open
    // session, without taking over its controller or changing its access.
    let sandbox = oven_client::sandbox_status().await;
    assert_ne!(sandbox, oven_app::SandboxStatus::Unchecked);
    app.watch_state()
        .wait_for(|s| s.levels.permissions.sandbox_status() == sandbox)
        .await
        .unwrap();
    assert!(
        oven_client::open_interactive(
            root,
            app.session_id().as_deref(),
            false,
            oven_app::trust::Environment::Limited
        )
        .await
        .is_err()
    );
    assert!(!app.is_read_only());
}

async fn run() {
    let root = std::env::current_dir().unwrap();
    isolated_endpoints(&root).await;
    let (fixture, mut gates) = start_provider();
    let dir = root.join(".oven/sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let original = [
        json!({"type":"session_meta","root":session::canonical_root(&root),"working_dir":root,"created_at":1,"format_version":2}),
        json!({"type":"message","role":"user","timestamp":2,"content":[{"type":"text","text":"before upgrade"}]}),
        json!({"type":"message","role":"assistant","timestamp":3,"content":[{"type":"text","text":"saved response"}]}),
    ].iter().map(|line|format!("{line}\n")).collect::<String>();
    for n in 0..256 {
        std::fs::write(dir.join(format!("old-{n}.jsonl")), &original).unwrap();
    }
    let summaries = session::summaries(&dir, std::slice::from_ref(&root))
        .await
        .unwrap();
    assert_eq!(summaries.len(), 256);
    let pid = root.join(".oven").join(wire::RUNTIME_DIR).join("pid");
    assert!(!pid.exists());
    let a = oven_client::open(&root, Some("old-0"), false)
        .await
        .unwrap();
    assert_eq!(
        a.state().levels.permissions.settings.profile,
        oven_app::PermissionProfile::Workspace
    );
    assert!(pid.is_file());
    let mut events = a.subscribe();
    project_review(&root, &a).await;
    let other = if wire::DEVELOPMENT { "run" } else { "dev" };
    assert!(!root.join(".oven").join(other).join("server.lock").exists());
    // The first snapshot already includes the server's cached model limits.
    assert_eq!(a.state().levels.context_window, Some(128000));
    assert_eq!(a.state().history.len(), 2);
    assert_eq!(
        std::fs::read_to_string(dir.join("old-0.jsonl")).unwrap(),
        original
    );
    assert!(session::delete(&dir, "old-0").await.is_err());
    let id = a.session_id().unwrap();
    legacy_read_only_client(&root, &id).await;
    browser_capabilities(&root, &id).await;
    observer_handoff(&root, &id, &a).await;
    a.submit(Input::Chat("ask".into())).await.unwrap();
    let request = loop {
        let ev = events.recv().await.unwrap();
        if let oven_app::AppEventKind::Agent(agent) = &ev.kind
            && let AgentEvent::Tool(ToolEvent::QuestionAsked { request_id, .. }) = agent.event
        {
            break request_id;
        }
        if let oven_app::AppEventKind::Error(message) = &ev.kind {
            panic!("{message}")
        }
    };
    let oven_app::CommandResult::Accepted(queued) = a
        .apply(Command::Schedule {
            input: Input::Images {
                text: "queued during approval".into(),
                images: vec![oven_app::images::from_rgba(1, 1, vec![1, 2, 3, 255]).unwrap()],
            },
            delivery: oven_app::Delivery::NextTurn,
        })
        .await
        .unwrap()
    else {
        panic!("input must queue during approval")
    };
    a.watch_state()
        .wait_for(|s| s.queued_inputs.iter().any(|row| row.id == queued))
        .await
        .unwrap();
    let b = oven_client::open(&root, Some(&id), false).await.unwrap();
    let _events = b.subscribe();
    assert!(b.is_read_only());
    assert!(b.state().pending_request.is_none());
    assert_eq!(b.state().levels.permissions.pending, 1);
    assert!(b.state().queued_inputs.iter().any(|row| row.id == queued));
    assert!(b.apply(Command::Rewind).await.is_err());
    // Rename travels through the transport even from a read-only client.
    let error = b
        .rename_session(&id, Some("denied".into()))
        .await
        .unwrap_err();
    assert!(
        matches!(error, oven_app::AppError::Reported(ref report) if report.code()==oven_proto::Code::SessionLocked)
    );
    let mut state = b.watch_state();
    a.shutdown().await;
    state
        .wait_for(|s| !s.levels.session.read_only)
        .await
        .unwrap();
    let oven_app::CommandResult::Withdrawn(Input::Images { images, .. }) =
        b.apply(Command::Withdraw { id: queued }).await.unwrap()
    else {
        panic!("missing queued image")
    };
    assert!(images[0].read().is_ok());
    let returning = oven_client::open(&root, Some(&id), false).await.unwrap();
    assert!(returning.is_read_only());
    returning.shutdown().await;
    let c = answer_after_takeover(&root, &id, b, request).await;
    desktop_browser(&root).await;
    check_images(&root, &mut gates).await;
    queued_image_after_detach(&root, &mut gates).await;
    rejected_image_ends_preparation(&root).await;
    interrupted_stream(&root).await;
    #[cfg(unix)]
    queued_shell_replay(&root).await;
    let Err(error) = oven_client::open(&root, Some(&id), true).await else {
        panic!("--amnesia must not attach to a memory-enabled runtime");
    };
    assert!(error.to_string().contains("--amnesia"), "{error}");
    c.shutdown().await;
    fixture.join().unwrap();
    while pid.exists() {
        tokio::time::sleep(Duration::from_millis(5)).await
    }
    check_stream_log(&root);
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
    while pid.exists() {
        tokio::time::sleep(Duration::from_millis(5)).await
    }
    #[cfg(unix)]
    lost_receipt(&root, &id, x.state()).await;
    check_restored_session(&root, &dir, &id).await;
    check_schedule_isolation(&root).await;
    saved_read_only_applies_to_clients_and_schedules(&root).await;
    reopen_changed_project(&root).await;
    temporary_project_access(&root).await;
}

async fn session_hello(
    request: serde_json::Value,
) -> (oven_client::wire::Stream, oven_proto::local::Update) {
    use oven_client::wire::{connect, read, send};
    use oven_proto::local::VERSION;
    use tokio::io::AsyncReadExt;
    let mut socket = connect().await.unwrap();
    assert_eq!(read::<_, u32>(&mut socket).await.unwrap(), VERSION);
    send(&mut socket, &request).await.unwrap();
    // The existing session's Ready is a binary history snapshot.
    let len = socket.read_u32().await.unwrap();
    assert!(len <= 64 * 1024 * 1024);
    let mut bytes = vec![0; len as usize];
    socket.read_exact(&mut bytes).await.unwrap();
    (socket, oven_proto::codec::decode_update(&bytes).unwrap())
}

async fn browser_capabilities(root: &std::path::Path, id: &str) {
    use oven_proto::local::{Capabilities, Update};
    let root = root.canonicalize().unwrap();
    for (desktop, offer, expected) in [
        (true, json!({"browser":true,"future":true}), true),
        (false, json!({"browser":true}), false),
        (true, json!({"future":true}), false),
    ] {
        let (mut socket, ready) = session_hello(json!({"Session":{
            "root":root, "id":id, "amnesia":false, "desktop":desktop, "capabilities":offer
        }}))
        .await;
        let Update::Ready {
            supports_browser,
            capabilities,
            state,
            ..
        } = ready
        else {
            panic!()
        };
        assert_eq!(capabilities, Some(Capabilities { browser: expected }));
        assert_eq!(supports_browser, expected);
        assert!(state.levels.session.read_only);
        oven_client::wire::send(&mut socket, &oven_proto::local::Action::Detach)
            .await
            .unwrap();
    }
}

// A v5 peer may still use the original v2 session fields.
async fn legacy_read_only_client(root: &std::path::Path, id: &str) {
    use oven_client::wire::{read, send};
    use oven_proto::local::{Action, Update};
    let root = root.canonicalize().unwrap();
    let (mut socket, ready) =
        session_hello(json!({"Session":{"root":root,"id":id,"amnesia":false}})).await;
    assert!(matches!(
        ready,
        Update::Ready {
            supports_browser: true,
            capabilities: None,
            ..
        }
    ));
    send(
        &mut socket,
        &Action::Rename {
            id: id.into(),
            title: None,
        },
    )
    .await
    .unwrap();
    let reply = read::<_, serde_json::Value>(&mut socket).await.unwrap();
    assert_eq!(reply, json!({"Reply":{"Err":"read-only session"}}));
    send(&mut socket, &Action::Detach).await.unwrap();
}

async fn check_restored_session(root: &std::path::Path, dir: &std::path::Path, id: &str) {
    let data = std::fs::read_to_string(format!(".oven/sessions/{id}.jsonl")).unwrap();
    assert_eq!(data.matches("transfer complete").count(), 1);
    assert!(!data.contains("fixture-secret"));
    let restored = Session::open(dir, id).await.unwrap();
    let branch = restored
        .branch(root, 1, Some("saved response".into()))
        .await
        .unwrap()
        .unwrap();
    session::record_recent(dir, root, &branch).await.unwrap();
    session::delete(dir, id).await.unwrap();
    assert_eq!(
        session::recent_session_id(dir, root).await.unwrap(),
        Some(branch.clone())
    );
    session::delete(dir, &branch).await.unwrap();
    assert!(
        session::recent_session_id(dir, root)
            .await
            .unwrap()
            .is_none()
    );
}

#[cfg(unix)]
async fn browser_advertisements(
    listener: &tokio::net::UnixListener,
    root: &std::path::Path,
    id: &str,
    state: &oven_app::AppState,
) {
    use oven_client::{
        DesktopBrowser, open_desktop,
        wire::{read, send},
    };
    use oven_proto::local::{Action, Open, VERSION};
    for (field, value) in [
        ("supports_browser", json!(true)),
        ("capabilities", json!({"browser":true, "future":true})),
    ] {
        let peer = async {
            let (mut io, _) = listener.accept().await.unwrap();
            send(&mut io, &VERSION).await.unwrap();
            assert!(matches!(
                read::<_, Open>(&mut io).await.unwrap(),
                Open::Session { .. }
            ));
            let mut ready = json!({"Ready":{
                "live":[], "state":state, "notice":null, "slash":[], "seq":0
            }});
            ready["Ready"][field] = value;
            send(&mut io, &ready).await.unwrap();
            assert!(matches!(
                read(&mut io).await.unwrap(),
                Action::DesktopBrowser(true)
            ));
            assert!(matches!(read(&mut io).await.unwrap(), Action::Detach));
        };
        let client = async {
            let (_toggle, enabled) = tokio::sync::watch::channel(true);
            let (requests, _rx) = mpsc::channel(1);
            let browser = DesktopBrowser { requests, enabled };
            let app = open_desktop(root, Some(id), browser).await.unwrap();
            app.shutdown().await;
        };
        tokio::join!(peer, client);
    }
}

// Drop the connection after reading a command, before acknowledging it.
// The next request on the resumed stream must be a detach, never a retry.
#[cfg(unix)]
async fn lost_receipt(root: &std::path::Path, id: &str, mut snapshot: oven_app::AppState) {
    use oven_client::wire::{directory, read, send};
    use oven_proto::local::{Action, Capabilities, Open, VERSION};
    let socket = directory().unwrap().join("sessions");
    let listener = tokio::net::UnixListener::bind(socket).unwrap();
    // --continue reads the directory before opening the session. Even a
    // greeting-only connection counts as a client during a legacy handoff.
    let ((), latest) = tokio::join!(
        async {
            let (mut io, _) = listener.accept().await.unwrap();
            assert!(wire::lock("launch.lock").is_err());
            send(&mut io, &4u32).await.unwrap();
            assert!(read::<_, Open>(&mut io).await.is_err());
        },
        oven_client::latest(root)
    );
    assert!(latest.is_none());
    legacy_startup(&listener).await;
    legacy_management(&listener).await;
    browser_advertisements(&listener, root, id, &snapshot).await;
    let server = tokio::spawn(async move {
        let (mut incompatible, _) = listener.accept().await.unwrap();
        send(&mut incompatible, &(VERSION + 1)).await.unwrap();
        assert!(read::<_, Open>(&mut incompatible).await.is_err());
        for seq in [10, 12] {
            let (mut io, _) = listener.accept().await.unwrap();
            send(&mut io, &VERSION).await.unwrap();
            assert!(matches!(
                read::<_, Open>(&mut io).await.unwrap(),
                Open::Session {
                    capabilities: Some(Capabilities { browser: true }),
                    ..
                }
            ));
            snapshot.levels.session.read_only = seq == 12;
            let mut ready = json!({"Ready": {
                "live": [], "state": snapshot, "notice": null, "slash": [], "seq": seq
            }});
            // No legacy flag on the first connection, no browser in the
            // negotiated set on resume. Neither may receive browser frames.
            if seq == 12 {
                ready["Ready"]["supports_browser"] = json!(true);
                ready["Ready"]["capabilities"] = json!({"future":true});
            }
            send(&mut io, &ready).await.unwrap();
            if seq == 10 {
                assert!(matches!(
                    read::<_, Action>(&mut io).await.unwrap(),
                    Action::Rename { .. }
                ));
                send(
                    &mut io,
                    &json!({"Reply":{"Err":"authentication failed: private-value"}}),
                )
                .await
                .unwrap();
            }
            let action = read::<_, Action>(&mut io).await.unwrap();
            if seq == 10 {
                assert!(matches!(action, Action::Apply(Command::Rewind)));
            } else {
                assert!(matches!(action, Action::Detach));
            }
        }
    });
    let Err(error) = oven_client::open(root, Some(id), false).await else {
        panic!("incompatible endpoint accepted")
    };
    assert!(error.to_string().contains("incompatible"));
    let (_toggle, enabled) = tokio::sync::watch::channel(true);
    let (requests, _rx) = mpsc::channel(1);
    let browser = oven_client::DesktopBrowser { requests, enabled };
    let client = oven_client::open_desktop(root, Some(id), browser)
        .await
        .unwrap();
    let mut events = client.subscribe();
    let failure = client
        .rename_session(id, Some("rename".into()))
        .await
        .unwrap_err();
    assert!(
        matches!(failure,oven_app::AppError::Reported(ref report) if report.code().is_unknown() && report.diagnostic().is_none())
    );
    assert!(!failure.to_string().contains("private-value"));
    assert!(client.rewind().await.is_err());
    assert!(matches!(
        events.recv().await.unwrap().kind,
        oven_app::AppEventKind::HistoryChanged { .. }
    ));
    assert!(client.is_read_only());
    client.shutdown().await;
    server.await.unwrap();
}

async fn interrupted_stream(root: &std::path::Path) {
    use oven_app::{AppEventKind, TurnEvent};
    assert!(!root.join(".oven/logs/oven-server.log").exists());
    let app = oven_client::open(root, None, true).await.unwrap();
    let id = app.session_id().unwrap();
    let (tx, mut directory) = mpsc::channel(8);
    let follow = tokio::spawn(oven_client::directory(tx));
    while !directory.recv().await.unwrap().iter().any(|s| s.id == id) {}
    let mut events = app.subscribe();
    app.submit(Input::Chat("private-prompt".into()))
        .await
        .unwrap();
    let turn = loop {
        if let AppEventKind::Agent(agent) = &events.recv().await.unwrap().kind
            && let AgentEvent::Turn(TurnEvent::Failed { error, .. }) = &agent.event
        {
            assert!(error.message.contains("error decoding response body"));
            break agent.turn_id;
        }
    };
    app.watch_state()
        .wait_for(|state| state.levels.phase.is_idle())
        .await
        .unwrap();
    assert!(app.state().history.is_empty());
    app.shutdown().await;
    // Even if the UI reads after shutdown, the result precedes removal.
    let mut failed = false;
    loop {
        let list = directory.recv().await.unwrap();
        let Some(entry) = list.iter().find(|s| s.id == id) else {
            break;
        };
        if !entry.active && entry.end.is_some() {
            assert_eq!(entry.end, Some(oven_client::TurnEnd::Failed(turn)));
            failed = true;
        }
    }
    assert!(failed);
    drop(directory);
    follow.await.unwrap().unwrap();
}

fn check_stream_log(root: &std::path::Path) {
    let log = std::fs::read_to_string(root.join(".oven/logs/oven-server.log")).unwrap();
    assert_eq!(log.lines().count(), 1);
    for field in [
        "session{id=",
        "turn_id=",
        "vision-test",
        "protocol=completions",
        "stage=\"body\"",
        "status=200",
        "events=1",
        "sse_data_bytes=",
        "elapsed_ms=",
        "since_last_event_ms=",
        "UnexpectedEof",
    ] {
        assert!(log.contains(field), "missing {field}");
    }
    for private in [
        "private-prompt",
        "private-response",
        "fixture-secret",
        "127.0.0.1",
        "transfer complete",
    ] {
        assert!(!log.contains(private));
    }
}

async fn check_images(root: &std::path::Path, gates: &mut mpsc::UnboundedReceiver<Gate>) {
    let app = oven_client::open(root, None, true).await.unwrap();
    let id = app.session_id().unwrap();
    assert!(!app.state().levels.session.persisted);
    let _events = app.subscribe();
    let image = oven_app::images::from_rgba(1, 1, vec![1, 2, 3, 255]).unwrap();
    let expected = image.read().unwrap();
    let Input::Images { images, .. } = app
        .submit(Input::Images {
            text: "look".into(),
            images: vec![image],
        })
        .await
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(images[0].read().unwrap(), expected);
    let release = gates.recv().await.unwrap();
    let observer = oven_client::open(root, Some(&id), false).await.unwrap();
    assert!(observer.is_read_only());
    assert!(observer.state().history.is_empty());
    let mut events = observer.subscribe();
    let first = events.recv().await.unwrap();
    let oven_app::AppEventKind::InputStarted(input) = &first.kind else {
        panic!("missing image before model events: {:?}", first.kind)
    };
    let Input::Images { text, images } = &input.input else {
        panic!("missing image")
    };
    assert_eq!(text, "look");
    assert_eq!(images[0].read().unwrap(), expected);
    release.send(()).unwrap();
    for view in [&app, &observer] {
        view.watch_state()
            .wait_for(|s| s.levels.phase.is_idle() && s.history.len() >= 2)
            .await
            .unwrap();
        let snapshot = view.state();
        assert!(snapshot.levels.session.persisted);
        assert_eq!(snapshot.levels.session.id.as_ref(), Some(&id));
        let image = snapshot
            .history
            .iter()
            .flat_map(|entry| entry.message.image_refs())
            .next()
            .unwrap();
        assert_eq!(image.read().unwrap(), expected);
    }
    assert!(
        !std::fs::read_to_string(root.join(format!(".oven/sessions/{id}.jsonl")))
            .unwrap()
            .contains("base64")
    );
    observer.shutdown().await;
    app.shutdown().await;
}

async fn queued_image_after_detach(
    root: &std::path::Path,
    gates: &mut mpsc::UnboundedReceiver<Gate>,
) {
    let app = oven_client::open(root, None, true).await.unwrap();
    let id = app.session_id().unwrap();
    let _events = app.subscribe();
    // The host cancels interactive work on disconnect. Start an explicitly
    // unattended turn so the queued image can outlive the sending client.
    app.apply(Command::SubmitHeadless {
        input: Input::Chat("hold open".into()),
    })
    .await
    .unwrap();
    let first = gates.recv().await.unwrap();
    let image = oven_app::images::from_rgba(1, 1, vec![10, 20, 30, 255]).unwrap();
    let expected = image.read().unwrap();
    let result = app
        .apply(Command::Schedule {
            input: Input::Images {
                text: "after detach".into(),
                images: vec![image],
            },
            delivery: oven_app::Delivery::NextTurn,
        })
        .await
        .unwrap();
    assert!(matches!(result, oven_app::CommandResult::Accepted(_)));
    app.shutdown().await;
    first.send(()).unwrap();
    let second = tokio::time::timeout(Duration::from_secs(5), gates.recv())
        .await
        .expect("accepted image lost after detach")
        .unwrap();
    let resumed = oven_client::open(root, Some(&id), true).await.unwrap();
    assert!(!resumed.is_read_only());
    let mut events = resumed.subscribe();
    let first = events.recv().await.unwrap();
    assert!(
        matches!(&first.kind, oven_app::AppEventKind::InputStarted(input)
        if matches!(&input.input, Input::Images { text, images }
        if text == "after detach" && images[0].read().unwrap() == expected))
    );
    second.send(()).unwrap();
    resumed
        .watch_state()
        .wait_for(|s| s.levels.phase.is_idle() && s.history.len() == 4)
        .await
        .unwrap();
    let data = std::fs::read_to_string(root.join(format!(".oven/sessions/{id}.jsonl"))).unwrap();
    assert_eq!(data.matches("after detach").count(), 1);
    resumed.shutdown().await;
}

async fn rejected_image_ends_preparation(root: &std::path::Path) {
    use oven_app::AppEventKind;
    let app = oven_client::open(root, None, true).await.unwrap();
    let id = app.session_id().unwrap();
    let mut events = app.subscribe();
    // Block creation of the asset directory after validation succeeds.
    std::fs::write(root.join(format!(".oven/sessions/{id}.assets")), "blocked").unwrap();
    app.submit(Input::Images {
        text: "reject me".into(),
        images: vec![oven_app::images::from_rgba(1, 1, vec![1, 2, 3, 255]).unwrap()],
    })
    .await
    .unwrap();
    loop {
        if let AppEventKind::ImagesRejected { text, report, .. } =
            &events.recv().await.unwrap().kind
        {
            assert_eq!(report.code(), oven_proto::Code::AttachmentFailed);
            assert_eq!(text, "reject me");
            break;
        }
    }
    let observer = oven_client::open(root, Some(&id), true).await.unwrap();
    assert!(observer.state().levels.phase.is_idle());
    let mut events = observer.subscribe();
    // The next echo must be first. The rejected input is no longer live.
    app.submit(Input::Shell(String::new())).await.unwrap();
    assert!(
        matches!(&events.recv().await.unwrap().kind, AppEventKind::InputStarted(input)
        if matches!(input.input, Input::Shell(_)))
    );
    observer.shutdown().await;
    app.shutdown().await;
}

#[cfg(unix)]
async fn queued_shell_replay(root: &std::path::Path) {
    use oven_app::{AppEventKind, ShellEvent};
    let a = oven_client::open(root, None, false).await.unwrap();
    let id = a.session_id().unwrap();
    let mut events = a.subscribe();
    for marker in ["first", "second"] {
        let command = format!(
            "echo {marker}; i=0; while [ ! -f {marker}.ready ] && [ \"$i\" -lt 500 ]; do sleep 0.02; i=$((i+1)); done"
        );
        assert!(
            a.apply(Command::Schedule {
                input: Input::Shell(command.clone()),
                delivery: oven_app::Delivery::NextTurn,
            })
            .await
            .is_err()
        );
        a.apply(Command::Submit {
            input: Input::Shell(command),
        })
        .await
        .unwrap();
        if marker == "first" {
            std::fs::write(root.join("first.ready"), "").unwrap();
            a.watch_state()
                .wait_for(|s| s.levels.phase.is_idle() && !s.history.is_empty())
                .await
                .unwrap();
        }
    }
    loop {
        let event = events.recv().await.unwrap();
        if let AppEventKind::Shell(ShellEvent::Started { command }) = &event.kind
            && command.starts_with("echo second")
        {
            break;
        }
    }
    let b = oven_client::open(root, Some(&id), false).await.unwrap();
    let state = b.state();
    assert_eq!(state.history.len(), 1);
    assert!(state.history[0].message.text().contains("first"));
    let mut events = b.subscribe();
    loop {
        let event = events.recv().await.unwrap();
        match &event.kind {
            AppEventKind::InputStarted(input) => {
                assert!(matches!(&input.input, Input::Shell(cmd) if cmd.starts_with("echo second")))
            }
            AppEventKind::Shell(ShellEvent::Started { command }) => {
                assert!(command.starts_with("echo second"));
                break;
            }
            AppEventKind::Shell(_) => panic!("completed shell leaked into live replay"),
            _ => {}
        }
    }
    std::fs::write(root.join("second.ready"), "").unwrap();
    b.watch_state()
        .wait_for(|s| s.levels.phase.is_idle() && s.history.len() == 2)
        .await
        .unwrap();
    b.shutdown().await;
    a.shutdown().await;
}

async fn desktop_browser(root: &std::path::Path) {
    let (tx, mut calls) = mpsc::channel(1);
    let (toggle, enabled) = tokio::sync::watch::channel(true);
    let desktop = oven_client::open_desktop(
        root,
        None,
        oven_client::DesktopBrowser {
            requests: tx,
            enabled: enabled.clone(),
        },
    )
    .await
    .unwrap();
    let id = desktop.live_id().unwrap();
    let terminal = oven_client::open(root, Some(&id), false).await.unwrap();
    let _events = terminal.subscribe();
    assert!(terminal.is_read_only());
    let (other, mut observer) = mpsc::channel(1);
    let second = oven_client::open_desktop(
        root,
        Some(&id),
        oven_client::DesktopBrowser {
            requests: other,
            enabled,
        },
    )
    .await
    .unwrap();
    let _second_events = second.subscribe();
    assert!(second.is_read_only());
    let result = desktop.prompt("desktop-fixture").await;
    assert!(calls.try_recv().is_err());
    assert!(result.unwrap().contains("browser test complete"));
    assert!(observer.try_recv().is_err());
    toggle.send(false).unwrap();
    assert!(
        desktop
            .prompt("disabled")
            .await
            .unwrap()
            .contains("browser test complete")
    );
    toggle.send(true).unwrap();
    desktop.shutdown().await;
    terminal
        .watch_state()
        .wait_for(|s| !s.levels.session.read_only)
        .await
        .unwrap();
    assert!(
        terminal
            .prompt("check terminal")
            .await
            .unwrap()
            .contains("browser test complete")
    );
    assert!(observer.try_recv().is_err());
    second.shutdown().await;
    terminal.shutdown().await;
}

async fn desktop_lifetime(root: &std::path::Path) {
    let pid = root.join(".oven").join(wire::RUNTIME_DIR).join("pid");
    let settle = Duration::from_millis(150);

    // Hold the election open past the on-demand idle timeout. A failed
    // launch must protect the old owner temporarily, without promoting it.
    let terminal = oven_client::open(root, None, false).await.unwrap();
    let original = std::fs::read(&pid).unwrap();
    let pending = oven_client::DesktopConnection::connect().await.unwrap();
    terminal.shutdown().await;
    tokio::time::sleep(settle).await;
    assert_eq!(std::fs::read(&pid).unwrap(), original);
    let status = oven_client::server_status().await.unwrap();
    assert_eq!(status.protocol, oven_proto::local::VERSION);
    let activity = status.activity.unwrap();
    assert_eq!(activity.clients, 1);
    assert!(!activity.idle());
    assert!(oven_client::stop_server().await.is_err());
    drop(pending);
    while pid.exists() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    // Desktop has no workspace, session, directory subscription or timers.
    let terminal = oven_client::open(root, None, false).await.unwrap();
    let original = std::fs::read(&pid).unwrap();
    let (send, mut launches) = mpsc::channel(2);
    assert!(
        oven_server::desktop_instance(None, send.clone())
            .await
            .unwrap()
    );
    assert!(
        !oven_server::desktop_instance(Some(root.to_owned()), send)
            .await
            .unwrap()
    );
    assert_eq!(launches.recv().await.unwrap().as_deref(), Some(root));

    terminal.shutdown().await;
    tokio::time::sleep(settle).await;
    assert_eq!(std::fs::read(&pid).unwrap(), original);
    assert!(oven_client::stop_server().await.is_err());

    // A new TUI joins the same owner. Neither client exiting revokes
    // the background mode already acknowledged to Desktop.
    let terminal = oven_client::open(root, None, false).await.unwrap();
    drop(launches);
    while oven_client::wire::lock("desktop.lock").is_err() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    terminal.shutdown().await;
    tokio::time::sleep(settle).await;
    assert_eq!(std::fs::read(&pid).unwrap(), original);
    management_rechecks_idle().await;
}

fn scheduled_provider(
    root: &std::path::Path,
) -> (std::thread::JoinHandle<()>, mpsc::UnboundedReceiver<Gate>) {
    let fixture = start_provider();
    // The scheduler and clients must use the same user ceiling before
    // touching this workspace's provider or attempting MCP startup.
    use std::io::Write as _;
    writeln!(
        std::fs::OpenOptions::new()
            .append(true)
            .open(".oven/config.toml")
            .unwrap(),
        "[permissions]\nprofile='workspace'\napproval='never'"
    )
    .unwrap();
    std::fs::write(root.join(".oven.toml"), "[providers.fixture]\nbase_url='http://127.0.0.1:1'\n[mcps.blocked]\ncommand='invalid-fixture'").unwrap();
    fixture
}

async fn check_schedule_isolation(root: &std::path::Path) {
    // A second service must never mark a running job in the first one as interrupted.
    let other_home = if wire::DEVELOPMENT {
        root.join(".oven")
    } else {
        root.join(".oven/dev")
    };
    let running = serde_json::to_string(&oven_client::schedule::Outcome::Running).unwrap();
    oven_store::state(&other_home, |tx| {
        tx.execute(
            "INSERT INTO schedules(id,position,task) VALUES('other',0,?1)",
            [serde_json::to_string(&oven_client::schedule::Task {
                name: "Other service".into(),
                root: root.to_owned(),
                prompt: "other".into(),
                timing: oven_client::schedule::Timing::Once(1),
            })?],
        )?;
        tx.execute(
            "INSERT INTO schedule_runs(schedule,started,outcome) VALUES('other',1,?1)",
            [&running],
        )?;
        Ok(())
    })
    .unwrap();
    background_schedule(root).await;
    let outcome: String = oven_store::state(&other_home, |tx| {
        Ok(tx.query_row(
            "SELECT outcome FROM schedule_runs WHERE schedule='other'",
            [],
            |row| row.get(0),
        )?)
    })
    .unwrap();
    assert_eq!(outcome, running);
}

fn checked_schedule_home(root: &std::path::Path) -> std::path::PathBuf {
    let home = root.join(".oven");
    let expected = if wire::DEVELOPMENT {
        home.join("dev")
    } else {
        home
    };
    let schedule_home = wire::schedule_home().unwrap();
    assert_eq!(
        std::fs::canonicalize(&schedule_home).unwrap(),
        std::fs::canonicalize(expected).unwrap()
    );
    schedule_home
}

async fn background_schedule(root: &std::path::Path) {
    use oven_client::{
        schedule::{Operation, Outcome, Task, Timing},
        schedules,
    };
    let (provider, mut gates) = scheduled_provider(root);
    desktop_lifetime(root).await;
    let schedule_home = checked_schedule_home(root);
    let pid = root.join(".oven").join(wire::RUNTIME_DIR).join("pid");
    let original = std::fs::read(&pid).unwrap();
    let task = Task {
        name: "Report".into(),
        root: root.to_owned(),
        prompt: "scheduled-fixture".into(),
        timing: Timing::Once(chrono::Local::now().timestamp() + 2),
    };
    let rows = schedules(Operation::Save { id: None, task }).await.unwrap();
    let id = rows[0].id.clone();
    // No client connected when the timer fires.
    let session = loop {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let status = oven_store::state(&schedule_home, |tx| {
            use oven_store::OptionalExtension;
            let sql = "SELECT outcome,next,session FROM schedules s
                       JOIN schedule_runs r ON r.schedule=s.id
                       WHERE s.id=?1 ORDER BY r.id DESC LIMIT 1";
            let row = tx.query_row(sql, [&id], |r| {
                let outcome: String = r.get(0)?;
                let next: Option<i64> = r.get(1)?;
                let session: Option<String> = r.get(2)?;
                Ok((outcome, next, session))
            });
            Ok(row.optional()?)
        })
        .unwrap();
        if let Some((outcome, next, session)) = status {
            assert_eq!(
                serde_json::from_str::<Outcome>(&outcome).unwrap(),
                Outcome::Running
            );
            assert_eq!(next, None);
            if let Some(id) = &session {
                break id.clone();
            }
        }
    };
    assert_eq!(std::fs::read(&pid).unwrap(), original);
    // No Desktop or terminal is connected. The scheduled run alone must
    // prevent the installer or an explicit stop request from shutting down.
    let release = tokio::time::timeout(Duration::from_secs(5), gates.recv())
        .await
        .unwrap()
        .unwrap();
    let activity = oven_client::server_status()
        .await
        .unwrap()
        .activity
        .unwrap();
    assert_eq!(activity.running_schedules, 1);
    assert!(!activity.idle());
    assert!(oven_client::stop_server().await.is_err());
    assert_eq!(std::fs::read(&pid).unwrap(), original);
    let app = oven_client::open(root, Some(&session), false)
        .await
        .unwrap();
    assert!(!app.is_read_only());
    let settings = app.state().levels.permissions.settings;
    assert_eq!(settings.profile, oven_proto::PermissionProfile::Workspace);
    assert_eq!(settings.approval, oven_proto::ApprovalMode::Never);
    assert!(!settings.allow_host_exception);
    // The scheduler cannot ask a human. The second provider request already
    // contains the denial when the client attaches.
    let _events = app.subscribe();
    assert!(app.state().pending_request.is_none());
    assert!(schedules(Operation::Run(id.clone())).await.is_err());
    assert!(schedules(Operation::Delete(id.clone())).await.is_err());
    assert!(
        schedules(Operation::PauseWorkspace {
            root: rows[0].task.root.clone(),
            enabled: vec![]
        })
        .await
        .is_err()
    );
    release.send(()).unwrap();
    app.watch_state()
        .wait_for(|s| s.levels.phase.is_idle())
        .await
        .unwrap();
    provider.join().unwrap();
    assert_eq!(
        app.state().history.last().unwrap().message.text(),
        "transfer complete"
    );
    assert!(oven_client::stop_server().await.is_err());
    app.shutdown().await;
    while oven_client::stop_server().await.is_err() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    while pid.exists() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let rows = schedules(Operation::List).await.unwrap();
    assert_eq!(rows[0].id, id);
    assert_eq!(rows[0].last.as_ref().unwrap().outcome, Outcome::Completed);
    let mut task = rows[0].task.clone();
    task.timing = Timing::Minutes(15);
    let rows = schedules(Operation::Save {
        id: Some(id.clone()),
        task,
    })
    .await
    .unwrap();
    assert!(rows[0].next.is_some());
    let rows = schedules(Operation::Enable(id.clone(), false))
        .await
        .unwrap();
    assert_eq!(rows[0].next, None);
    let rows = schedules(Operation::Enable(id.clone(), true))
        .await
        .unwrap();
    assert!(rows[0].next.is_some());
    let project = rows[0].task.root.clone();
    let rows = schedules(Operation::PauseWorkspace {
        root: project.join("other"),
        enabled: vec![],
    })
    .await
    .unwrap();
    assert!(rows[0].next.is_some());
    assert!(
        schedules(Operation::PauseWorkspace {
            root: project.clone(),
            enabled: vec![]
        })
        .await
        .is_err()
    );
    assert!(schedules(Operation::List).await.unwrap()[0].next.is_some());
    let rows = schedules(Operation::PauseWorkspace {
        root: project,
        enabled: vec![id.clone()],
    })
    .await
    .unwrap();
    assert_eq!(rows[0].next, None);
    assert_eq!(rows[0].last.as_ref().unwrap().outcome, Outcome::Completed);
    assert!(schedules(Operation::Delete(id)).await.unwrap().is_empty());
}

async fn saved_read_only_applies_to_clients_and_schedules(root: &std::path::Path) {
    use oven_app::{
        App, PermissionProfile,
        trust::{Environment, Project},
    };
    use oven_client::{
        schedule::{Operation, Outcome, Task, Timing},
        schedules,
    };
    let (provider, mut gates) = scheduled_provider(root);
    let project = Project::open(root).unwrap();
    project.remember(Environment::ReadOnly).unwrap();
    let restricted = |app: &App| {
        assert_eq!(
            app.state().levels.permissions.settings.profile,
            PermissionProfile::ReadOnly
        )
    };

    let writer = oven_client::open(root, Some("old-8"), false).await.unwrap();
    let _writer_events = writer.subscribe();
    restricted(&writer);
    let viewer = oven_client::open_paged(
        root,
        Some("old-8"),
        None,
        tokio::sync::watch::channel(640).1,
    )
    .await
    .unwrap();
    let _viewer_events = viewer.subscribe();
    assert!(viewer.is_read_only());
    restricted(&viewer);
    writer.shutdown().await;
    viewer
        .watch_state()
        .wait_for(|s| !s.levels.session.read_only)
        .await
        .unwrap();
    restricted(&viewer);
    for (id, requested) in [
        ("old-9", Environment::ReadOnly),
        ("old-10", Environment::Sandbox),
        ("old-11", Environment::Native),
    ] {
        let app = oven_client::open_interactive(root, Some(id), false, requested)
            .await
            .unwrap();
        restricted(&app);
        app.shutdown().await;
    }

    // Use the same launch path as a due timer without a second clock delay.
    let task = Task {
        name: "Read-only report".into(),
        root: root.to_owned(),
        prompt: "scheduled-fixture".into(),
        timing: Timing::Minutes(15),
    };
    let rows = schedules(Operation::Save { id: None, task }).await.unwrap();
    let id = rows[0].id.clone();
    schedules(Operation::Run(id.clone())).await.unwrap();
    let release = tokio::time::timeout(Duration::from_secs(5), gates.recv())
        .await
        .expect("scheduled request")
        .unwrap();
    let session = loop {
        let rows = schedules(Operation::List).await.unwrap();
        let run = rows[0].last.as_ref().unwrap();
        assert_eq!(run.outcome, Outcome::Running);
        if let Some(session) = &run.session {
            break session.clone();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    let app = oven_client::open(root, Some(&session), false)
        .await
        .unwrap();
    let _events = app.subscribe();
    restricted(&app);
    assert!(app.state().pending_request.is_none());
    release.send(()).unwrap();
    app.watch_state()
        .wait_for(|s| s.levels.phase.is_idle())
        .await
        .unwrap();
    provider.join().unwrap();
    app.shutdown().await;
    loop {
        let rows = schedules(Operation::List).await.unwrap();
        if !rows[0].running() {
            assert_eq!(rows[0].last.as_ref().unwrap().outcome, Outcome::Completed);
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(schedules(Operation::Delete(id)).await.unwrap().is_empty());
    viewer.shutdown().await;
    assert_eq!(project.decision().unwrap(), Some(Environment::ReadOnly));
}

async fn reopen_changed_project(root: &std::path::Path) {
    use oven_app::{
        PermissionProfile,
        trust::{Environment, Project},
    };
    use oven_proto::{Code, Report};
    use tokio::io::AsyncReadExt;

    // Hold discovery open. Releasing the old writer must not depend on the
    // provider answering (or on the five-second discovery timeout).
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    std::fs::write(
        root.join(".oven/config.toml"),
        format!("active='fixture'\n[providers.fixture]\nmodel='test'\napi_key='fixture'\nbase_url='http://{address}'\n"),
    )
    .unwrap();
    let open = |id, choice| {
        oven_client::open_paged_interactive(
            root,
            Some(id),
            None,
            tokio::sync::watch::channel(640).1,
            choice,
        )
    };
    let project = Project::open(root).unwrap();
    project.remember(Environment::Sandbox).unwrap();
    let owner = open("old-12", Environment::Sandbox).await.unwrap();
    let (mut catalog, _) = listener.accept().await.unwrap();
    let mut method = [0u8; 4];
    catalog.read_exact(&mut method).await.unwrap();
    assert_eq!(&method, b"GET ");
    let viewer = open("old-12", Environment::Sandbox).await.unwrap();
    let _events = viewer.subscribe();
    assert!(viewer.is_read_only());
    project.forget().unwrap();
    project.remember(Environment::Sandbox).unwrap();
    owner.shutdown().await;
    viewer
        .watch_state()
        .wait_for(|s| !s.levels.session.read_only)
        .await
        .unwrap();
    let Err(error) = open("old-12", Environment::Sandbox).await else {
        panic!("regranting the same choice must not join the revoked session");
    };
    assert_eq!(
        error.downcast_ref::<Report>().unwrap().code(),
        Code::SessionLocked
    );
    project.remember(Environment::ReadOnly).unwrap();
    viewer.shutdown().await;
    let fresh = tokio::time::timeout(
        Duration::from_secs(3),
        open("old-12", Environment::ReadOnly),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(!fresh.is_read_only());
    assert_eq!(
        fresh.state().levels.permissions.settings.profile,
        PermissionProfile::ReadOnly
    );
    assert_eq!(fresh.state().history.len(), 2);
    fresh.shutdown().await;
}

async fn temporary_project_access(root: &std::path::Path) {
    use oven_app::{
        AppBuilder, PermissionProfile,
        trust::{Environment, Project},
    };
    use oven_proto::{Code, Report};

    let project = Project::open(root).unwrap();
    let open = |choice| oven_client::open_interactive(root, Some("old-13"), false, choice);
    let store = root.join(".oven/project-trust-v1");
    let backup = root.join("held-trust");
    std::fs::rename(&store, &backup).unwrap();
    std::fs::write(&store, "not a directory").unwrap();
    assert!(Project::open(root).is_err());
    let temporary = open(Environment::ReadOnly).await.unwrap();
    assert_eq!(
        temporary.state().levels.permissions.settings.profile,
        PermissionProfile::ReadOnly
    );
    let subdir = root.join("temporary");
    std::fs::create_dir(&subdir).unwrap();
    let local = AppBuilder::interactive(&subdir, Environment::ReadOnly)
        .open_interactive()
        .await
        .unwrap();
    assert!(local.project_current());
    std::fs::remove_file(&store).unwrap();
    std::fs::rename(&backup, &store).unwrap();
    assert!(local.project_current());
    std::fs::rename(&subdir, root.join("moved")).unwrap();
    std::fs::create_dir(&subdir).unwrap();
    assert!(!local.project_current());
    local.shutdown().await;
    project.forget().unwrap();
    let Err(error) = open(Environment::Sandbox).await else {
        panic!("a temporary read-only runtime cannot adopt a restored choice");
    };
    assert_eq!(
        error.downcast_ref::<Report>().unwrap().code(),
        Code::SessionLocked
    );
    project.remember(Environment::Sandbox).unwrap();
    temporary.shutdown().await;
    let restored = open(Environment::Sandbox).await.unwrap();
    assert!(!restored.is_read_only());
    assert_eq!(
        restored.state().levels.permissions.settings.profile,
        PermissionProfile::Workspace
    );
    restored.shutdown().await;
}

async fn management_rechecks_idle() {
    use oven_client::wire::{connect, read, send};
    use oven_proto::local::{
        Open, VERSION,
        management::{self, Command, Reply},
    };
    let mut io = connect().await.unwrap();
    assert_eq!(read::<_, u32>(&mut io).await.unwrap(), VERSION);
    send(
        &mut io,
        &Open::Manage {
            version: management::VERSION,
        },
    )
    .await
    .unwrap();
    let Reply::Status {
        activity,
        stop_if_idle,
        ..
    } = read(&mut io).await.unwrap()
    else {
        panic!("expected status");
    };
    assert!(stop_if_idle && activity.idle(), "{activity:?}");
    let pending = oven_client::DesktopConnection::connect().await.unwrap();
    send(&mut io, &Command::StopIfIdle).await.unwrap();
    assert_eq!(read::<_, Reply>(&mut io).await.unwrap(), Reply::Busy);
    drop(pending);
}

#[cfg(unix)]
async fn legacy_startup(listener: &tokio::net::UnixListener) {
    use oven_client::{DesktopConnection, ProtocolMismatch};
    use oven_proto::local::{Open, VERSION};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    for version in [1, 2, 3, 4, VERSION + 1] {
        let server = async {
            let (mut io, _) = listener.accept().await.unwrap();
            wire::send(&mut io, &version).await.unwrap();
            if (2..=4).contains(&version) {
                assert!(matches!(wire::read(&mut io).await.unwrap(), Open::Stop));
                match version {
                    2 => return, // Early v2 services closed on unknown requests.
                    3 => {
                        io.write_all(&[0]).await.unwrap();
                        return;
                    }
                    4 => wire::send(&mut io, &Err::<(), _>("busy")).await.unwrap(),
                    _ => unreachable!(),
                }
            }
            assert_eq!(io.read(&mut [0]).await.unwrap(), 0);
        };
        let ((), result) = tokio::join!(server, DesktopConnection::connect());
        let Err(error) = result else {
            panic!("incompatible owner was accepted");
        };
        let error = error.downcast_ref::<ProtocolMismatch>().unwrap();
        assert_eq!(
            (error.found, error.expected, error.busy),
            (version, VERSION, version == 4)
        );
    }

    // Two launchers, one confirmed handoff, two fresh session greetings.
    let owner = wire::lock("server.lock").unwrap();
    let server = async move {
        let (mut io, _) = listener.accept().await.unwrap();
        wire::send(&mut io, &4u32).await.unwrap();
        assert!(matches!(wire::read(&mut io).await.unwrap(), Open::Stop));
        assert!(wire::lock("launch.lock").is_err());
        wire::send(&mut io, &Ok::<(), String>(())).await.unwrap();
        drop(io);
        drop(owner);
        for _ in 0..2 {
            let (mut io, _) = listener.accept().await.unwrap();
            wire::send(&mut io, &VERSION).await.unwrap();
        }
    };
    let ((), first, second) = tokio::join!(
        server,
        DesktopConnection::connect(),
        DesktopConnection::connect()
    );
    assert!(first.is_ok() && second.is_ok());
}

#[cfg(unix)]
async fn legacy_management(listener: &tokio::net::UnixListener) {
    use oven_client::wire::{read, send};
    use oven_proto::local::Open;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let old = async || {
        let (mut io, _) = listener.accept().await.unwrap();
        send(&mut io, &5u32).await.unwrap();
        assert!(matches!(
            read(&mut io).await.unwrap(),
            Open::Manage { version: 1 }
        ));
    };
    let ((), status) = tokio::join!(old(), oven_client::server_status());
    let status = status.unwrap();
    assert_eq!(status.protocol, 5);
    assert!(status.activity.is_none());

    // A v5 fallback must check the greeting again in case the owner changed.
    for version in [5u32, 4] {
        let ((), result) = tokio::join!(
            async {
                old().await;
                let (mut io, _) = listener.accept().await.unwrap();
                send(&mut io, &version).await.unwrap();
                if version == 5 {
                    assert!(matches!(read(&mut io).await.unwrap(), Open::Stop));
                    send(&mut io, &Ok::<_, String>(())).await.unwrap();
                }
                assert_eq!(io.read(&mut [0]).await.unwrap(), 0);
            },
            oven_client::stop_server()
        );
        assert_eq!(result.is_ok(), version == 5);
    }
    let ((), result) = tokio::join!(
        async {
            let (mut io, _) = listener.accept().await.unwrap();
            send(&mut io, &5u32).await.unwrap();
            assert!(matches!(read(&mut io).await.unwrap(), Open::Manage { .. }));
            io.write_all(&[0]).await.unwrap();
        },
        oven_client::stop_server()
    );
    assert!(result.is_err());
}
