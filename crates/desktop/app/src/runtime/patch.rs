//! Snapshot tracked changes on demand, independent of the session's tool history.
use crate::i18n::{Key, error::Localized};
use std::{path::Path, time::Duration};

/// A detached HEAD or a non-repository has no branch badge.
pub async fn branch(root: &Path) -> Option<String> {
    let mut git = tokio::process::Command::new("git");
    #[cfg(windows)]
    git.creation_flags(0x08000000);
    let output = tokio::time::timeout(
        Duration::from_secs(2),
        git.current_dir(root)
            .kill_on_drop(true)
            .args(["symbolic-ref", "--quiet", "--short", "HEAD"])
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

// Query repository state only after a failed diff. Git's stderr is localized.
async fn failure_key(root: &Path) -> Key {
    async fn status(root: &Path, args: &[&str]) -> Option<i32> {
        let mut git = tokio::process::Command::new("git");
        #[cfg(windows)]
        git.creation_flags(0x08000000);
        tokio::time::timeout(
            Duration::from_secs(2),
            git.current_dir(root).kill_on_drop(true).args(args).output(),
        )
        .await
        .ok()?
        .ok()?
        .status
        .code()
    }
    match status(root, &["rev-parse", "--git-dir"]).await {
        Some(128)
            if !root
                .ancestors()
                .any(|p| p.join(".git").try_exists().unwrap_or(true)) =>
        {
            Key::NotRepository
        }
        Some(0) if status(root, &["rev-parse", "--verify", "--quiet", "HEAD"]).await == Some(1) => {
            Key::NoCommit
        }
        _ => Key::PatchFailed,
    }
}

pub async fn load(root: &Path) -> anyhow::Result<Vec<String>> {
    let mut git = tokio::process::Command::new("git");
    #[cfg(windows)]
    git.creation_flags(0x08000000); // CREATE_NO_WINDOW
    let output = tokio::time::timeout(
        Duration::from_secs(30),
        git.current_dir(root)
            .kill_on_drop(true)
            .args([
                "-c",
                "core.quotePath=false",
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--relative",
                "HEAD",
                "--",
                ".",
            ])
            .output(),
    )
    .await?
    .map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound && !root.is_dir() {
            anyhow::Error::from(error).context(Localized(Key::NoDirectory))
        } else {
            error.into()
        }
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let key = failure_key(root).await;
        return Err(
            anyhow::anyhow!("git diff ({}): {}", output.status, stderr.trim())
                .context(Localized(key)),
        );
    }
    // Keep line endings so copying a patch preserves the final newline.
    let mut chunks = Vec::new();
    let mut chunk = String::new();
    for (i, line) in String::from_utf8_lossy(&output.stdout)
        .split_inclusive('\n')
        .enumerate()
    {
        if i > 0 && i % 48 == 0 {
            chunks.push(std::mem::take(&mut chunk));
        }
        chunk.push_str(line);
    }
    if !chunk.is_empty() {
        chunks.push(chunk)
    }
    Ok(chunks)
}

#[tokio::test]
async fn tracked_diff_includes_index_and_worktree_but_stays_inside_project() {
    use std::{fs, process::Command};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .arg("-c")
            .arg(format!(
                "core.hooksPath={}",
                root.join("no-hooks").display()
            ))
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{:?}", output.stderr);
    };
    let failure = |e| crate::i18n::error::describe(Key::PatchFailed, e);
    assert!(matches!(
        failure(load(root).await.unwrap_err()),
        crate::i18n::Caption::Diagnostic(Key::NotRepository, _)
    ));
    git(&["init", "-q", "-b", "oven-test"]);
    assert!(matches!(
        failure(load(root).await.unwrap_err()),
        crate::i18n::Caption::Diagnostic(Key::NoCommit, _)
    ));
    assert_eq!(branch(root).await.as_deref(), Some("oven-test"));
    let project = root.join("示例 项目");
    fs::create_dir(&project).unwrap();
    let file = project.join("文件.txt");
    fs::write(&file, "before\n").unwrap();
    fs::write(root.join("outside"), "outside\n").unwrap();
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=Oven",
        "-c",
        "user.email=test@example.invalid",
        "commit",
        "--no-gpg-sign",
        "-qm",
        "base",
    ]);
    assert!(load(&project).await.unwrap().is_empty());
    fs::write(project.join("new.txt"), "staged\n").unwrap();
    git(&["add", "."]);
    fs::write(&file, "after\n".repeat(100)).unwrap();
    fs::write(root.join("outside"), "unrelated\n").unwrap();
    let chunks = load(&project).await.unwrap();
    assert!(chunks.len() >= 3);
    let patch = chunks.concat();
    assert!(patch.contains("-before\n") && patch.contains("+staged\n"));
    assert_eq!(patch.matches("+after\n").count(), 100);
    assert!(!patch.contains("unrelated"));
}
