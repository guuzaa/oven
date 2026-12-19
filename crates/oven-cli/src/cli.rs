use std::io::{self, IsTerminal};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use oven_app::{App, AppBuilder, AppError, dirs, log, session};

use crate::{commands, desktop};

#[derive(Debug, Parser)]
#[command(name = "oven", about = env!("CARGO_PKG_DESCRIPTION"))]
#[command(version = concat!(env!("CARGO_PKG_VERSION"), " (",
        env!("GIT_HASH"), " ", env!("GIT_COMMIT_DATE"), " ", env!("BUILD_TARGET"), ")"))]
pub struct Cli {
    /// Tell oven to use the specified directory as its workspace root
    #[arg(long = "cd", short = 'C', default_value = ".", global = true)]
    dir: PathBuf,

    /// Open a project in Desktop when installed, otherwise in the TUI
    project: Option<PathBuf>,

    #[command(flatten)]
    chat: Chat,

    /// Run a one-shot query and exit
    #[arg(long, short = 'Q', value_name = "QUERY")]
    query: Option<String>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Open a project in Oven Desktop
    #[command(long_flag = "desktop")]
    Desktop {
        project: Option<PathBuf>,
        /// Wait for the desktop process to exit
        #[arg(short, long)]
        wait: bool,
    },
    /// Start an interactive terminal chat (default)
    #[command(long_flag = "tui")]
    Tui {
        project: Option<PathBuf>,
        #[command(flatten)]
        chat: Chat,
    },
    #[command(flatten)]
    Manage(commands::Command),
}

#[derive(Debug, Args)]
struct Chat {
    /// Resume / persist a JSONL session id
    #[arg(long, short = 's', env = "OVEN_SESSION")]
    session: Option<String>,

    /// Resume the most recent session for this workspace root
    #[arg(long, short = 'c', conflicts_with = "session")]
    r#continue: bool,

    /// Run without durable memory: no memory tools, nothing recalled into the prompt
    #[arg(long)]
    amnesia: bool,
}

impl Chat {
    fn requested(&self) -> bool {
        self.session.is_some() || self.r#continue || self.amnesia
    }
}

impl Cli {
    /// The session id to use: an explicit `--session` wins; otherwise
    /// `--continue` resumes the most recent session recorded for the
    /// workspace root.
    async fn resolve_session_id(&self) -> Option<String> {
        if let Some(id) = self.chat.session.as_deref() {
            return Some(id.to_string());
        }
        if !self.chat.r#continue {
            return None;
        }
        let dir = dirs::sessions_dir()?;
        match session::recent_session_id(&dir, &self.dir).await {
            Ok(id) => id,
            Err(e) => {
                eprintln!("warning: resolving recent session: {e}");
                None
            }
        }
    }

    async fn builder(&self) -> AppBuilder {
        let mut builder = App::builder(&self.dir);
        if let Err(e) = builder.load_config().await {
            eprintln!("warning: loading config: {e}");
        }
        self.load_memory(&mut builder).await;
        builder
    }

    async fn load_memory(&self, builder: &mut AppBuilder) {
        if !self.chat.amnesia {
            builder.load_memory().await;
        }
    }

    async fn query(&self, prompt: &str) -> Result<String, AppError> {
        let mut builder = App::builder(&self.dir);
        builder.load_config().await?;
        self.load_memory(&mut builder).await;
        builder.query(prompt).await
    }

    async fn headless(&self, prompt: &str) -> ExitCode {
        match self.query(prompt).await {
            Ok(resp) => {
                println!("{resp}");
                ExitCode::SUCCESS
            }
            Err(err) => {
                tracing::error!(error = %err, "query failed");
                eprintln!("error: {err}");
                ExitCode::FAILURE
            }
        }
    }

    async fn interactive(&self, session: Option<&str>) -> ExitCode {
        let builder = self.builder().await;
        let app = match builder.open_session(session).await {
            Ok(app) => app,
            Err(err) => {
                tracing::error!(error = %err, "failed to open session");
                eprintln!("error: {err}");
                return ExitCode::FAILURE;
            }
        };

        match oven_tui::run(app).await {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                tracing::error!(error = %err, "tui failed");
                eprintln!("error: {err}");
                ExitCode::FAILURE
            }
        }
    }

    pub fn run(mut self) -> ExitCode {
        if self.command.is_some() && self.project.is_some() {
            eprintln!("error: put the project directory after the command");
            return ExitCode::from(2);
        }
        if self.command.is_some() && self.query.is_some() {
            eprintln!("error: --query cannot be combined with a subcommand");
            return ExitCode::from(2);
        }

        let project = match &self.command {
            Some(Command::Desktop { project, .. } | Command::Tui { project, .. }) => project,
            _ => &self.project,
        };
        if let Some(path) = project {
            self.dir.push(path);
        }
        if (project.is_some() || matches!(self.command, Some(Command::Desktop { .. })))
            && !self.dir.is_dir()
        {
            eprintln!("error: not a project directory: {}", self.dir.display());
            return ExitCode::from(2);
        }

        match self.command.take() {
            Some(Command::Manage(command)) => return self.terminal(Some(command)),
            Some(Command::Desktop { wait, .. }) => {
                if self.chat.requested() {
                    eprintln!(
                        "error: --session, OVEN_SESSION, --continue and --amnesia require oven tui"
                    );
                    return ExitCode::from(2);
                }
                return desktop::launch(&self.dir, wait);
            }
            Some(Command::Tui { chat, .. }) => {
                self.chat.session = chat.session.or(self.chat.session);
                self.chat.r#continue |= chat.r#continue;
                self.chat.amnesia |= chat.amnesia;
                if self.chat.session.is_some() && self.chat.r#continue {
                    eprintln!("error: --session conflicts with --continue");
                    return ExitCode::from(2);
                }
            }
            None => {
                if self.project.is_some()
                    && self.query.is_none()
                    && !self.chat.requested()
                    && let Some(exe) = desktop::discover()
                {
                    return desktop::open(&exe, &self.dir, false);
                }
            }
        }
        self.terminal(None)
    }

    #[tokio::main]
    async fn terminal(&self, command: Option<commands::Command>) -> ExitCode {
        log::init();
        let code = if let Some(command) = command {
            commands::run(&command, &self.dir).await
        } else {
            match self.query.as_deref() {
                Some(prompt) => {
                    tracing::info!(root = %self.dir.display(), headless = true, amnesia = self.chat.amnesia, "oven starting");
                    self.headless(prompt.trim()).await
                }
                None if io::stdin().is_terminal() && io::stdout().is_terminal() => {
                    let session = self.resolve_session_id().await;
                    tracing::info!(root = %self.dir.display(), headless = false, amnesia = self.chat.amnesia, "oven starting");
                    self.interactive(session.as_deref()).await
                }
                None => {
                    eprintln!(
                        "error: the TUI requires a terminal on stdin and stdout. Use oven -Q QUERY or oven desktop [PROJECT]"
                    );
                    ExitCode::from(2)
                }
            }
        };
        log::shutdown();
        code
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[test]
    fn trace_mode_is_no_longer_a_launch_option() {
        assert!(Cli::try_parse_from(["oven", "--trace", "full"]).is_err());
    }
}
