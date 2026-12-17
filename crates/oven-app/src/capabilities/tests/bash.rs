use super::*;
use serde_json::json;
use std::path::PathBuf;

fn tmp_dir() -> tempdir::TempDir {
    tempdir::TempDir::new("oven-test").unwrap()
}

fn sleep_command(seconds: u64) -> String {
    #[cfg(windows)]
    {
        format!("Start-Sleep -Seconds {seconds}")
    }
    #[cfg(not(windows))]
    {
        format!("sleep {seconds}")
    }
}

fn read_marker_command() -> &'static str {
    #[cfg(windows)]
    {
        "Get-Content -Raw marker.txt"
    }
    #[cfg(not(windows))]
    {
        "cat marker.txt"
    }
}

#[tokio::test]
async fn bash_runs_command_and_captures_output() {
    let tmp = tmp_dir();
    let bash = BashTool::new(tmp.path());
    let ToolOutcome { output: out, .. } = bash
        .run(&json!({"command": "echo hi"}), &test_context())
        .await
        .unwrap();
    assert!(out.contains("hi"), "{out}");
}

#[tokio::test]
async fn bash_reports_nonzero_exit() {
    let tmp = tmp_dir();
    let bash = BashTool::new(tmp.path());
    let ToolOutcome { output: out, .. } = bash
        .run(&json!({"command": "exit 7"}), &test_context())
        .await
        .unwrap();
    assert!(out.contains("[exit code: 7]"), "{out}");
}

#[tokio::test]
async fn bash_times_out() {
    let tmp = tmp_dir();
    let bash = BashTool::new(tmp.path()).with_timeout(Duration::from_millis(100));
    let err = bash
        .run(&json!({"command": sleep_command(5)}), &test_context())
        .await
        .unwrap_err();
    assert!(err.message.contains("timed out"), "{}", err.message);
}

#[tokio::test]
async fn bash_timeout_secs_argument_overrides_default() {
    let tmp = tmp_dir();
    let bash = BashTool::new(tmp.path());
    let err = bash
        .run(
            &json!({"command": sleep_command(5), "timeout_secs": 1}),
            &test_context(),
        )
        .await
        .unwrap_err();
    assert!(err.message.contains("timed out"), "{}", err.message);
}

#[tokio::test]
async fn bash_timeout_defaults_to_300_seconds() {
    for (args, expected) in [
        (json!({"command":"echo ok"}), 300000),
        (json!({"command":"echo ok","timeout_secs":42}), 42000),
    ] {
        oven_js::tools::Tool {
            profile: &Default::default(),
            name: "bash",
            source: "bash",
            render: false,
        }
        .execute(
            &args,
            &json!({}),
            &Default::default(),
            |op, input| async move {
                assert_eq!(op, "process.run");
                assert_eq!(input["timeout_ms"], expected);
                Ok(json!({"stdout":"","stderr":"","code":0}))
            },
        )
        .await
        .unwrap();
    }
}

#[test]
fn a_command_asked_for_reads_in_the_future_tense() {
    let tmp = tmp_dir();
    let bash = BashTool::new(tmp.path());
    let input = json!({ "command": "ls -la" });

    assert_eq!(bash.view(&input).summary, "Ran ls -la");
    assert_eq!(bash.request_view(&input).summary, "run ls -la");
}

#[tokio::test]
async fn bash_rejects_invalid_timeout_secs() {
    let tmp = tmp_dir();
    let bash = BashTool::new(tmp.path());
    for value in [json!(0), json!(-1), json!("60"), json!(100_000)] {
        let err = bash
            .run(
                &json!({"command": "echo hi", "timeout_secs": value}),
                &test_context(),
            )
            .await
            .unwrap_err();
        assert!(
            err.message.contains("timeout_secs"),
            "unexpected error for {value}: {}",
            err.message
        );
    }
}

#[tokio::test]
async fn bash_runs_in_workspace_root() {
    let tmp = tmp_dir();
    let root: PathBuf = tmp.path().to_path_buf();
    std::fs::write(root.join("marker.txt"), "found").unwrap();
    let bash = BashTool::new(&root);
    let ToolOutcome { output: out, .. } = bash
        .run(&json!({"command": read_marker_command()}), &test_context())
        .await
        .unwrap();
    assert_eq!(out.trim(), "found");
}

#[tokio::test]
async fn bash_cancel_aborts_and_returns_cancelled() {
    let tmp = tmp_dir();
    let bash = BashTool::new(tmp.path());
    let turn = test_context();
    let cancel = turn.cancellation.clone();
    let (tx, rx) = tokio::sync::oneshot::channel();

    let handle = tokio::spawn(async move {
        let result = bash
            .run(&json!({"command": sleep_command(60)}), &turn)
            .await;
        let _ = tx.send(result);
    });

    tokio::time::sleep(Duration::from_millis(50)).await;
    cancel.cancel();

    let result = tokio::time::timeout(Duration::from_secs(2), rx)
        .await
        .expect("cancel should resolve promptly")
        .expect("tool task alive");
    let err = result.expect_err("expected cancellation error");
    assert!(err.is_cancelled());
    handle.await.unwrap();
}
