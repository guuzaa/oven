//! Native packaging checks run only on a disposable desktop runner.
#![cfg(any(target_os = "macos", windows))]
mod package;
#[path = "common/process.rs"]
mod process;

const EXE: &str = env!("CARGO_BIN_EXE_oven-desktop");
