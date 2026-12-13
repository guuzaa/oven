//! `oven mem`: list, show, remove and edit saved memories.

mod edit;

use std::path::Path;
use std::process::ExitCode;

use clap::{Args as ClapArgs, Subcommand};
use oven_app::AppError;
use oven_app::memory;

use crate::commands::report;

#[derive(Debug, ClapArgs)]
pub(crate) struct Args {
    #[command(subcommand)]
    command: MemCommand,
}

#[derive(Debug, Subcommand)]
enum MemCommand {
    /// List saved memories, newest first
    Ls,
    /// Prioritize a memory in future catalogs
    Pin(RefArg),
    /// Remove catalog priority
    Unpin(RefArg),
    /// Show recall counts, age and pins
    Stats,
    /// Retire a memory, optionally pointing to its replacement in this scope
    Deprecate {
        #[arg(value_name = "REF")]
        memory_ref: String,
        #[arg(long, value_name = "REF")]
        by: Option<String>,
    },
    /// List facts due for review (legacy notes default to 90 days)
    Stale {
        /// Override review dates with a minimum file age in days
        #[arg(long)]
        days: Option<u64>,
        /// Permanently delete matching unpinned facts in both workspace and user scopes
        #[arg(short = 'd', long)]
        delete: bool,
    },
    /// Show one memory
    Show(RefArg),
    /// Remove one memory
    #[command(visible_alias = "delete")]
    Rm(RefArg),
    /// Open one memory in $VISUAL or $EDITOR
    Edit(RefArg),
}

/// The memory a subcommand acts on.
#[derive(Debug, ClapArgs)]
pub(crate) struct RefArg {
    /// `workspace/<id>`, `user/<id>`, or a bare id when it is unique
    #[arg(value_name = "REF")]
    pub(crate) memory_ref: String,
}

pub(crate) async fn run(args: &Args, root: &Path) -> ExitCode {
    report(execute(args, root).await)
}

async fn execute(args: &Args, root: &Path) -> Result<String, AppError> {
    let store = memory::open(root).await;
    match &args.command {
        MemCommand::Pin(r) => memory::pin(&store, &r.memory_ref, true).await,
        MemCommand::Unpin(r) => memory::pin(&store, &r.memory_ref, false).await,
        MemCommand::Stats => Ok(memory::stats(&store)),
        MemCommand::Deprecate { memory_ref, by } => {
            memory::deprecate(&store, memory_ref, by.as_deref()).await
        }
        MemCommand::Stale { days, delete } => memory::stale(&store, *days, *delete).await,
        MemCommand::Ls => Ok(memory::list(&store).await),
        MemCommand::Show(reference) => memory::show(&store, &reference.memory_ref).await,
        MemCommand::Rm(reference) => memory::remove(&store, &reference.memory_ref).await,
        MemCommand::Edit(reference) => edit::run(&store, reference).await,
    }
}
