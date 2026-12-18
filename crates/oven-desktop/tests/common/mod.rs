mod model;
use anyhow::{Context, Result, ensure};
pub use model::first_chat;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::TempDir;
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

fn window(exe: &Path, home: &Path, project: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.current_dir(project)
        .arg("--headless-check")
        .arg(project)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("NO_PROXY", "127.0.0.1")
        .env("no_proxy", "127.0.0.1");
    for name in [
        "OVEN_API_KEY",
        "OVEN_BASE_URL",
        "OVEN_MODEL",
        "OVEN_SESSION",
        "OVEN_NO_PLUGINS",
    ] {
        cmd.env_remove(name);
    }
    cmd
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

fn records(path: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(path)? {
        let file = entry?.path();
        if file.extension().is_some_and(|e| e == "jsonl") {
            files.push(file);
        }
    }
    Ok(files)
}

pub struct Fixture {
    root: TempDir,
    home: PathBuf,
    project: PathBuf,
    session: PathBuf,
    original: String,
}

impl Fixture {
    pub fn new() -> Result<Self> {
        let root = tempfile::tempdir()?;
        let home = root.path().join("test home");
        let project = root.path().join("示例 项目");
        let settings = home.join(".oven");
        fs::create_dir_all(settings.join("sessions"))?;
        fs::write(home.join(".settings-test"), "")?;
        fs::write(settings.join("desktop-language"), "zh-CN")?;
        fs::create_dir_all(project.join(".oven/memory"))?;
        fs::write(
            project.join(".oven/memory/upgrade.md"),
            "---\nkind: fact\ndescription: 项目约定\nsource: fixture\n---\n\n保留项目知识\n",
        )?;
        // Format 2 predates image attachments. Opening it must not rewrite history.
        let session = settings.join("sessions/upgrade-fixture.jsonl");
        let rows = [
            json!({"type":"session_meta","root":project.canonicalize()?,"created_at":1,"format_version":2}),
            json!({"type":"message","role":"user","timestamp":2,"content":[{"type":"text","text":"升级前的问题"}]}),
            json!({"type":"message","role":"assistant","timestamp":3,"content":[{"type":"text","text":"保留的回答"}]}),
        ];
        let original = rows
            .iter()
            .map(|row| format!("{row}\n"))
            .collect::<String>();
        fs::write(&session, &original)?;
        Ok(Self {
            root,
            home,
            project,
            session,
            original,
        })
    }

    pub async fn check(&self, exe: &Path, scenario: &str) -> Result<()> {
        let mut cmd = window(exe, &self.home, &self.project);
        cmd.arg(scenario);
        run(&mut cmd, 40, 0).await.context("open project")?;
        check_recent(&self.home, &self.project)?;
        ensure!(
            !self.project.join(".oven/trace").exists(),
            "project trace created"
        );
        // Opening a window without a turn creates no history.
        let traces = self.home.join(".oven/traces");
        if !traces.exists() {
            return Ok(());
        }
        for path in records(&traces)? {
            for line in fs::read_to_string(&path)?.lines() {
                serde_json::from_str::<Value>(line)
                    .with_context(|| format!("invalid trace {path:?}"))?;
            }
        }
        Ok(())
    }

    #[cfg(feature = "render-bench")]
    pub fn seed_benchmark_notes(&self) -> Result<()> {
        let folder = self.project.join(".oven/memory");
        for i in 1..1000 {
            fs::copy(
                folder.join("upgrade.md"),
                folder.join(format!("note-{i:04}.md")),
            )?;
        }
        Ok(())
    }

    pub async fn reject_invalid(&self, exe: &Path) -> Result<()> {
        let broken = self.root.path().join("broken");
        fs::create_dir_all(&broken)?;
        fs::write(broken.join(".oven.toml"), "[broken")?;
        // The malformed project intentionally emits a startup error.
        let mut invalid = window(exe, &self.home, &broken);
        invalid.stderr(std::process::Stdio::null());
        run(&mut invalid, 40, 1).await.context("invalid project")?;
        Ok(())
    }

    pub fn verify(&self) -> Result<()> {
        ensure!(
            fs::read_to_string(&self.session)? == self.original,
            "session changed"
        );
        ensure!(
            fs::read_to_string(self.home.join(".oven/desktop-language"))? == "zh-CN",
            "language changed"
        );
        Ok(())
    }
}
