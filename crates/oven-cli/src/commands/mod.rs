//! CLI subcommands: configuration a user manages without starting the TUI.
//! Reading and writing config is `oven-app`'s; what lives here is the asking.

pub(crate) mod environment;
pub(crate) mod mem;
pub(crate) mod model;
mod prompt;
mod ptc;
mod secret;
mod style;
pub(crate) mod trace;

use clap::Subcommand;
use std::path::Path;
use std::process::ExitCode;

use oven_app::AppError;

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Inspect PTC isolation or change the user preference in a local terminal
    Ptc {
        #[arg(value_enum, default_value = "status")]
        choice: ptc::Choice,
    },
    /// List, add and remove provider models
    Model(model::Args),
    /// List, show, remove and edit saved memories
    Mem(mem::Args),
    /// Inspect saved execution history
    Trace(trace::Args),
    /// Show recorded token usage by model
    Usage {
        /// Rolling period (7, 30 or 365 days) or all retained history
        #[arg(default_value = "all", value_parser = ["week", "month", "year", "all"])]
        period: String,
    },
}

pub(crate) async fn run(command: &Command, root: &Path) -> ExitCode {
    match command {
        Command::Ptc { choice } => ptc::run(*choice),
        Command::Model(args) => model::run(args, root).await,
        Command::Mem(args) => mem::run(args, root).await,
        Command::Usage { period } => report(oven_app::trace::usage_report(period).await),
        Command::Trace(args) => trace::run(args, root).await,
    }
}

/// Prints what a command has to say and gives the shell its exit code.
pub(crate) fn report(result: Result<String, AppError>) -> ExitCode {
    match result {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
