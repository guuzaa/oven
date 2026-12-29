use std::sync::OnceLock;

use oven_host::{LOG_DROPPED_LINES, LOG_FLUSH_FAILED, RotatingFile};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer, filter::filter_fn, fmt::writer::OptionalWriter};

use crate::platform::dirs;

const LOG_FILE_NAME: &str = "oven.log";
const SERVER_LOG_FILE_NAME: &str = "oven-server.log";
const OVEN_LOG_ENV: &str = "OVEN_LOG";
const RUST_LOG_ENV: &str = "RUST_LOG";
const DEFAULT_LOG_FILTER: &str = "info";
const LOG_HOME_MISSING: &str = "warning: logging: home directory not found";
const LOG_OPEN_FAILED: &str = "warning: logging:";

static LOG_HANDLE: OnceLock<Option<RotatingFile>> = OnceLock::new();

fn open(name: &str) -> Option<RotatingFile> {
    let Some(dir) = dirs::logs_dir() else {
        eprintln!("{LOG_HOME_MISSING}");
        return None;
    };
    dirs::create_private_dir(&dir)
        .and_then(|()| RotatingFile::open(dir.join(name)))
        .inspect_err(|error| eprintln!("{LOG_OPEN_FAILED} {error}"))
        .ok()
}

/// The server has no CLI subscriber. Allow only structured diagnostics and
/// their context, and start the rotating writer only on the first failure.
pub fn init_server() {
    let layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(|| {
            OptionalWriter::from(
                LOG_HANDLE
                    .get_or_init(|| open(SERVER_LOG_FILE_NAME))
                    .clone(),
            )
        })
        .with_filter(filter_fn(|meta| {
            if meta.is_span() {
                matches!(meta.name(), "session" | "agent.turn")
            } else {
                meta.target() == "oven_llm::stream"
            }
        }));
    let _ = tracing_subscriber::registry().with(layer).try_init();
}

pub fn init() {
    let Some(file) = open(LOG_FILE_NAME) else {
        return;
    };
    let installed = file.clone();
    let initialized = tracing_subscriber::registry()
        .with(log_filter())
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_target(true)
                .with_writer(move || file.clone()),
        )
        .try_init();
    if initialized.is_ok() {
        let _ = LOG_HANDLE.set(Some(installed));
    } else {
        let _ = installed.shutdown();
    }
}

pub fn shutdown() {
    let Some(Some(file)) = LOG_HANDLE.get() else {
        return;
    };
    if let Err(error) = file.sync() {
        eprintln!("{LOG_FLUSH_FAILED} {error}");
    }
    let dropped = file.dropped();
    if dropped > 0 {
        eprintln!("{LOG_DROPPED_LINES} {dropped}");
    }
    let _ = file.shutdown();
}

fn log_filter() -> EnvFilter {
    let spec = std::env::var(OVEN_LOG_ENV)
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var(RUST_LOG_ENV).ok().filter(|s| !s.is_empty()));
    match spec {
        Some(spec) => {
            EnvFilter::try_new(spec).unwrap_or_else(|_| EnvFilter::new(DEFAULT_LOG_FILTER))
        }
        None => EnvFilter::new(DEFAULT_LOG_FILTER),
    }
}
