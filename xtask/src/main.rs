mod build;
mod ci;
mod e2e;

use clap::{Args, Parser};
use std::{
    env,
    ffi::OsStr,
    io,
    path::Path,
    process::{Command, ExitCode},
};

/// Development tasks for the Oven workspace.
#[derive(Parser)]
#[command(bin_name = "cargo xtask")]
enum Task {
    /// Build both clients or select one.
    Build(build::Options),
    /// Run the host CI checks or select individual checks.
    Ci {
        /// Checks to run in order. Packaging is opt-in.
        #[arg(value_enum)]
        checks: Vec<ci::Check>,
    },
    /// Run the Desktop and TUI end-to-end scenarios.
    #[command(name = "e2e")]
    E2e(e2e::Options),
}

#[derive(Args)]
struct Clients {
    /// Select only Oven Desktop.
    #[arg(long, conflicts_with = "tui")]
    desktop: bool,
    /// Select only the terminal client (oven).
    #[arg(long)]
    tui: bool,
}

fn main() -> ExitCode {
    let result = match Task::parse() {
        Task::Build(options) => options.run(),
        Task::Ci { checks } => ci::run(&checks),
        Task::E2e(options) => return options.run(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xtask: {error}");
            ExitCode::FAILURE
        }
    }
}

fn command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    command.current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join(".."));
    command
}

fn cargo(action: &str) -> Command {
    let mut cargo = command(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cargo.arg(action);
    if action != "fmt" {
        cargo.arg("--locked");
    }
    cargo
}

fn execute(command: &mut Command) -> io::Result<()> {
    let path = Path::new(command.get_program());
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .display()
        .to_string();
    eprint!("\n$ {name}");
    for arg in command.get_args() {
        eprint!(" {}", arg.display());
    }
    eprintln!();
    let status = command.status()?;
    if !status.success() {
        return Err(io::Error::other(format!("{name} failed with {status}")));
    }
    Ok(())
}
