use super::{TraceError, io, list_traces, reader::find_trace, trace_path};
use std::path::{Path, PathBuf};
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

// Windows enforces shared locks even against writes by the lock owner.
// Keep the writer's lock off the JSONL file so readers can follow a live run.
pub(super) struct ActiveRun {
    path: PathBuf,
    _lock: std::fs::File,
}

impl ActiveRun {
    pub(super) async fn acquire(trace: &Path) -> std::io::Result<Self> {
        Self::lock_marker(trace, true).await
    }

    async fn lock_marker(trace: &Path, create: bool) -> std::io::Result<Self> {
        let path = trace.with_extension("lock");
        // Even if the caller is cancelled during open, the worker finishes
        // constructing the guard and drops it with the unclaimed result.
        tokio::task::spawn_blocking(move || {
            let file = std::fs::OpenOptions::new()
                .create(create)
                .truncate(false)
                .read(true)
                .write(true)
                .open(&path)?;
            file.try_lock()?;
            Ok(Self { path, _lock: file })
        })
        .await?
    }
}

impl Drop for ActiveRun {
    fn drop(&mut self) {
        // Unlink while locked. A crash or failed unlink leaves an unlocked
        // marker, which the next cleanup can reclaim.
        let _ = std::fs::remove_file(&self.path);
    }
}

// A writer takes its lock before publishing the trace. Check the lock,
// not just the marker's existence, before counting or deleting the file.
async fn lock_closed(path: &Path) -> Result<Option<std::fs::File>, TraceError> {
    match ActiveRun::lock_marker(path, false).await {
        Ok(stale) => drop(stale),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(None),
        Err(e) => return Err(io(&path.with_extension("lock"), e)),
    }
    // Serialize competing removals and respect older writers that locked
    // the data file itself.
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
    try_lock_data(file).map_err(|e| io(path, e))
}

/// Serialize automatic cleanup before releasing the writer lock. Two writers
/// closing together with keep=1 must never each remove the other's file.
pub(super) async fn cleanup_guard(root: &Path) -> std::io::Result<std::fs::File> {
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join(".prune.lock"))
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

fn generated_id(id: &str) -> bool {
    id.len() == super::RUN_ID_LEN && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// For a plain file in traces/runs, reserve a completed run without reclaiming
/// stale markers during a read-only storage scan. Hold the guard through unlink.
pub fn try_lock_temporary(path: &Path) -> std::io::Result<Option<std::fs::File>> {
    use std::fs;
    if path.extension().is_none_or(|ext| ext != "jsonl")
        || !path
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(generated_id)
    {
        return Ok(None);
    }
    match fs::symlink_metadata(path.with_extension("lock")) {
        Ok(_) => return Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let file = fs::File::options().read(true).write(true).open(path)?;
    try_lock_data(file)
}

fn try_lock_data(file: std::fs::File) -> std::io::Result<Option<std::fs::File>> {
    use std::fs;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(e)) => Err(e),
    }
}

// A process can die before publishing its JSONL. Only reclaim files named
// after generated run IDs, never the directory's .prune.lock or session locks.
const ORPHAN_GRACE: Duration = Duration::from_secs(3600);

fn reclaim_orphans(root: &Path) -> std::io::Result<()> {
    let entries = match std::fs::read_dir(root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    for entry in entries {
        let path = entry?.path();
        if !matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("lock" | "pending")
        ) {
            continue;
        }
        let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if !generated_id(id) {
            continue;
        }
        if let Err(error) = reclaim_run(&path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(%error, path = %oven_host::display_path(&path), "could not clean up temporary trace files");
        }
    }
    Ok(())
}

fn reclaim_run(path: &Path) -> std::io::Result<()> {
    use std::fs;
    let trace = path.with_extension("jsonl");
    if trace.try_exists()? {
        return Ok(());
    }
    // Hold both locks until removal. A young or busy file protects its peer.
    let mut guards = Vec::new();
    for ext in ["lock", "pending"] {
        let file_path = path.with_extension(ext);
        let meta = match fs::symlink_metadata(&file_path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            result => result?,
        };
        if !meta.is_file() || meta.modified()?.elapsed().unwrap_or_default() < ORPHAN_GRACE {
            return Ok(());
        }
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&file_path)?;
        match file.try_lock() {
            Ok(()) => guards.push((file_path, file)),
            Err(fs::TryLockError::WouldBlock) => return Ok(()),
            Err(fs::TryLockError::Error(e)) => return Err(e),
        }
    }
    if !trace.try_exists()? {
        for (file_path, _) in guards.iter().rev() {
            fs::remove_file(file_path)?;
        }
    }
    Ok(())
}

pub(super) async fn prune_closed(
    root: &Path,
    keep: Option<usize>,
    older_than: Option<Duration>,
    current: Option<&str>,
    max_bytes: u64,
) -> Result<usize, TraceError> {
    let dir = root.to_owned();
    tokio::task::spawn_blocking(move || reclaim_orphans(&dir))
        .await
        .map_err(|e| io(root, e.into()))?
        .map_err(|e| io(root, e))?;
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
