use anyhow::Result;
use semver::Version;
use std::{path::Path, process::Command};

pub(super) struct Prepared {
    command: Command,
    #[cfg(target_os = "macos")]
    stage: tempfile::TempDir,
}

impl Prepared {
    pub(super) fn start(mut self) -> Result<()> {
        self.command.spawn()?;
        #[cfg(target_os = "macos")]
        let _ = self.stage.keep();
        Ok(())
    }
}

#[cfg(windows)]
pub(super) fn prepare(path: &Path, _: &Version) -> Result<Prepared> {
    // Inno Setup remembers the installation directory. Only update installs
    // request the [Run] entry that relaunches Oven after successful setup.
    let mut command = Command::new(path);
    command.args([
        "/SILENT",
        "/NORESTART",
        "/NOCLOSEAPPLICATIONS",
        "/NORESTARTAPPLICATIONS",
        "/OVENUPDATE=1",
    ]);
    Ok(Prepared { command })
}

#[cfg(target_os = "macos")]
pub(super) fn prepare(path: &Path, version: &Version) -> Result<Prepared> {
    use anyhow::{Context, ensure};
    let exe = std::env::current_exe()?;
    let app = exe
        .ancestors()
        .nth(3)
        .context("missing application bundle")?;
    ensure!(exe.ends_with("Oven.app/Contents/MacOS/Oven"));
    // Keep both renames on the same filesystem and fail before quitting if
    // the application directory isn't writable.
    let stage = tempfile::Builder::new()
        .prefix(".oven-update-")
        .tempdir_in(app.parent().context("missing installation directory")?)?;
    ensure!(
        Command::new("/usr/bin/ditto")
            .args(["-x", "-k"])
            .arg(path)
            .arg(stage.path())
            .status()?
            .success()
    );
    let new = stage.path().join("Oven.app");
    ensure!(new.join("Contents/MacOS/Oven").is_file());
    ensure!(
        Command::new("/usr/bin/codesign")
            .args([
                "--verify",
                "--deep",
                "--strict",
                "-R=identifier \"io.github.guuzaa.oven\""
            ])
            .arg(&new)
            .status()?
            .success()
    );
    let plist = Command::new("/usr/bin/plutil")
        .args(["-extract", "CFBundleShortVersionString", "raw"])
        .arg(new.join("Contents/Info.plist"))
        .output()?;
    ensure!(
        plist.status.success() && String::from_utf8(plist.stdout)?.trim() == version.to_string()
    );
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", include_str!("restart.sh"), "oven-update"])
        .arg(std::process::id().to_string())
        .arg(app)
        .arg(stage.path())
        .current_dir("/");
    Ok(Prepared { command, stage })
}

#[cfg(not(any(windows, target_os = "macos")))]
pub(super) fn prepare(_: &Path, _: &Version) -> Result<Prepared> {
    anyhow::bail!("unsupported desktop platform")
}
