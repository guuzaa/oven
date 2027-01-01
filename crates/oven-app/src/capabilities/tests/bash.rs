use super::*;
use crate::test_support::{READ_MARKER, sleep_command};

#[tokio::test]
async fn bash_runs_command_and_captures_output() {
    let tmp = tmp_dir();
    let bash = BashTool::new(tmp.path());
    let out = bash.output(&json!({"command": "echo hi"})).await;
    assert!(out.contains("hi"), "{out}");
}

#[tokio::test]
async fn bash_reports_nonzero_exit() {
    let tmp = tmp_dir();
    let bash = BashTool::new(tmp.path());
    let out = bash.output(&json!({"command": "exit 7"})).await;
    assert!(out.contains("[exit code: 7]"), "{out}");
}

#[tokio::test]
async fn bash_times_out() {
    let tmp = tmp_dir();
    let bash = BashTool::new(tmp.path()).with_timeout(Duration::from_millis(100));
    bash.assert_error(&json!({"command": sleep_command(5)}), "timed out")
        .await;
}

#[tokio::test]
async fn bash_timeout_secs_argument_overrides_default() {
    let tmp = tmp_dir();
    let bash = BashTool::new(tmp.path());
    bash.assert_error(
        &json!({"command": sleep_command(5), "timeout_secs": 1}),
        "timed out",
    )
    .await;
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
    let input = json!({ "command": "ls -la", "activity_title": "Inspect project files" });
    assert_eq!(
        bash.schema()["properties"]["activity_title"]["type"],
        "string"
    );
    assert_eq!(
        bash.view(&input).activity_title(),
        Some("Inspect project files")
    );
    assert_eq!(bash.request_view(&input).activity_title, None);

    assert_eq!(bash.view(&input).summary, "Ran ls -la");
    assert_eq!(bash.request_view(&input).summary, "run ls -la");
}

#[tokio::test]
async fn bash_rejects_invalid_timeout_secs() {
    let tmp = tmp_dir();
    let bash = BashTool::new(tmp.path());
    for value in [json!(0), json!(-1), json!("60"), json!(100_000)] {
        let err = bash
            .run_err(&json!({"command": "echo hi", "timeout_secs": value}))
            .await;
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
    let root = tmp.path();
    std::fs::write(root.join("marker.txt"), "found").unwrap();
    let bash = BashTool::new(root);
    let out = bash.output(&json!({"command": READ_MARKER})).await;
    assert_eq!(out.trim(), "found");
}

#[tokio::test]
async fn bash_cancel_aborts_and_returns_cancelled() {
    let tmp = tmp_dir();
    let bash = BashTool::new(tmp.path());
    let turn = test_context();
    let cancel = turn.cancellation.clone();

    let handle = tokio::spawn(async move {
        bash.run(&json!({"command": sleep_command(60)}), &turn)
            .await
    });

    tokio::time::sleep(Duration::from_millis(50)).await;
    cancel.cancel();

    let result = tokio::time::timeout(Duration::from_secs(2), handle)
        .await
        .expect("cancel should resolve promptly")
        .expect("tool task alive");
    let err = result.expect_err("expected cancellation error");
    assert!(err.is_cancelled());
}
