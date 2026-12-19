//! Read-only Git queries for workspace files.
use std::{path::Path, process::Output, time::Duration};
use tokio::process::Command;

async fn git(root: &Path, args: &[&str], paths: &[String]) -> Option<Output> {
    let mut cmd = Command::new("git");
    oven_host::environment::configure(&mut cmd);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    cmd.current_dir(root)
        .kill_on_drop(true)
        .arg("--literal-pathspecs")
        .args(args);
    if !paths.is_empty() {
        cmd.arg("--").args(paths);
    }
    tokio::time::timeout(Duration::from_secs(2), cmd.output())
        .await
        .ok()?
        .ok()
}

/// Return HEAD and the regular files tracked at that commit.
pub(crate) async fn tracked_files(
    root: &Path,
    mut paths: Vec<String>,
) -> Option<(String, Vec<String>)> {
    if paths.is_empty() {
        return None;
    }
    let output = git(root, &["rev-parse", "--verify", "HEAD"], &[])
        .await
        .filter(|o| o.status.success())?;
    let commit = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let tracked = git(root, &["ls-tree", "-z", &commit], &paths)
        .await
        .filter(|o| o.status.success())?;
    paths.retain(|p| {
        tracked.stdout.split(|b| *b == 0).any(|s| {
            s.starts_with(b"100") && s.splitn(2, |b| *b == b'\t').nth(1) == Some(p.as_bytes())
        })
    });
    (!paths.is_empty()).then_some((commit, paths))
}

pub(crate) async fn changed(root: &Path, commit: &str, files: &[String]) -> Option<bool> {
    let result = git(
        root,
        &["diff", "--quiet", "--no-ext-diff", "--no-textconv", commit],
        files,
    )
    .await?;
    match result.status.code()? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}
