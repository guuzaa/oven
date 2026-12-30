//! Drive the actual oven-tui via the CLI entry point in a native terminal.
#[path = "../../../tests/e2e/fixture.rs"]
mod fixture;
#[path = "support/terminal.rs"]
mod terminal;

use anyhow::{Result, ensure};
use fixture::{Model, Script};
use std::{
    fs,
    time::{Duration, Instant},
};
use terminal::Terminal;

macro_rules! scenario {
    ($name:ident, $script:expr, $steps:expr) => {
        #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
        async fn $name() -> anyhow::Result<()> {
            crate::drive($script, $steps).await
        }
    };
}

mod e2e {
    use crate::fixture;
    include!("../../../tests/e2e/cases.rs");
}

async fn drive(script: Script, steps: impl FnOnce(&mut Composer) -> Result<()>) -> Result<()> {
    let home = tempdir::TempDir::new("oven-e2e")?;
    let project = home.path().join("project");
    fs::create_dir(&project)?;
    let model = Model::start(home.path(), script).await?;
    let mut command = terminal::command(home.path());
    command.cwd(&project);
    command.env("LC_ALL", "C");
    command.arg("tui");
    let mut ui = Composer(Terminal::spawn(command));
    ui.0.choose_restricted()?;
    ui.0.wait("composer", None, |s| {
        s.contains("fixture/local") && s.contains("enter send")
    })?;
    let result = steps(&mut ui).and_then(|_| ui.quit());
    drop(ui);
    terminal::wait_for_shutdown(home.path());
    result?;
    model.verify(home.path())
}

// Limit matches to the active composer. Earlier turns can contain the same text.
fn draft(screen: &str) -> Option<String> {
    let (_, input) = screen.rsplit_once('╭')?;
    let (rows, _) = input.split_once('╰')?;
    let lines = rows
        .lines()
        .skip(1)
        .map(|line| {
            let inner = line.strip_prefix('│')?.strip_suffix('│')?;
            Some(
                inner
                    .strip_prefix("› ")
                    .or_else(|| inner.strip_prefix("  "))?
                    .trim_end(),
            )
        })
        .collect::<Option<Vec<_>>>()?;
    Some(lines.join("\n"))
}

struct Composer(Terminal);

impl Composer {
    fn input(&mut self, text: &str) -> Result<()> {
        self.0.write(text.as_bytes())?;
        self.0.wait(text, None, |s| {
            draft(s).is_some_and(|value| value.ends_with(text))
        })
    }

    fn newline(&mut self) -> Result<()> {
        self.0.write(b"\x1b\r")
    }

    fn expect_draft(&mut self, expected: &str) -> Result<()> {
        self.0.wait(expected, None, |screen| {
            draft(screen).as_deref() == Some(expected)
        })
    }

    fn send(&mut self) -> Result<()> {
        self.0.write(b"\r")
    }

    fn expect_reply(&mut self, expected: &str) -> Result<()> {
        self.0.wait(expected, None, |screen| {
            screen
                .rsplit_once('╭')
                .is_some_and(|(transcript, composer)| {
                    transcript.contains(expected) && composer.contains("enter send")
                })
        })
    }

    fn send_expect_busy(&mut self) -> Result<()> {
        self.send()?;
        self.expect_reply("Service busy")
    }

    fn retry(&mut self, text: &str) -> Result<()> {
        self.input(text)?;
        self.expect_draft(text)?;
        self.send()
    }

    fn expect_compacted(&mut self, _summary: &str) -> Result<()> {
        self.expect_reply("Context compacted")
    }

    fn quit(&mut self) -> Result<()> {
        self.0.write(b"\x03")?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = self.0.child.try_wait()? {
                ensure!(status.success(), "oven tui exited with {status:?}");
                return Ok(());
            }
            ensure!(
                Instant::now() < deadline,
                "oven tui did not exit after Ctrl-C"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
