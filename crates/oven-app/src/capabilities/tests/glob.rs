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

#[cfg(not(target_os = "windows"))]
#[tokio::test]
async fn recursive_match() {
    let tmp = tmp_dir();
    let root = tmp.path();
    write(root, "src/lib.rs", "x");
    write(root, "src/main.rs", "x");
    write(root, "README.md", "x");
    let glob = GlobTool::new(root);
    let ToolOutcome { output: out, .. } = glob
        .run(&json!({"pattern": "**/*.rs"}), &test_context())
        .await
        .unwrap();
    assert!(out.contains("src/lib.rs"), "{out}");
    assert!(out.contains("src/main.rs"), "{out}");
    assert!(!out.contains("README.md"), "{out}");
}

#[tokio::test]
async fn respects_gitignore() {
    let tmp = tmp_dir();
    let root = tmp.path();
    write(root, "keep.txt", "x");
    write(root, ".gitignore", "skip.txt\n");
    write(root, "skip.txt", "x");
    write(root, ".github/keep.txt", "x");
    let glob = GlobTool::new(root);
    let ToolOutcome { output: out, .. } = glob
        .run(&json!({"pattern": "**/*.txt"}), &test_context())
        .await
        .unwrap();
    assert!(out.contains("keep.txt"), "{out}");
    #[cfg(windows)]
    assert!(out.contains(r".github\keep.txt"), "{out}");
    #[cfg(not(windows))]
    assert!(out.contains(".github/keep.txt"), "{out}");
    assert!(!out.contains("skip.txt"), "{out}");
}

#[tokio::test]
async fn skips_dot_dirs_without_gitignore() {
    let tmp = tmp_dir();
    let root = tmp.path();
    write(root, "keep.txt", "x");
    write(root, ".hidden/x.txt", "x");
    let glob = GlobTool::new(root);
    let ToolOutcome { output: out, .. } = glob
        .run(&json!({"pattern": "**/*.txt"}), &test_context())
        .await
        .unwrap();
    assert!(out.contains("keep.txt"), "{out}");
    assert!(!out.contains(".hidden"), "{out}");
}

#[tokio::test]
async fn limits_results() {
    let tmp = tmp_dir();
    let root = tmp.path();
    for i in 0..5 {
        write(root, &format!("f{i}.txt"), "x");
    }
    let glob = GlobTool::new(root);
    let ToolOutcome { output: out, .. } = glob
        .run(&json!({"pattern": "**/*.txt", "limit": 2}), &test_context())
        .await
        .unwrap();
    assert!(out.contains("truncated at 2"), "{out}");
    assert_eq!(out.lines().count(), 3);
}

#[tokio::test]
async fn invalid_pattern_errors() {
    let tmp = tmp_dir();
    let glob = GlobTool::new(tmp.path());
    let err = glob
        .run(&json!({"pattern": "["}), &test_context())
        .await
        .unwrap_err();
    assert!(err.message.contains("invalid pattern"), "{}", err.message);
}

#[tokio::test]
async fn rejects_path_escape() {
    let tmp = tmp_dir();
    let glob = GlobTool::new(tmp.path());
    let err = glob
        .run(
            &json!({"pattern": "*.rs", "path": "../etc"}),
            &test_context(),
        )
        .await
        .unwrap_err();
    assert!(err.message.contains("escapes root"), "{}", err.message);
}
