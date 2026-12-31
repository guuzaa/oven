use super::*;
use crate::FileReadTool;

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

#[cfg(windows)]
#[test]
fn view_simplifies_only_the_path_argument() {
    let input = json!({"path": r"\\?\UNC\server\share\notes.md", "content": r"\\?\C:\literal"});
    let view = FileWriteTool::view_input(&input);
    assert_eq!(view.summary, r"Wrote \\server\share\notes.md");
    assert_eq!(view.detail.as_deref(), Some(r"+ \\?\C:\literal"));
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
    let root = tmp.path().canonicalize().unwrap();
    let write = FileWriteTool::new(&root);
    let out = write
        .output(&json!({"path": "hello.txt", "content": "line one\nline two"}))
        .await;
    assert!(out.contains("wrote"));
    assert!(out.ends_with("hello.txt"));
    assert!(!out.contains(r"\\?\"));
    let read = FileReadTool::new(root);
    let ToolOutcome {
        output: content, ..
    } = read.run_ok(&json!({"path": "hello.txt"})).await;
    assert_eq!(
        content,
        "file: hello.txt\nlines: 1-2\n\n1:line one\n2:line two"
    );
}
