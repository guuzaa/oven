//! Cargo passes --bench to the controller. The Python sampler seeds a disposable
//! workspace and relaunches this executable once per native measurement.
#![allow(dead_code, unused_imports)] // Cargo also enables cfg(test) for harness-free benches.
#[path = "../src/desktop/mod.rs"]
mod desktop;
#[path = "../src/i18n.rs"]
mod i18n;
#[path = "../src/launch.rs"]
mod launch;
#[path = "../src/model/mod.rs"]
mod model;
#[path = "../src/runtime/mod.rs"]
mod runtime;
#[path = "../src/ui/mod.rs"]
mod ui;

use desktop::{Desktop, render_bench};
use launch::minimum_size;
use std::{path::PathBuf, process::Command, time::Instant};

fn main() -> anyhow::Result<()> {
    oven_app::init_plugin_processes();
    let started = Instant::now();
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    // Cargo appends --bench after user-supplied options.
    if args.last().is_some_and(|arg| arg == "--bench") {
        args.pop();
        let sampler =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("benches/render/render_check.py");
        let status = Command::new(if cfg!(windows) { "python" } else { "python3" })
            .arg("-B")
            .arg(sampler)
            .arg(std::env::current_exe()?)
            .args(args)
            .status()?;
        anyhow::ensure!(status.success(), "render measurements failed ({status})");
        return Ok(());
    }
    // cargo test --all-targets must not open a native window.
    if args.first().is_none_or(|arg| arg != "--render-bench") {
        return Ok(());
    }
    anyhow::ensure!(args.len() == 2, "expected a benchmark project");
    let project = args.pop().map(PathBuf::from).filter(|p| p.is_dir());
    anyhow::ensure!(project.is_some(), "missing benchmark project");
    let check = launch::Check {
        start: |desktop, started, phases| {
            let [setup, platform, prefs, window] = phases.map(|p| p.as_micros());
            eprintln!("launch {setup} {platform} {prefs} {window}");
            desktop.render_check = Some(render_bench::RenderCheck::new(started));
        },
        advance: render_bench::advance,
    };
    launch::run(project, Some(check), started)
}
