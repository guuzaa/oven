mod batch;
mod command;
mod decode;
mod diff;
pub mod environment;
mod filesystem;
mod frontmatter;
mod http;
pub use http::public_get_origin;
pub use oven_sandbox::files::{
    Expected as GuardedVersion, Root as GuardedRoot, digest as guarded_digest, file_id,
    protected as protected_component,
};
mod guarded;
mod matching;
mod paths;
mod read_range;
mod rotate;
mod search;
mod time;
mod walk;
mod workspace;
#[cfg(windows)]
pub use oven_sandbox::container_ui_enabled;
pub use oven_sandbox::{probe as probe_mxc, status as mxc_status, unsupported as mxc_unsupported};

pub use command::{CommandError, CommandOutput, run_shell_command};
pub use decode::decode_command_output;
pub use diff::{changed_lines, numbered};
pub use filesystem::{PathError, create_atomic, resolve_within, write, write_atomic};
pub use frontmatter::split_frontmatter;
pub use paths::{display_path, project_relative, shell_path};
pub use rotate::{LOG_DROPPED_LINES, LOG_FLUSH_FAILED, LOG_MAX_BYTES, LOG_MAX_FILES, RotatingFile};
pub use time::{as_ms, monotonic_ms, now_ms};
pub use walk::{WalkEntry, WalkError, walk_all, walk_all_stream, walk_dir, walk_dir_stream};

pub use filesystem::{lock_update, update_guard};
pub use workspace::{Access, Execution, Operation, Services, Workspace};
