//! Exercise the packaging scripts without replacing the release artifacts.
use super::{
    EXE,
    process::{check_recent, run},
};
use anyhow::{Result, ensure};
use std::{fs, path::Path};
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
async fn platform(root: &Path) -> Result<()> {
    // Inno registers an uninstaller for the current Windows user.
    ensure!(
        std::env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted"),
        "installation requires a disposable GitHub runner"
    );
    fs::copy(EXE, root.join("oven-desktop.exe"))?;
    fs::copy(
        Path::new(EXE).with_file_name("oven.exe"),
        root.join("oven.exe"),
    )?;
    run(
        Command::new("pwsh")
            .args(["-NoProfile", "-File", "package/windows.ps1", "-BuildDir"])
            .arg(root),
        120,
        0,
    )
    .await?;
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    let installer = root.join(format!("Oven-Windows-{arch}.exe"));
    let dest = root.join("Oven install");
    let exe = dest.join("Oven.exe");
    let cli = dest.join("bin/oven.exe");
    let original_path = user_path().await?;
    let flags = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"];
    let home = root.join("启动 用户");
    let project = root.join("启动 项目");
    fs::create_dir(&home)?;
    fs::create_dir(&project)?;
    // Exercise both installation and upgrade before the single launch.
    for _ in 0..2 {
        run(
            Command::new(&installer)
                .args(flags)
                .args(["/NOICONS", "/TASKS=addtopath"])
                .arg(format!("/DIR={}", dest.display())),
            120,
            0,
        )
        .await?;
    }
    check_cli(&cli).await?;
    ensure!(
        std::env::split_paths(&user_path().await?)
            .filter(|p| p == &dest.join("bin"))
            .count()
            == 1,
        "installation must add the CLI to PATH exactly once"
    );
    run(
        Command::new(&exe)
            .arg("--window-check")
            .arg(&project)
            .env("HOME", &home)
            .env("USERPROFILE", &home),
        45,
        0,
    )
    .await?;
    check_recent(&home, &project)?;
    let mut uninstallers = Vec::new();
    for entry in fs::read_dir(&dest)? {
        let path = entry?.path();
        if path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.starts_with("unins") && s.ends_with(".exe"))
        {
            uninstallers.push(path);
        }
    }
    ensure!(uninstallers.len() == 1, "expected one uninstaller");
    run(Command::new(&uninstallers[0]).args(flags), 120, 0).await?;
    ensure!(
        !exe.exists() && !cli.exists(),
        "uninstaller left binaries in place"
    );
    ensure!(
        user_path().await? == original_path,
        "user PATH changed after uninstall"
    );
    Ok(())
}

#[cfg(windows)]
async fn user_path() -> Result<String> {
    let output = Command::new("pwsh")
        .args([
            "-NoProfile",
            "-Command",
            "[Environment]::GetEnvironmentVariable('Path', 'User')",
        ])
        .output()
        .await?;
    ensure!(output.status.success(), "could not read user PATH");
    Ok(String::from_utf8(output.stdout)?.trim_end().to_string())
}
