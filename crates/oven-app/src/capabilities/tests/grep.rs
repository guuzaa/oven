use super::*;

#[tokio::test]
async fn finds_matching_lines() {
    let tmp = with_files(&[("a.rs", "fn foo() {}\nfn bar() {}\n")]);
    let grep = GrepTool::new(tmp.path());
    let out = grep.output(&json!({"pattern": "foo"})).await;
    assert_eq!(out, "a.rs:1:fn foo() {}");
}

#[tokio::test]
async fn case_insensitive_flag() {
    let tmp = with_files(&[("a.txt", "Hello\nworld\n")]);
    let grep = GrepTool::new(tmp.path());
    let out = grep
        .output(&json!({"pattern": "hello", "case_insensitive": true}))
        .await;
    assert_eq!(out, "a.txt:1:Hello");
    let out = grep.output(&json!({"pattern": "hello"})).await;
    assert_eq!(out, "(no matches)");
}

#[tokio::test]
async fn include_filters_files() {
    let tmp = with_files(&[("a.rs", "needle\n"), ("a.txt", "needle\n")]);
    let grep = GrepTool::new(tmp.path());
    let out = grep
        .output(&json!({"pattern": "needle", "include": "*.rs"}))
        .await;
    assert_eq!(out, "a.rs:1:needle");
}

#[tokio::test]
async fn skips_binary_and_gitignored() {
    let tmp = tmp_dir();
    let root = tmp.path();
    write_fixture(root, ".gitignore", "ignored.txt\n");
    write_fixture(root, "ignored.txt", "needle\n");
    std::fs::write(root.join("bin.dat"), b"needle\x00\xff").unwrap();
    write_fixture(root, "real.txt", "needle\n");
    write_fixture(root, ".github/ci.yml", "needle\n");
    let grep = GrepTool::new(root);
    let out = grep.output(&json!({"pattern": "needle"})).await;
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
    let tmp = with_files(&[("real.txt", "needle\n"), (".hidden/x.txt", "needle\n")]);
    let grep = GrepTool::new(tmp.path());
    let out = grep.output(&json!({"pattern": "needle"})).await;
    assert_eq!(out, "real.txt:1:needle");
}

#[tokio::test]
async fn invalid_regex_errors() {
    let tmp = tmp_dir();
    let grep = GrepTool::new(tmp.path());
    grep.assert_error(&json!({"pattern": "("}), "invalid regex")
        .await;
}

#[tokio::test]
async fn missing_path_reports_not_found() {
    let tmp = tmp_dir();
    let grep = GrepTool::new(tmp.path());
    grep.assert_error(&json!({"pattern": "x", "path": "missing"}), "not found")
        .await;
}

#[tokio::test]
async fn rejects_path_escape() {
    let tmp = tmp_dir();
    let grep = GrepTool::new(tmp.path());
    grep.assert_error(&json!({"pattern": "x", "path": "../etc"}), "escapes root")
        .await;
}
