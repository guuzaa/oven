//! Run traces share the application event stream. Each run owns one JSONL
//! file. The writer flushes at turn boundaries and on orderly shutdown.
//! A turn context records session changes and links children to their calls.
mod projection;
mod reader;
mod retention;
mod skeleton;
mod stats;
#[cfg(test)]
mod tests;
mod writer;

pub use projection::project;
pub use reader::{
    Trace, TraceSummary, list_traces, read_session, read_session_trace, read_trace,
    session_matches, traces_of_session,
};
pub use retention::{prune_traces, remove_trace};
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
/// How many traces a workspace keeps: the newest ones, the older ones go.
pub const DEFAULT_KEEP: usize = 20;
/// Soft limit on closed files. Always keep the most recent run.
pub const DEFAULT_MAX_MB: u64 = 128;
#[derive(Debug, Error)]
pub enum TraceError {
    #[error("trace: {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("trace: {path}:{line}: {source}")]
    Parse {
        path: PathBuf,
        line: usize,
        #[source]
        source: serde_json::Error,
    },
    #[error(
        "trace: {path}: the file was written by a newer oven: format {version}, this build reads {}",
        TRACE_FORMAT_VERSION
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

/// How a workspace keeps its traces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TraceSettings {
    /// What the trace of a run keeps.
    pub mode: TraceMode,
    /// How many traces a workspace keeps. Zero keeps them all.
    pub keep: usize,
    /// Soft size limit in MiB. Zero disables the size limit.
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

/// Where the traces of a workspace live.
pub fn trace_dir(root: &Path) -> PathBuf {
    root.join(".oven").join("trace")
}

/// Where the trace of one run lives.
pub fn trace_path(root: &Path, id: &str) -> PathBuf {
    trace_dir(root).join(format!("{id}.jsonl"))
}

/// A run of the agent, and the trace it writes.
///
/// It is the first line of the trace file, so a file read on its own says
/// which run it belongs to.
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
        /// The id of the run: the name of its file.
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
