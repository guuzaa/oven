use super::*;

#[cfg(not(target_os = "windows"))]
#[tokio::test]
async fn recursive_match() {
    let tmp = with_files(&[
        ("src/lib.rs", "x"),
        ("src/main.rs", "x"),
        ("README.md", "x"),
    ]);
    let glob = GlobTool::new(tmp.path());
    let out = glob.output(&json!({"pattern": "**/*.rs"})).await;
    assert!(out.contains("src/lib.rs"), "{out}");
    assert!(out.contains("src/main.rs"), "{out}");
    assert!(!out.contains("README.md"), "{out}");
}

#[tokio::test]
async fn respects_gitignore() {
    let tmp = with_files(&[
        ("keep.txt", "x"),
        (".gitignore", "skip.txt\n"),
        ("skip.txt", "x"),
        (".github/keep.txt", "x"),
    ]);
    let glob = GlobTool::new(tmp.path());
    let out = glob.output(&json!({"pattern": "**/*.txt"})).await;
    assert!(out.contains("keep.txt"), "{out}");
    #[cfg(windows)]
    assert!(out.contains(r".github\keep.txt"), "{out}");
    #[cfg(not(windows))]
    assert!(out.contains(".github/keep.txt"), "{out}");
    assert!(!out.contains("skip.txt"), "{out}");
}

#[tokio::test]
async fn skips_dot_dirs_without_gitignore() {
    let tmp = with_files(&[("keep.txt", "x"), (".hidden/x.txt", "x")]);
    let glob = GlobTool::new(tmp.path());
    let out = glob.output(&json!({"pattern": "**/*.txt"})).await;
    assert!(out.contains("keep.txt"), "{out}");
    assert!(!out.contains(".hidden"), "{out}");
}

#[tokio::test]
async fn limits_results() {
    let tmp = tmp_dir();
    let root = tmp.path();
    for i in 0..5 {
        write_fixture(root, &format!("f{i}.txt"), "x");
    }
    let glob = GlobTool::new(root);
    let out = glob
        .output(&json!({"pattern": "**/*.txt", "limit": 2}))
        .await;
    assert!(out.contains("truncated at 2"), "{out}");
    assert_eq!(out.lines().count(), 3);
}

#[tokio::test]
async fn invalid_pattern_errors() {
    let tmp = tmp_dir();
    let glob = GlobTool::new(tmp.path());
    glob.assert_error(&json!({"pattern": "["}), "invalid pattern")
        .await;
}

#[tokio::test]
async fn rejects_path_escape() {
    let tmp = tmp_dir();
    let glob = GlobTool::new(tmp.path());
    glob.assert_error(
        &json!({"pattern": "*.rs", "path": "../etc"}),
        "escapes root",
    )
    .await;
}
