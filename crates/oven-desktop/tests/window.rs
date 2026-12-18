//! Run each scenario in a separate process with an isolated home.
mod common;
#[cfg(any(target_os = "macos", windows))]
mod package;

use common::{Fixture, first_chat};
use std::path::Path;

const EXE: &str = env!("CARGO_BIN_EXE_oven-desktop");

#[tokio::test]
async fn headless_first_chat() -> anyhow::Result<()> {
    first_chat(Path::new(EXE)).await
}

#[tokio::test]
async fn restore_session_memory_and_handoff() -> anyhow::Result<()> {
    // Given a format-2 conversation and a project note.
    let fixture = Fixture::new()?;

    // When the session is restored and handed off to a new chat.
    fixture.check(Path::new(EXE), "--check-upgrade").await?;

    // Then the original history and saved language are unchanged.
    fixture.verify()
}

#[tokio::test]
async fn settings_and_extensions() -> anyhow::Result<()> {
    // Given an isolated home with default preferences.
    let fixture = Fixture::new()?;

    // When editing settings and trying an invalid MCP server.
    fixture.check(Path::new(EXE), "--settings").await?;

    // Then navigation leaves saved history and language intact.
    fixture.verify()
}

#[tokio::test]
async fn invalid_project_fails_to_open() -> anyhow::Result<()> {
    Fixture::new()?.reject_invalid(Path::new(EXE)).await
}

#[cfg(feature = "render-bench")]
#[tokio::test]
async fn benchmark_scenes_complete_without_native_rendering() -> anyhow::Result<()> {
    // Given the same history and note count used for native measurements.
    let fixture = Fixture::new()?;
    fixture.seed_benchmark_notes()?;

    // When every scene has been sampled in a virtual window.
    fixture.check(Path::new(EXE), "--bench-scenes").await?;

    // Then the fixture is unchanged.
    fixture.verify()
}
