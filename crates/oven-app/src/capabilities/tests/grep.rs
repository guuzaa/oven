use super::*;

use serde_json::json;

fn tmp_dir() -> tempdir::TempDir {
    tempdir::TempDir::new("oven-test").unwrap()
}

fn write(root: &std::path::Path, rel: &str, content: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

#[tokio::test]
async fn finds_matching_lines() {
    let tmp = tmp_dir();
    let root = tmp.path();
    write(root, "a.rs", "fn foo() {}\nfn bar() {}\n");
    let grep = GrepTool::new(root);
    let ToolOutcome { output: out, .. } = grep
        .run(&json!({"pattern": "foo"}), &test_context())
        .await
        .unwrap();
    assert_eq!(out, "a.rs:1:fn foo() {}");
}

#[tokio::test]
async fn case_insensitive_flag() {
    let tmp = tmp_dir();
    let root = tmp.path();
    write(root, "a.txt", "Hello\nworld\n");
    let grep = GrepTool::new(root);
    let ToolOutcome { output: out, .. } = grep
        .run(
            &json!({"pattern": "hello", "case_insensitive": true}),
            &test_context(),
        )
        .await
        .unwrap();
    assert_eq!(out, "a.txt:1:Hello");
    let ToolOutcome { output: out, .. } = grep
        .run(&json!({"pattern": "hello"}), &test_context())
        .await
        .unwrap();
    assert_eq!(out, "(no matches)");
}

#[tokio::test]
async fn include_filters_files() {
    let tmp = tmp_dir();
    let root = tmp.path();
    write(root, "a.rs", "needle\n");
    write(root, "a.txt", "needle\n");
    let grep = GrepTool::new(root);
    let ToolOutcome { output: out, .. } = grep
        .run(
            &json!({"pattern": "needle", "include": "*.rs"}),
            &test_context(),
        )
        .await
        .unwrap();
    assert_eq!(out, "a.rs:1:needle");
}

#[tokio::test]
async fn skips_binary_and_gitignored() {
    let tmp = tmp_dir();
    let root = tmp.path();
    write(root, ".gitignore", "ignored.txt\n");
    write(root, "ignored.txt", "needle\n");
    std::fs::write(root.join("bin.dat"), b"needle\x00\xff").unwrap();
    write(root, "real.txt", "needle\n");
    write(root, ".github/ci.yml", "needle\n");
    let grep = GrepTool::new(root);
    let ToolOutcome { output: out, .. } = grep
        .run(&json!({"pattern": "needle"}), &test_context())
        .await
        .unwrap();
    let lines: Vec<_> = out.lines().collect();
    assert!(lines.contains(&"real.txt:1:needle"), "{out}");
    #[cfg(windows)]
    assert!(lines.contains(&r".github\ci.yml:1:needle"), "{out}");
    #[cfg(not(windows))]
    assert!(lines.contains(&".github/ci.yml:1:needle"), "{out}");
    assert!(!out.contains("ignored.txt"), "{out}");
    assert_eq!(lines.len(), 2, "{out}");
}

#[tokio::test]
async fn skips_dot_dirs_without_gitignore() {
    let tmp = tmp_dir();
    let root = tmp.path();
    write(root, "real.txt", "needle\n");
    write(root, ".hidden/x.txt", "needle\n");
    let grep = GrepTool::new(root);
    let ToolOutcome { output: out, .. } = grep
        .run(&json!({"pattern": "needle"}), &test_context())
        .await
        .unwrap();
    assert_eq!(out, "real.txt:1:needle");
}

#[tokio::test]
async fn invalid_regex_errors() {
    let tmp = tmp_dir();
    let grep = GrepTool::new(tmp.path());
    let err = grep
        .run(&json!({"pattern": "("}), &test_context())
        .await
        .unwrap_err();
    assert!(err.message.contains("invalid regex"), "{}", err.message);
}

#[tokio::test]
async fn missing_path_reports_not_found() {
    let tmp = tmp_dir();
    let grep = GrepTool::new(tmp.path());
    let err = grep
        .run(&json!({"pattern": "x", "path": "missing"}), &test_context())
        .await
        .unwrap_err();
    assert!(err.message.contains("not found"), "{}", err.message);
}

#[tokio::test]
async fn rejects_path_escape() {
    let tmp = tmp_dir();
    let grep = GrepTool::new(tmp.path());
    let err = grep
        .run(&json!({"pattern": "x", "path": "../etc"}), &test_context())
        .await
        .unwrap_err();
    assert!(err.message.contains("escapes root"), "{}", err.message);
}
