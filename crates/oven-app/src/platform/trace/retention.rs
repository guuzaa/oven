use super::{TraceError, io, list_traces, reader::find_trace, trace_path};
use std::path::Path;
use std::time::Duration;
use tokio::fs;

/// Removes the trace of a run.
pub async fn remove_trace(root: &Path, id: &str) -> Result<(), TraceError> {
    let path = find_trace(root, id).await?;
    let _guard = lock_closed(&path)
        .await?
        .ok_or_else(|| TraceError::Active { id: id.to_owned() })?;
    fs::remove_file(&path).await.map_err(|e| io(&path, e))
}

/// Removes the traces that are not worth keeping, and says how many went.
///
/// `keep` keeps the newest traces and drops the rest; zero keeps none of
/// them. `older_than` drops the traces that were last written longer ago
/// than that.
pub async fn prune_traces(
    root: &Path,
    keep: Option<usize>,
    older_than: Option<Duration>,
) -> Result<usize, TraceError> {
    prune_closed(root, keep, older_than, None, 0).await
}

// The writer holds a shared lock from before publication until close. Acquire
// the exclusive lock before counting a file toward retention or deleting it.
async fn lock_closed(path: &Path) -> Result<Option<std::fs::File>, TraceError> {
    let file = match fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .await
    {
        Ok(file) => file.into_std().await,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io(path, e)),
    };
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(io(path, e)),
    }
}

/// Serialize automatic cleanup before releasing the writer lock. Two writers
/// closing together with keep=1 must never each remove the other's file.
pub(super) async fn cleanup_guard(root: &Path) -> std::io::Result<std::fs::File> {
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(super::trace_dir(root).join(".prune.lock"))
        .await?
        .into_std()
        .await;
    // Avoid blocking runtime or filesystem workers while a peer prunes.
    for _ in 0..100 {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::WouldBlock) => {
                tokio::time::sleep(Duration::from_millis(10)).await
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(e),
        }
    }
    Err(std::io::ErrorKind::TimedOut.into())
}

pub(super) async fn prune_closed(
    root: &Path,
    keep: Option<usize>,
    older_than: Option<Duration>,
    current: Option<&str>,
    max_bytes: u64,
) -> Result<usize, TraceError> {
    let mut traces = list_traces(root).await?;
    if let Some(id) = current {
        traces.sort_by_key(|trace| trace.id != id);
    }
    let mut count = 0;
    let mut bytes = 0u64;
    let mut removed = 0;
    for trace in traces {
        let path = trace_path(root, &trace.id);
        let Some(_guard) = lock_closed(&path).await? else {
            continue;
        };
        let too_old = older_than.is_some_and(|age| {
            trace
                .modified
                .is_some_and(|m| m.elapsed().unwrap_or_default() > age)
        });
        bytes = bytes.saturating_add(trace.bytes);
        let over_budget = max_bytes > 0 && count > 0 && bytes > max_bytes;
        if too_old || keep.is_some_and(|limit| count >= limit) || over_budget {
            fs::remove_file(&path).await.map_err(|e| io(&path, e))?;
            removed += 1;
        }
        count += 1;
    }
    Ok(removed)
}
