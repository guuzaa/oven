#![cfg_attr(windows, windows_subsystem = "windows")]
mod desktop;
mod i18n;
mod launch;
mod model;
mod runtime;
mod ui;

use desktop::Desktop;
#[cfg(test)]
use launch::minimum_size;
use std::path::PathBuf;

fn main() -> anyhow::Result<()> {
    oven_app::init_plugin_processes();
    oven_server::init();
    let started = std::time::Instant::now();
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    let (workspace, check) = if first.as_deref() == Some(std::ffi::OsStr::new("--window-check")) {
        let workspace = args.next().map(PathBuf::from).filter(|p| p.is_dir());
        anyhow::ensure!(
            workspace.is_some(),
            "desktop check requires a workspace directory"
        );
        (
            workspace,
            Some(launch::Check {
                start: |_, _, _| {},
                advance: |desktop, _, _| desktop.workspace_ready(),
            }),
        )
    } else {
        (first.map(PathBuf::from), None)
    };
    launch::run(
        workspace.map(std::path::absolute).transpose()?,
        check,
        started,
    )?;
    // The Desktop registration belongs to the runtime dropped by launch::run.
    #[cfg(windows)]
    Desktop::stop_server_if_requested();
    Ok(())
}
