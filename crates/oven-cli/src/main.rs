mod cli;
mod commands;
mod desktop;

use clap::Parser;
use cli::Cli;
use std::process::ExitCode;

fn main() -> ExitCode {
    oven_app::init_plugin_processes();
    oven_server::init();
    Cli::parse().run()
}
