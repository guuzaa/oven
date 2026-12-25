mod e2e;

use clap::Parser;
use std::process::ExitCode;

/// Development tasks for the Oven workspace.
#[derive(Parser)]
#[command(bin_name = "cargo xtask")]
enum Task {
    /// Run the Desktop and TUI end-to-end scenarios.
    #[command(name = "e2e")]
    E2e(e2e::Options),
}

fn main() -> ExitCode {
    match Task::parse() {
        Task::E2e(options) => options.run(),
    }
}
