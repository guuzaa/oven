use super::*;

#[tokio::test]
async fn tools_reject_path_escape() {
    let tmp = tmp_dir();
    let read = FileReadTool::new(tmp.path());
    read.assert_error(&json!({"path": "../etc/passwd"}), "escapes root")
        .await;
}

#[tokio::test]
async fn reads_line_range() {
    let tmp = with_files(&[("r.txt", "l1\nl2\nl3\nl4\n")]);
    let read = FileReadTool::new(tmp.path());
    let out = read
        .output(&json!({"path": "r.txt", "offset": 2, "limit": 2}))
        .await;
    assert_eq!(out, "file: r.txt\nlines: 2-3\n\n2:l2\n3:l3\n");
}

#[tokio::test]
async fn offset_beyond_end_returns_empty() {
    let tmp = with_files(&[("r.txt", "l1\nl2\n")]);
    let read = FileReadTool::new(tmp.path());
    let out = read
        .output(&json!({"path": "r.txt", "offset": 99, "limit": 5}))
        .await;
    assert_eq!(out, "file: r.txt\nlines: empty\n");
}

#[tokio::test]
async fn full_read_is_unchanged() {
    let tmp = with_files(&[("r.txt", "one\ntwo")]);
    let read = FileReadTool::new(tmp.path());
    let out = read.output(&json!({"path": "r.txt"})).await;
    assert_eq!(out, "file: r.txt\nlines: 1-2\n\n1:one\n2:two");
}

#[tokio::test]
async fn offset_without_limit_reads_to_end() {
    let tmp = with_files(&[("r.txt", "l1\nl2\nl3\nl4\n")]);
    let read = FileReadTool::new(tmp.path());
    let out = read.output(&json!({"path": "r.txt", "offset": 2})).await;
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
