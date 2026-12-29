use super::{EXE, check_cli, check_recent, run};
use anyhow::{Context, Result, ensure};
use oven_client::{upgrade::Blocked, wire};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    net::windows::named_pipe::ClientOptions,
    process::{Child, Command},
    time::{sleep, timeout},
};

const FLAGS: [&str; 3] = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"];

pub(super) async fn platform(root: &Path) -> Result<()> {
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
            .args([
                "-NoProfile",
                "-File",
                "package/windows.ps1",
                "-SmokeTest",
                "-BuildDir",
            ])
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
    let previous = std::env::var_os("OVEN_PREVIOUS_INSTALLER")
        .map(PathBuf::from)
        .unwrap_or_else(|| installer.clone());
    ensure!(
        previous.is_absolute() && previous.is_file(),
        "OVEN_PREVIOUS_INSTALLER must be the absolute path of a verified package"
    );
    let setup = Setup {
        home: root.join("启动 用户"),
        project: root.join("启动 项目"),
        relaunched: root.join("更新 项目"),
        dest: root.join("Oven install"),
        installer,
    };
    fs::create_dir(&setup.home)?;
    fs::create_dir(&setup.project)?;
    fs::create_dir(&setup.relaunched)?;
    let original_path = user_path().await?;
    let current = [digest(Path::new(EXE))?, digest(&root.join("oven.exe"))?];
    setup.install(&previous, Trigger::Manual, None).await?;
    let old = setup.binaries()?;
    // Both executables can host the shared server. Upgrade a running, previously
    // installed Desktop first. Repeat with the CLI as the original owner.
    setup
        .upgrade(&setup.dest.join("Oven.exe"), Trigger::Manual)
        .await?;
    ensure!(
        setup.binaries()? == current,
        "manual upgrade left old files"
    );
    setup.uninstall().await?;
    ensure!(
        user_path().await? == original_path,
        "first uninstall changed PATH"
    );
    setup.install(&previous, Trigger::Manual, None).await?;
    ensure!(
        setup.binaries()? == old,
        "CLI-first scenario needs the previous package"
    );
    setup
        .upgrade(&setup.dest.join("bin/oven.exe"), Trigger::Update)
        .await?;
    ensure!(
        setup.binaries()? == current,
        "in-app upgrade left old files"
    );
    setup.locked_files().await?;
    setup.other_installation(&root.join("oven.exe")).await?;
    ensure!(
        std::env::split_paths(&user_path().await?)
            .filter(|p| p == &setup.dest.join("bin"))
            .count()
            == 1,
        "installation must add the CLI to PATH exactly once"
    );
    setup.uninstall().await?;
    ensure!(
        user_path().await? == original_path,
        "user PATH changed after uninstall"
    );
    Ok(())
}

struct Setup {
    home: PathBuf,
    project: PathBuf,
    relaunched: PathBuf,
    dest: PathBuf,
    installer: PathBuf,
}

#[derive(PartialEq)]
enum Trigger {
    Manual,
    Update,
}

impl Setup {
    fn command(&self, program: &Path) -> Command {
        let mut cmd = Command::new(program);
        cmd.env("HOME", &self.home)
            .env("USERPROFILE", &self.home)
            .env_remove("OVEN_SESSION");
        cmd
    }

    async fn install(
        &self,
        package: &Path,
        trigger: Trigger,
        blocked: Option<Blocked>,
    ) -> Result<()> {
        let mut cmd = self.command(package);
        let log = self.home.join("setup.log");
        cmd.args(FLAGS)
            .args(["/NOICONS", "/TASKS=addtopath"])
            .arg(format!("/DIR={}", self.dest.display()))
            .arg(format!("/LOG={}", log.display()));
        if trigger == Trigger::Update {
            cmd.arg(format!("/OVENPROJECT={}", self.relaunched.display()));
            cmd.args([
                "/OVENUPDATE=1",
                "/NOCLOSEAPPLICATIONS",
                "/NORESTARTAPPLICATIONS",
            ]);
        }
        let result = run(&mut cmd, 120, if blocked.is_some() { 7 } else { 0 }).await;
        let contents = fs::read_to_string(log).unwrap_or_default();
        let preflight = contents
            .lines()
            .find(|line| line.contains("Oven preflight failed"));
        result.with_context(|| format!("setup: {package:?}, {preflight:?}"))?;
        let launches = contents.matches("Launched updated Oven Desktop").count();
        ensure!(
            launches == usize::from(trigger == Trigger::Update && blocked.is_none()),
            "unexpected update launch count: {launches}"
        );
        if let Some(reason) = blocked {
            let code = reason as u8;
            ensure!(
                preflight.is_some_and(|line| line.contains(&format!("({code})"))),
                "wrong preflight refusal: {preflight:?}"
            );
        }
        Ok(())
    }

    async fn window(&self) -> Result<()> {
        run(
            self.command(&self.dest.join("Oven.exe"))
                .arg("--window-check")
                .arg(&self.project),
            45,
            0,
        )
        .await?;
        check_recent(&self.home, &self.project)
    }

    // --window-check skips normal Desktop registration. Keep a separate, real
    // registration open on this test home's pipe, just like a hidden tray window.
    async fn server(&self, exe: &Path) -> Result<(Child, wire::Stream)> {
        let mut server = self
            .command(exe)
            .arg(wire::SERVER_ARG)
            .kill_on_drop(true)
            .spawn()?;
        let pid = server.id().context("missing server PID")?.to_string();
        let dir = self.home.join(".oven/run");
        timeout(Duration::from_secs(10), async {
            loop {
                ensure!(
                    server.try_wait()?.is_none(),
                    "server exited before registration"
                );
                if fs::read_to_string(dir.join("pid")).as_deref().ok() == Some(pid.as_str())
                    && let Ok(name) = fs::read_to_string(dir.join("sessions"))
                    && let Ok(mut pipe) = ClientOptions::new().open(name)
                {
                    let protocol: u32 = wire::read(&mut pipe).await?;
                    if exe.starts_with(&self.dest)
                        && std::env::var_os("OVEN_PREVIOUS_INSTALLER").is_some()
                    {
                        ensure!(
                            protocol == 4,
                            "expected the 0.4.4 server, got protocol v{protocol}"
                        );
                        println!("Verified 0.4.4 server protocol v{protocol}");
                    }
                    wire::send(&mut pipe, &"Desktop").await?;
                    wire::send(&mut pipe, &oven_host::environment::Environment::new()).await?;
                    wire::read::<_, ()>(&mut pipe).await?;
                    return Ok((server, pipe));
                }
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await?
    }

    async fn upgrade(&self, exe: &Path, trigger: Trigger) -> Result<()> {
        let (mut server, tray) = self.server(exe).await?;
        self.window().await?;
        let old = self.binaries()?;
        self.install(&self.installer, Trigger::Update, Some(Blocked::Busy))
            .await?;
        ensure!(server.try_wait()?.is_none(), "busy server was stopped");
        ensure!(self.binaries()? == old, "failed upgrade replaced files");
        drop(tray);
        ensure!(server.try_wait()?.is_none(), "expected a resident server");
        let update = trigger == Trigger::Update;
        self.install(&self.installer, trigger, None).await?;
        check_cli(&self.dest.join("bin/oven.exe")).await?;
        if update {
            // The same [Run] entry as production opens a unique workspace in
            // this package. Wait for its saved recent-project record and exit.
            timeout(Duration::from_secs(45), async {
                while check_recent(&self.home, &self.relaunched).is_err()
                    || fs::File::options()
                        .write(true)
                        .share_mode(0)
                        .open(self.dest.join("Oven.exe"))
                        .is_err()
                {
                    sleep(Duration::from_millis(100)).await;
                }
            })
            .await
            .context("updated Desktop did not open the relaunch workspace and exit")?;
        } else {
            self.window().await?;
        }
        // --window-check can briefly start an on-demand server for the project.
        timeout(Duration::from_secs(10), async {
            while self.home.join(".oven/run/pid").exists() {
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await?;
        self.stopped(&mut server).await
    }

    async fn stopped(&self, server: &mut Child) -> Result<()> {
        ensure!(
            timeout(Duration::from_secs(5), server.wait())
                .await??
                .success()
        );
        for file in ["sessions", "pid"] {
            ensure!(
                !self.home.join(".oven/run").join(file).exists(),
                "stale {file}"
            );
        }
        Ok(())
    }

    fn binaries(&self) -> Result<[[u8; 32]; 2]> {
        Ok([
            digest(&self.dest.join("Oven.exe"))?,
            digest(&self.dest.join("bin/oven.exe"))?,
        ])
    }

    async fn locked_files(&self) -> Result<()> {
        let old = self.binaries()?;
        let desktop = self.dest.join("Oven.exe");
        let lock = fs::File::options()
            .read(true)
            .share_mode(0)
            .open(&desktop)?;
        self.install(&self.installer, Trigger::Manual, Some(Blocked::InUse))
            .await?;
        drop(lock);
        let cli = self.dest.join("bin/oven.exe");
        let original = fs::metadata(&cli)?.permissions();
        let mut readonly = original.clone();
        readonly.set_readonly(true);
        fs::set_permissions(&cli, readonly)?;
        let denied = self
            .install(&self.installer, Trigger::Manual, Some(Blocked::Access))
            .await;
        fs::set_permissions(&cli, original)?;
        denied?;
        ensure!(
            self.binaries()? == old,
            "blocked installation changed binaries"
        );
        self.install(&self.installer, Trigger::Manual, None).await
    }

    async fn other_installation(&self, exe: &Path) -> Result<()> {
        let (mut server, tray) = self.server(exe).await?;
        drop(tray);
        self.install(&self.installer, Trigger::Manual, None).await?;
        ensure!(
            server.try_wait()?.is_none(),
            "stopped another installation's server"
        );
        run(self.command(exe).arg("stop-server"), 10, 0).await?;
        self.stopped(&mut server).await
    }

    async fn uninstall(&self) -> Result<()> {
        let dest = &self.dest;
        let mut uninstallers = Vec::new();
        for entry in fs::read_dir(dest)? {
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
        let old = self.binaries()?;
        let path = user_path().await?;
        let lock = fs::File::options()
            .read(true)
            .share_mode(0)
            .open(dest.join("Oven.exe"))?;
        let mut blocked = self.command(&uninstallers[0]);
        timeout(
            Duration::from_secs(30),
            blocked.args(FLAGS).kill_on_drop(true).status(),
        )
        .await??;
        drop(lock);
        ensure!(
            self.binaries()? == old && user_path().await? == path,
            "busy uninstall changed files or PATH"
        );
        run(self.command(&uninstallers[0]).args(FLAGS), 120, 0).await?;
        ensure!(
            !dest.join("Oven.exe").exists() && !dest.join("bin/oven.exe").exists(),
            "uninstaller left binaries in place"
        );
        Ok(())
    }
}

fn digest(path: &Path) -> Result<[u8; 32]> {
    let mut file = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            return Ok(hash.finalize().into());
        }
        hash.update(&buf[..n]);
    }
}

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
