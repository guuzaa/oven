mod model;
use anyhow::{Context, Result, ensure};
pub use model::{first_session, image_review, onboarding};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tempfile::TempDir;
use tokio::process::Command;

pub const PARTIAL_SEEN: &str = ".partial-seen";
pub const BRANCH_OPENED: &str = ".branch-opened";

mod process;
use process::{check_recent, run};

// The parent owns the directory across child exits, including app restarts.
pub(super) fn test_home(marker: &str) -> Result<TempDir> {
    let home = tempfile::tempdir()?;
    fs::write(home.path().join(marker), "")?;
    Ok(home)
}

pub(super) fn window(test: &str, home: &Path, project: &Path) -> Result<Command> {
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.current_dir(project)
        .args(["--exact", test, "--nocapture"])
        .env("OVEN_SCENARIO_HOME", home)
        .env_remove("OVEN_SCENARIO_RESTART")
        .env_remove("ITERATIONS")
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
    Ok(cmd)
}

pub fn receipt(restart: bool) -> &'static str {
    if restart { ".restarted" } else { ".completed" }
}

// libtest exits successfully even when an exact filter matches zero tests.
pub(super) async fn launch(cmd: &mut Command, home: &Path, restart: bool) -> Result<()> {
    if restart {
        cmd.env("OVEN_SCENARIO_RESTART", "1");
    }
    let receipt = home.join(receipt(restart));
    run(cmd, 40, 0).await?;
    ensure!(receipt.is_file(), "scenario did not run");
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

struct Fixture {
    home: TempDir,
    project: PathBuf,
    session: PathBuf,
    original: String,
}

impl Fixture {
    fn new() -> Result<Self> {
        let home = test_home(".settings-test")?;
        let project = home.path().join("示例 项目");
        let settings = home.path().join(".oven");
        fs::create_dir_all(settings.join("sessions"))?;
        fs::write(settings.join("desktop-layout.toml"), "language = 'zh-CN'\n")?;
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
            home,
            project,
            session,
            original,
        })
    }

    async fn check(&self, test: &str, restart: bool) -> Result<()> {
        self.check_recent_project(test, restart, &self.project)
            .await
    }

    async fn check_recent_project(&self, test: &str, restart: bool, recent: &Path) -> Result<()> {
        let mut cmd = window(test, self.home.path(), &self.project)?;
        launch(&mut cmd, self.home.path(), restart)
            .await
            .context("open project")?;
        check_recent(self.home.path(), recent)?;
        ensure!(
            !self.project.join(".oven/trace").exists(),
            "project trace created"
        );
        // Opening a window without a turn creates no history.
        let traces = self.home.path().join(".oven/traces");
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

    fn seed_benchmark_notes(&self) -> Result<()> {
        let folder = self.project.join(".oven/memory");
        for i in 1..1000 {
            fs::copy(
                folder.join("upgrade.md"),
                folder.join(format!("note-{i:04}.md")),
            )?;
        }
        Ok(())
    }

    fn verify(&self) -> Result<()> {
        ensure!(
            fs::read_to_string(&self.session)? == self.original,
            "session changed"
        );
        Ok(())
    }

    async fn remove_archived_session(&self, test: &str, forget_project: bool) -> Result<()> {
        // Given a second project with its own source file and saved chat.
        let archive = self.home.path().join("旧项目");
        fs::create_dir(&archive)?;
        for (root, branch) in [(&self.project, "current"), (&archive, "archived")] {
            let status = Command::new("git")
                .current_dir(root)
                .args(["init", "-q", "-b", branch])
                .status()
                .await?;
            ensure!(status.success(), "could not initialize {branch} repository");
        }
        let source = archive.join("main.rs");
        fs::write(&source, "fn main() {}")?;
        let saved = self.session.with_file_name("archived.jsonl");
        let mut rows = self.original.lines();
        let mut meta: Value = serde_json::from_str(rows.next().unwrap())?;
        meta["root"] = json!(archive.canonicalize()?);
        fs::write(
            &saved,
            format!("{meta}\n{}\n", rows.collect::<Vec<_>>().join("\n")),
        )?;

        let recent = if forget_project {
            &self.project
        } else {
            &archive
        };
        self.check_recent_project(test, false, recent).await?;

        assert!(!saved.try_exists()?);
        assert_eq!(fs::read_to_string(source)?, "fn main() {}");
        let recent = oven_store::desktop::projects(&self.home.path().join(".oven"), None)?;
        assert_eq!(recent.contains(&archive.canonicalize()?), !forget_project);
        self.verify()
    }
}

pub async fn project(test: &str) -> Result<()> {
    let fixture = Fixture::new()?;
    fixture.check(test, false).await?;
    fixture.verify()
}

pub async fn restart(test: &str) -> Result<()> {
    let fixture = Fixture::new()?;
    fixture.check(test, false).await?;
    fixture.check(test, true).await?;
    fixture.verify()
}

pub async fn benchmark(test: &str) -> Result<()> {
    let fixture = Fixture::new()?;
    fixture.seed_benchmark_notes()?;
    fixture.check(test, false).await?;
    fixture.verify()
}

pub async fn benchmark_chat(test: &str) -> Result<()> {
    let fixture = Fixture::new()?;
    for id in ["chat-main", "side-0000"] {
        fs::copy(
            &fixture.session,
            fixture.session.with_file_name(format!("{id}.jsonl")),
        )?;
    }
    let mut cmd = window(test, fixture.home.path(), &fixture.project)?;
    cmd.env("OVEN_CHAT_BENCH", "1").env("OVEN_CHAT_SWITCH", "1");
    launch(&mut cmd, fixture.home.path(), false).await?;
    fixture.verify()
}

pub async fn remove_project(test: &str) -> Result<()> {
    Fixture::new()?.remove_archived_session(test, true).await
}

pub async fn remove_session(test: &str) -> Result<()> {
    Fixture::new()?.remove_archived_session(test, false).await
}

pub async fn invalid_project(test: &str) -> Result<()> {
    let fixture = Fixture::new()?;
    fs::write(fixture.project.join(".oven.toml"), "[broken")?;
    let mut cmd = window(test, fixture.home.path(), &fixture.project)?;
    launch(&mut cmd, fixture.home.path(), false).await
}
