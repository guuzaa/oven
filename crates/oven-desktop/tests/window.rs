//! Run each scenario in a separate process with an isolated home.
mod common;
#[cfg(any(target_os = "macos", windows))]
mod package;

use common::{Driver, Fixture, first_chat};
use std::path::Path;

const EXE: &str = env!("CARGO_BIN_EXE_oven-desktop");

#[tokio::test]
async fn headless_first_chat() -> anyhow::Result<()> {
    first_chat(Driver::Headless, Path::new(EXE)).await
}

#[tokio::test]
async fn headless_project() -> anyhow::Result<()> {
    let executable = Path::new(EXE);
    let fixture = Fixture::new()?;
    fixture.check(Driver::Headless, executable, true).await?;
    fixture.verify()
}
