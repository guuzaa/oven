use super::*;

use serde_json::json;

fn tmp_dir() -> tempdir::TempDir {
    tempdir::TempDir::new("oven-test").unwrap()
}

#[tokio::test]
async fn tools_reject_path_escape() {
    let tmp = tmp_dir();
    let read = FileReadTool::new(tmp.path());
    let err = read
        .run(&json!({"path": "../etc/passwd"}), &test_context())
        .await
        .unwrap_err();
    assert!(err.message.contains("escapes root"));
}

#[tokio::test]
async fn reads_line_range() {
    let tmp = tmp_dir();
    let path = tmp.path().join("r.txt");
    std::fs::write(&path, "l1\nl2\nl3\nl4\n").unwrap();
    let read = FileReadTool::new(tmp.path());
    let ToolOutcome { output: out, .. } = read
        .run(
            &json!({"path": "r.txt", "offset": 2, "limit": 2}),
            &test_context(),
        )
        .await
        .unwrap();
    assert_eq!(out, "file: r.txt\nlines: 2-3\n\n2:l2\n3:l3\n");
}

#[tokio::test]
async fn offset_beyond_end_returns_empty() {
    let tmp = tmp_dir();
    let path = tmp.path().join("r.txt");
    std::fs::write(&path, "l1\nl2\n").unwrap();
    let read = FileReadTool::new(tmp.path());
    let ToolOutcome { output: out, .. } = read
        .run(
            &json!({"path": "r.txt", "offset": 99, "limit": 5}),
            &test_context(),
        )
        .await
        .unwrap();
    assert_eq!(out, "file: r.txt\nlines: empty\n");
}

#[tokio::test]
async fn full_read_is_unchanged() {
    let tmp = tmp_dir();
    let path = tmp.path().join("r.txt");
    std::fs::write(&path, "one\ntwo").unwrap();
    let read = FileReadTool::new(tmp.path());
    let ToolOutcome { output: out, .. } = read
        .run(&json!({"path": "r.txt"}), &test_context())
        .await
        .unwrap();
    assert_eq!(out, "file: r.txt\nlines: 1-2\n\n1:one\n2:two");
}

#[tokio::test]
async fn offset_without_limit_reads_to_end() {
    let tmp = tmp_dir();
    let path = tmp.path().join("r.txt");
    std::fs::write(&path, "l1\nl2\nl3\nl4\n").unwrap();
    let read = FileReadTool::new(tmp.path());
    let ToolOutcome { output: out, .. } = read
        .run(&json!({"path": "r.txt", "offset": 2}), &test_context())
        .await
        .unwrap();
    assert_eq!(out, "file: r.txt\nlines: 2-4\n\n2:l2\n3:l3\n4:l4\n");
}

#[tokio::test]
async fn large_read_reports_truncation_and_can_resume_after_a_long_line() {
    let tmp = tmp_dir();
    let text = format!("{}界\nlast", "a".repeat(65535));
    std::fs::write(tmp.path().join("large"), text).unwrap();
    let read = FileReadTool::new(tmp.path());
    let ctx = test_context();
    let result = read.run(&json!({"path":"large"}), &ctx).await.unwrap();
    assert!(
        result
            .output
            .ends_with("[truncated at 64 KiB; use offset and limit for a smaller range]")
    );
    let next = read
        .run(&json!({"path":"large","offset":2}), &ctx)
        .await
        .unwrap();
    assert_eq!(next.output, "file: large\nlines: 2-2\n\n2:last");
}
