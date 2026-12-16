//! Native checks run sequentially so windows never compete for keyboard focus.
mod common;
#[cfg(any(target_os = "macos", windows))]
mod package;

use common::{Fixture, first_chat};
use std::path::Path;

const EXE: &str = env!("CARGO_BIN_EXE_oven-desktop");

#[tokio::test]
async fn native_window() -> anyhow::Result<()> {
    let executable = Path::new(EXE);
    first_chat(executable).await?;
    let fixture = Fixture::new()?;
    fixture.check(executable, true).await?;
    fixture.verify()
}
