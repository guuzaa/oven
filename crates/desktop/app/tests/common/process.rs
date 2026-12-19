use anyhow::{Context, Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::process::Command;

pub async fn run(cmd: &mut Command, seconds: u64, expected: i32) -> Result<()> {
    let mut child = cmd.kill_on_drop(true).spawn()?;
    let status = match tokio::time::timeout(Duration::from_secs(seconds), child.wait()).await {
        Ok(result) => result?,
        Err(_) => {
            child.kill().await?;
            anyhow::bail!(
                "{:?} timed out after {seconds}s",
                cmd.as_std().get_program()
            );
        }
    };
    ensure!(
        status.code() == Some(expected),
        "{:?} exited with {status}, expected {expected}",
        cmd.as_std().get_program()
    );
    Ok(())
}

pub fn check_recent(home: &Path, project: &Path) -> Result<()> {
    let paths: Vec<PathBuf> =
        serde_json::from_slice(&fs::read(home.join(".oven/desktop-projects.json"))?)?;
    ensure!(
        paths
            .first()
            .context("empty project index")?
            .canonicalize()?
            == project.canonicalize()?,
        "wrong recent project"
    );
    Ok(())
}
