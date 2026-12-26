//! Session histories share the application event stream. Each session owns one JSONL
//! file. The writer flushes at turn boundaries and on orderly shutdown.
//! A turn context records session changes and links children to their calls.
mod history;
mod projection;
mod reader;
mod retention;
mod skeleton;
mod stats;
#[cfg(test)]
mod tests;
mod usage;
mod writer;
pub(crate) use usage::usage_context;
pub use usage::{ModelUsage, UsageInterval, UsageSummary, usage_report, usage_summaries};

pub use history::{catalog, history_run, migrate_session, read_session, remove_history_run};
pub use projection::project;
pub use reader::{Trace, TraceSummary, list_traces, read_trace, session_matches};
pub use retention::{prune_traces, remove_trace, try_lock_temporary};
pub use skeleton::skeleton;
pub use stats::TraceStats;
pub use writer::TraceWriter;

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use thiserror::Error;

/// How many characters a run id has: short enough to type, long enough to
/// be a name of its own.
const RUN_ID_LEN: usize = 12;
/// Which shape of the trace file this build writes, and the newest one it
/// reads.
pub const TRACE_FORMAT_VERSION: u32 = 2;
/// Default retention for temporary runs without sessions.
pub const DEFAULT_KEEP: usize = 20;
/// Soft limit on closed files. Always keep the most recent run.
pub const DEFAULT_MAX_MB: u64 = 128;
#[derive(Debug, Error)]
pub enum TraceError {
    #[error("trace: {display}: {source}", display = oven_host::display_path(.path))]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("trace: {display}:{line}: {source}", display = oven_host::display_path(.path))]
    Parse {
        path: PathBuf,
        line: usize,
        #[source]
        source: serde_json::Error,
    },
    #[error(
        "trace: {display}: the file was written by a newer oven: format {version}, this build reads {}",
        TRACE_FORMAT_VERSION, display = oven_host::display_path(.path)
    )]
    NewerFormat { path: PathBuf, version: u32 },
    #[error("trace: '{id}' is not a plain name")]
    BadId { id: String },
    #[error("trace: run {id} is still active")]
    Active { id: String },
    #[error("trace: ambiguous session '{session}', use a longer id")]
    AmbiguousSession { session: String },
    #[error("trace: no run named '{id}'")]
    NoSuchTrace { id: String },
    #[error("trace: '{id}' names more than one run: {candidates}")]
    AmbiguousTrace { id: String, candidates: String },
}

fn io(path: &Path, source: std::io::Error) -> TraceError {
    TraceError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// What the trace of a run keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TraceMode {
    /// No trace at all: the run leaves no file behind.
    Quiet,
    /// The shape of the run: what happened, when, and how it ended.
    ///
    /// Excludes free text, tool arguments and output.
    Skeleton,
    /// Everything the run said, as it said it.
    Full,
}

/// Execution history settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TraceSettings {
    /// What the trace of a run keeps.
    pub mode: TraceMode,
    /// Temporary runs to keep. Zero disables automatic cleanup.
    pub keep: usize,
    /// Soft size limit for temporary runs in MiB. Zero disables the size limit.
    pub max_mb: u64,
}

impl Default for TraceSettings {
    fn default() -> Self {
        Self {
            mode: TraceMode::Skeleton,
            keep: DEFAULT_KEEP,
            max_mb: DEFAULT_MAX_MB,
        }
    }
}

/// Path to a session history or a temporary run within its directory.
pub fn trace_path(root: &Path, id: &str) -> PathBuf {
    root.join(format!("{id}.jsonl"))
}

/// A run of the agent, and the trace it writes.
///
/// Each block begins with this header to identify its run and session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TraceRun {
    /// One run of the agent: the trace of one invocation.
    Run {
        /// Which shape of the trace file this is. A header written before
        /// the format named its version reads as 0 and is read as it
        /// stands; one from a newer oven is refused with its version
        /// rather than misread.
        #[serde(default)]
        version: u32,
        /// Run identifier within the history.
        id: String,
        /// The session the run belonged to, when it belonged to one.
        session_id: Option<String>,
        /// When the run started, in Unix milliseconds.
        started_at: u64,
    },
}

impl TraceRun {
    /// Which shape of the trace file this is.
    pub fn version(&self) -> u32 {
        match self {
            TraceRun::Run { version, .. } => *version,
        }
    }

    /// The id of the run.
    pub fn id(&self) -> &str {
        match self {
            TraceRun::Run { id, .. } => id,
        }
    }

    /// The session the run belonged to, when it belonged to one.
    pub fn session_id(&self) -> Option<&str> {
        match self {
            TraceRun::Run { session_id, .. } => session_id.as_deref(),
        }
    }

    /// When the run started, in Unix milliseconds.
    pub fn started_at(&self) -> u64 {
        match self {
            TraceRun::Run { started_at, .. } => *started_at,
        }
    }
}

/// Starts the trace of a run: what the run is called.
pub fn start(session_id: Option<&str>) -> TraceRun {
    TraceRun::Run {
        version: TRACE_FORMAT_VERSION,
        id: new_run_id(),
        session_id: session_id.map(str::to_owned),
        started_at: oven_host::now_ms(),
    }
}

/// A name for a run: random, so two runs never share one.
fn new_run_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..RUN_ID_LEN].to_owned()
}
