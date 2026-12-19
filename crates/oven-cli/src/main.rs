mod cli;
mod commands;

use clap::Parser;
use cli::Cli;
use std::process::ExitCode;

fn main() -> ExitCode {
    oven_app::init_plugin_processes();
    run()
}

#[tokio::main]
async fn run() -> ExitCode {
    Cli::parse().run().await
}
