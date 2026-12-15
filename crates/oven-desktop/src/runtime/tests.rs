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
    isolated("runtime::tests::conversation", conversation::run());
}

mod conversation;
mod plugins;
mod recovery;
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
