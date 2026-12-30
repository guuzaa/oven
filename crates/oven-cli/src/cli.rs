mod server;

use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use oven_app::{App, AppBuilder, AppError, dirs, log, session};

use crate::{
    commands::{self, environment},
    desktop,
};

#[derive(Debug, Parser)]
#[command(name = "oven", about = env!("CARGO_PKG_DESCRIPTION"))]
#[command(version = concat!(env!("CARGO_PKG_VERSION"), " (",
        env!("GIT_HASH"), " ", env!("GIT_COMMIT_DATE"), " ", env!("BUILD_TARGET"), ")"))]
pub struct Cli {
    /// Tell oven to use the specified directory as its workspace root
    #[arg(long = "cd", short = 'C', default_value = ".", global = true)]
    dir: PathBuf,

    #[command(flatten)]
    session_args: SessionArgs,

    /// Run a one-shot query and exit
    #[arg(long, short = 'Q', value_name = "QUERY")]
    query: Option<String>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Inspect, change or revoke the saved choice for this directory
    Environment {
        #[arg(value_enum, default_value = "show")]
        action: environment::Action,
    },
    /// Inspect this build's local server without starting it
    ServerStatus {
        /// Print one JSON object. Missing activity counts are unknown.
        #[arg(long)]
        json: bool,
    },
    /// Stop this build's background server only if it is idle
    StopServer,
    #[cfg(windows)]
    #[command(hide = true)]
    PrepareInstall { directory: PathBuf },
    /// Open a workspace in Oven Desktop
    #[command(long_flag = "desktop")]
    Desktop,
    /// Start an interactive terminal session (default)
    #[command(long_flag = "tui")]
    Tui(SessionArgs),
    #[command(flatten)]
    Manage(commands::Command),
}

#[derive(Debug, Args)]
struct SessionArgs {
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

impl SessionArgs {
    fn requested(&self) -> bool {
        self.session.is_some() || self.r#continue || self.amnesia
    }
}

impl Cli {
    /// The session id to use: an explicit `--session` wins; otherwise
    /// `--continue` resumes the most recent session recorded for the
    /// workspace root.
    async fn resolve_session_id(&self, root: &Path) -> Option<String> {
        if let Some(id) = self.session_args.session.as_deref() {
            return Some(id.to_string());
        }
        if !self.session_args.r#continue {
            return None;
        }
        if let Some(id) = oven_client::latest(root).await {
            return Some(id);
        }
        let dir = dirs::sessions_dir()?;
        match session::recent_session_id(&dir, root).await {
            Ok(id) => id,
            Err(e) => {
                eprintln!("warning: resolving recent session: {e}");
                None
            }
        }
    }

    async fn load_memory(&self, builder: &mut AppBuilder) {
        if !self.session_args.amnesia {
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

    async fn interactive(&self) -> ExitCode {
        let project = match environment::enter(&self.dir).await {
            Ok(Some(project)) => project,
            Ok(None) => return ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("error: {error}");
                return ExitCode::FAILURE;
            }
        };
        if matches!(project, environment::Opening::Saved(_)) {
            log::init();
        }
        tracing::info!(
            headless = false,
            amnesia = self.session_args.amnesia,
            "oven starting"
        );
        let session = self.resolve_session_id(project.path()).await;
        let environment = match project.environment(&self.dir) {
            Ok(environment) => environment,
            Err(error) => {
                eprintln!("error: {error}");
                return ExitCode::FAILURE;
            }
        };
        let app = match oven_client::open_interactive(
            project.path(),
            session.as_deref(),
            self.session_args.amnesia,
            environment,
        )
        .await
        {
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
        if self.command.is_some() && self.query.is_some() {
            eprintln!("error: --query cannot be combined with a subcommand");
            return ExitCode::from(2);
        }

        if !matches!(
            self.command,
            Some(Command::Manage(_) | Command::ServerStatus { .. } | Command::StopServer)
        ) && !self.dir.is_dir()
        {
            eprintln!("error: not a workspace directory: {:?}", self.dir);
            return ExitCode::from(2);
        }

        match self.command.take() {
            Some(Command::Environment { action }) => return environment::run(&self.dir, action),
            Some(Command::Manage(command)) => return self.terminal(Some(command)),
            Some(Command::ServerStatus { json }) => return server::status(json),
            Some(Command::StopServer) => return server::stop(),
            #[cfg(windows)]
            Some(Command::PrepareInstall { directory }) => return prepare_install(directory),
            Some(Command::Desktop) => {
                if self.session_args.requested() {
                    eprintln!(
                        "error: --session, OVEN_SESSION, --continue and --amnesia require oven tui"
                    );
                    return ExitCode::from(2);
                }
                return desktop::launch(&self.dir);
            }
            Some(Command::Tui(args)) => {
                self.session_args.session = args.session.or(self.session_args.session);
                self.session_args.r#continue |= args.r#continue;
                self.session_args.amnesia |= args.amnesia;
                if self.session_args.session.is_some() && self.session_args.r#continue {
                    eprintln!("error: --session conflicts with --continue");
                    return ExitCode::from(2);
                }
            }
            None => {}
        }
        self.terminal(None)
    }

    #[tokio::main(flavor = "current_thread")]
    async fn terminal(&self, command: Option<commands::Command>) -> ExitCode {
        if command.is_some() || self.query.is_some() {
            log::init();
        }
        let code = if let Some(command) = command {
            commands::run(&command, &self.dir).await
        } else {
            match self.query.as_deref() {
                Some(prompt) => {
                    tracing::info!(root = %oven_host::display_path(&self.dir), headless = true, amnesia = self.session_args.amnesia, "oven starting");
                    self.headless(prompt.trim()).await
                }
                None if io::stdin().is_terminal() && io::stdout().is_terminal() => {
                    self.interactive().await
                }
                None => {
                    eprintln!(
                        "error: the TUI requires a terminal on stdin and stdout. Use oven -Q QUERY or oven desktop"
                    );
                    ExitCode::from(2)
                }
            }
        };
        log::shutdown();
        code
    }
}

#[cfg(windows)]
#[tokio::main(flavor = "current_thread")]
async fn prepare_install(directory: PathBuf) -> ExitCode {
    match oven_client::upgrade::prepare(&directory).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => ExitCode::from(reason as u8),
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[test]
    fn workspace_paths_require_cd() {
        for args in [
            &["oven", "."][..],
            &["oven", "some-directory"],
            &["oven", "tui", "."],
            &["oven", "desktop", "."],
            &["oven", "--desktop", "."],
        ] {
            assert!(Cli::try_parse_from(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn desktop_accepts_cd_before_or_after_the_command() {
        for args in [
            ["oven", "desktop", "-C", "项目 with space"],
            ["oven", "--cd", "项目 with space", "desktop"],
        ] {
            let cli = Cli::try_parse_from(args).unwrap();
            assert!(matches!(cli.command, Some(Command::Desktop)));
            assert_eq!(cli.dir, PathBuf::from("项目 with space"));
        }
    }

    #[test]
    fn trace_mode_is_no_longer_a_launch_option() {
        assert!(Cli::try_parse_from(["oven", "--trace", "full"]).is_err());
    }
}
