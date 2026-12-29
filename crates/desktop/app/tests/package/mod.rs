//! Exercise the packaging scripts without replacing the release artifacts.
use super::{
    EXE,
    process::{check_recent, run},
};
use anyhow::{Result, ensure};
#[cfg(target_os = "macos")]
use std::fs;
use std::path::Path;
use tokio::process::Command;

#[tokio::test]
#[ignore = "requires native packaging tools and a disposable Windows runner"]
async fn packaged_window() -> Result<()> {
    let root = tempfile::tempdir()?;
    platform(root.path()).await
}

async fn check_cli(cli: &Path) -> Result<()> {
    let output = Command::new(cli).arg("--version").output().await?;
    let version = String::from_utf8(output.stdout)?;
    ensure!(
        output.status.success()
            && version
                .split_whitespace()
                .take(2)
                .eq(["oven", env!("CARGO_PKG_VERSION")]),
        "unexpected bundled CLI version: {version}"
    );
    run(Command::new(cli).args(["desktop", "--help"]), 10, 0).await
}

#[cfg(target_os = "macos")]
async fn platform(root: &Path) -> Result<()> {
    run(
        Command::new("bash")
            .args(["package/macos.sh", "--smoke-test"])
            .arg(root)
            .arg(EXE),
        60,
        0,
    )
    .await?;
    run(
        Command::new("ditto")
            .args(["-x", "-k"])
            .arg(root.join("release/Oven-macOS-arm64.zip"))
            .arg(root),
        60,
        0,
    )
    .await?;
    let bundle = root.join("Oven.app");
    check_cli(&bundle.join("Contents/Helpers/oven")).await?;
    let versions = Command::new("plutil")
        .args(["-extract", "CFBundleShortVersionString", "raw", "-o", "-"])
        .arg(bundle.join("Contents/Info.plist"))
        .output()
        .await?;
    ensure!(
        versions.status.success()
            && String::from_utf8(versions.stdout)?.trim() == env!("CARGO_PKG_VERSION"),
        "packaged version differs from Oven Desktop"
    );
    run(
        Command::new("codesign")
            .args(["--verify", "--strict", "--deep"])
            .arg(&bundle),
        60,
        0,
    )
    .await?;

    // Launch Services doesn't forward the child's exit status. The completion
    // marker is emitted only after the worker shutdown path finishes.
    let home = root.join("启动 用户");
    let project = root.join("启动 项目");
    fs::create_dir(&home)?;
    fs::create_dir(&project)?;
    let log = root.join("launch.log");
    fs::File::create(&log)?;
    run(
        Command::new("/usr/bin/open")
            .args(["-n", "-W", "--stdout"])
            .arg(&log)
            .arg("--env")
            .arg(format!("HOME={}", home.display()))
            .arg("--env")
            .arg(format!("USERPROFILE={}", home.display()))
            .args(["--env", "PATH=/usr/bin:/bin:/usr/sbin:/sbin"])
            .arg(&bundle)
            .arg("--args")
            .arg("--window-check")
            .arg(&project),
        45,
        0,
    )
    .await?;
    ensure!(
        fs::read_to_string(log)?.contains("Oven workspace opened and workers stopped"),
        "Launch Services check incomplete"
    );
    check_recent(&home, &project)
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::platform;
