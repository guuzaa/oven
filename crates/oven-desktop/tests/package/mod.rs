//! Exercise the packaging scripts without replacing the release artifacts.
use super::{
    EXE,
    common::{Driver, Fixture, first_chat, run},
};
use anyhow::{Result, ensure};
use std::{fs, path::Path};
use tokio::process::Command;

#[tokio::test]
#[ignore = "requires native packaging tools and a disposable Windows runner"]
async fn packaged_window() -> Result<()> {
    let root = tempfile::tempdir()?;
    let fixture = Fixture::new()?;
    platform(root.path(), &fixture).await?;
    fixture.verify()
}

#[cfg(target_os = "macos")]
async fn platform(root: &Path, fixture: &Fixture) -> Result<()> {
    use super::common::check_recent;
    run(
        Command::new("bash")
            .args(["package/macos.sh", "--e2e"])
            .arg(root)
            .arg(EXE),
        60,
        0,
    )
    .await?;
    run(
        Command::new("ditto")
            .args(["-x", "-k"])
            .arg(root.join("release/Oven-macOS.zip"))
            .arg(root),
        60,
        0,
    )
    .await?;
    let bundle = root.join("Oven.app");
    run(
        Command::new("codesign")
            .args(["--verify", "--strict"])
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
        fs::read_to_string(log)?.contains("mode update and conversation verified"),
        "Launch Services check incomplete"
    );
    check_recent(&home, &project)?;
    let exe = bundle.join("Contents/MacOS/Oven");
    first_chat(Driver::Native, &exe).await?;
    fixture.check(Driver::Native, &exe, true).await
}

#[cfg(windows)]
async fn platform(root: &Path, fixture: &Fixture) -> Result<()> {
    // Inno registers an uninstaller for the current Windows user.
    ensure!(
        std::env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted"),
        "installation requires a disposable GitHub runner"
    );
    fs::copy(EXE, root.join("oven-desktop.exe"))?;
    run(
        Command::new("pwsh")
            .args(["-NoProfile", "-File", "package/windows.ps1", "-BuildDir"])
            .arg(root),
        120,
        0,
    )
    .await?;
    let dest = root.join("Oven install");
    let exe = dest.join("Oven.exe");
    let flags = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"];
    for upgrade in [false, true] {
        run(
            Command::new(root.join("Oven-Windows-x64.exe"))
                .args(flags)
                .arg("/NOICONS")
                .arg(format!("/DIR={}", dest.display())),
            120,
            0,
        )
        .await?;
        if upgrade {
            first_chat(Driver::Native, &exe).await?;
        }
        fixture.check(Driver::Native, &exe, upgrade).await?;
    }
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
    ensure!(!exe.exists(), "uninstaller left the executable in place");
    Ok(())
}
