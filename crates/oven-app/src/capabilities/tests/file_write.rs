use super::*;
use crate::FileReadTool;

use serde_json::json;

fn tmp_dir() -> tempdir::TempDir {
    tempdir::TempDir::new("oven-test").unwrap()
}

#[test]
fn view_shows_content_as_diff() {
    let view = FileWriteTool::view_input(&json!({
        "path": "hello.txt",
        "content": "line one\nline two",
    }));
    assert!(view.collapse);
    assert_eq!(view.summary, format!("{} hello.txt", FileWriteTool::VERB));
    assert_eq!(view.detail.as_deref(), Some("+ line one\n+ line two"));
}

#[test]
fn view_falls_back_to_the_verb() {
    let path_only = FileWriteTool::view_input(&json!({ "path": "hello.txt" }));
    assert_eq!(
        path_only.summary,
        format!("{} hello.txt", FileWriteTool::VERB)
    );
    assert_eq!(path_only.detail, None);

    let no_args = FileWriteTool::view_input(&json!({}));
    assert_eq!(no_args.summary, FileWriteTool::VERB);
    assert_eq!(no_args.detail, None);
    assert_eq!(
        FileWriteTool::view_input(&json!({ "path": "hello.txt", "content": 7 })).detail,
        None
    );
}

#[tokio::test]
async fn file_write_then_read() {
    let tmp = tmp_dir();
    let root = tmp.path();
    let write = FileWriteTool::new(root);
    let ToolOutcome { output: out, .. } = write
        .run(
            &json!({"path": "hello.txt", "content": "line one\nline two"}),
            &test_context(),
        )
        .await
        .unwrap();
    assert!(out.contains("wrote"));
    let read = FileReadTool::new(root);
    let ToolOutcome {
        output: content, ..
    } = read
        .run(&json!({"path": "hello.txt"}), &test_context())
        .await
        .unwrap();
    assert_eq!(
        content,
        "file: hello.txt\nlines: 1-2\n\n1:line one\n2:line two"
    );
}
