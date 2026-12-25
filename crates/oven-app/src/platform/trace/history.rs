//! Session files consist of run headers followed by events. A header may
//! recur when concurrent writers or a session switch split a run into chunks.
use super::{TRACE_FORMAT_VERSION, Trace, TraceError, TraceRun, io, reader, retention, trace_path};
use crate::platform::id::is_safe_id;
use oven_proto::AgentEventEnvelope;
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
};
use tokio::{
    fs,
    io::{AsyncBufReadExt, AsyncReadExt, AsyncSeekExt, AsyncWriteExt, BufReader},
};

fn path(dir: &Path, session: &str) -> Result<PathBuf, TraceError> {
    if !is_safe_id(session) {
        return Err(TraceError::BadId { id: session.into() });
    }
    Ok(trace_path(dir, session))
}

pub(super) fn active_path(dir: &Path, id: &str) -> Result<PathBuf, TraceError> {
    path(dir, &format!("run-{id}"))
}

// New files use compact, ordered envelope fields. Avoid decoding event
// bodies when scanning just the run headers.
pub(super) fn header(line: &[u8]) -> Option<TraceRun> {
    if line.starts_with(br#"{"agent_id":"#) {
        return None;
    }
    serde_json::from_slice(line).ok()
}

/// Import exactly one session. Publish only a complete file, leave shared
/// legacy files intact for other sessions and older clients.
pub async fn migrate_session(dir: &Path, root: &Path, session: &str) -> Result<(), TraceError> {
    let dest = path(dir, session)?;
    let legacy = root.join(".oven/trace");
    if dest.exists() || !legacy.is_dir() || legacy.is_symlink() || root.join(".oven").is_symlink() {
        return Ok(());
    }
    let mut runs = reader::read_session(&legacy, session, None).await?;
    runs.retain(|t| {
        t.run
            .as_ref()
            .is_some_and(|r| r.session_id() == Some(session))
            && !t.events.is_empty()
    });
    if runs.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(dir).await.map_err(|e| io(dir, e))?;
    let temp = tempfile::NamedTempFile::new_in(dir).map_err(|e| io(dir, e))?;
    {
        let mut out =
            tokio::io::BufWriter::new(fs::File::from_std(temp.reopen().map_err(|e| io(dir, e))?));
        for trace in runs {
            let header = serde_json::to_vec(&trace.run).map_err(|e| io(dir, e.into()))?;
            out.write_all(&header).await.map_err(|e| io(dir, e))?;
            out.write_all(b"\n").await.map_err(|e| io(dir, e))?;
            for event in trace.events {
                let mut line = serde_json::to_vec(&event).map_err(|e| io(dir, e.into()))?;
                line.push(b'\n');
                out.write_all(&line).await.map_err(|e| io(dir, e))?;
            }
        }
        out.flush().await.map_err(|e| io(dir, e))?;
    }
    match temp.persist_noclobber(&dest) {
        Ok(_) => Ok(()),
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(io(&dest, e.error)),
    }
}

pub(super) async fn append(
    dir: &Path,
    session: &str,
    run: &TraceRun,
    events: &[u8],
) -> Result<(), TraceError> {
    let dest = path(dir, session)?;
    fs::create_dir_all(dir).await.map_err(|e| io(dir, e))?;
    let _guard = retention::cleanup_guard(dir)
        .await
        .map_err(|e| io(dir, e))?;
    let mut file = fs::OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(&dest)
        .await
        .map_err(|e| io(&dest, e))?;
    let mut header = run.clone();
    let TraceRun::Run { session_id, .. } = &mut header;
    *session_id = Some(session.to_owned());
    let mut bytes = Vec::new();
    // Isolate a partial last line left by an interrupted write.
    if file.metadata().await.map_err(|e| io(&dest, e))?.len() > 0 {
        file.seek(std::io::SeekFrom::End(-1))
            .await
            .map_err(|e| io(&dest, e))?;
        if file.read_u8().await.map_err(|e| io(&dest, e))? != b'\n' {
            bytes.push(b'\n');
        }
    }
    serde_json::to_writer(&mut bytes, &header).map_err(|e| io(&dest, e.into()))?;
    bytes.push(b'\n');
    bytes.extend_from_slice(events);
    file.write_all(&bytes).await.map_err(|e| io(&dest, e))?;
    file.flush().await.map_err(|e| io(&dest, e))
}

/// Read only the named session. Keep per-run tails bounded even for long histories.
pub async fn read_session(
    dir: &Path,
    session: &str,
    tail: Option<usize>,
) -> Result<Vec<Trace>, TraceError> {
    read(dir, session, None, tail).await
}

pub async fn history_run(
    dir: &Path,
    session: &str,
    id: &str,
    tail: Option<usize>,
) -> Result<Trace, TraceError> {
    read(dir, session, Some(id), tail)
        .await?
        .pop()
        .ok_or_else(|| TraceError::NoSuchTrace { id: id.into() })
}

async fn read(
    dir: &Path,
    session: &str,
    only: Option<&str>,
    tail: Option<usize>,
) -> Result<Vec<Trace>, TraceError> {
    let path = path(dir, session)?;
    let file = match fs::File::open(&path).await {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(io(&path, e)),
    };
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    let mut indices = HashMap::new();
    let mut runs: Vec<(Trace, VecDeque<AgentEventEnvelope>)> = Vec::new();
    let mut current = None;
    let mut number = 0;
    let mut first_error = None;
    loop {
        line.clear();
        if reader
            .read_until(b'\n', &mut line)
            .await
            .map_err(|e| io(&path, e))?
            == 0
        {
            break;
        }
        number += 1;
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        if let Some(run) = header(&line) {
            if run.version() > TRACE_FORMAT_VERSION {
                return Err(TraceError::NewerFormat {
                    path,
                    version: run.version(),
                });
            }
            current = None;
            if run.session_id() != Some(session) || only.is_some_and(|id| id != run.id()) {
                continue;
            }
            current = Some(*indices.entry(run.id().to_owned()).or_insert_with(|| {
                runs.push((
                    Trace {
                        run: Some(run),
                        events: vec![],
                        damaged: 0,
                        base_elapsed_ms: 0,
                    },
                    VecDeque::new(),
                ));
                runs.len() - 1
            }));
            continue;
        }
        let Some(index) = current else {
            if number == 1
                && let Err(e) = serde_json::from_slice::<TraceRun>(&line)
            {
                first_error = Some(e)
            }
            continue;
        };
        let (trace, events) = &mut runs[index];
        match serde_json::from_slice::<AgentEventEnvelope>(&line) {
            Ok(event) => {
                if events.is_empty() {
                    trace.base_elapsed_ms = event.elapsed_ms
                }
                events.push_back(event);
                if tail.is_some_and(|n| events.len() > n) {
                    events.pop_front();
                }
            }
            Err(_) => trace.damaged += 1,
        }
    }
    if runs.is_empty()
        && let Some(source) = first_error
    {
        return Err(TraceError::Parse {
            path,
            line: 1,
            source,
        });
    }
    let mut out: Vec<_> = runs
        .into_iter()
        .map(|(mut trace, events)| {
            trace.events = events.into();
            trace
        })
        .collect();
    out.sort_by_key(|trace| trace.run.as_ref().map(TraceRun::started_at));
    Ok(out)
}

/// Combine successive flushes of the same run, without decoding event bodies.
fn segments(path: &Path, id: &str) -> std::io::Result<Vec<(String, u64, u64)>> {
    use std::io::BufRead;
    let mut reader = std::io::BufReader::new(std::fs::File::open(path)?);
    let mut indices = HashMap::new();
    let mut rows = Vec::new();
    let mut current = None;
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = reader.read_until(b'\n', &mut line)?;
        if n == 0 {
            break;
        }
        if let Some(run) = header(&line) {
            current = None;
            if run.session_id() != Some(id) {
                continue;
            }
            current = Some(*indices.entry(run.id().to_owned()).or_insert_with(|| {
                rows.push((run.id().to_owned(), run.started_at(), 0));
                rows.len() - 1
            }));
        }
        if let Some(i) = current {
            rows[i].2 += n as u64;
        }
    }
    Ok(rows)
}

fn summary(session: String, run: String, started: u64, bytes: u64) -> super::TraceSummary {
    super::TraceSummary {
        id: run,
        session_id: Some(session),
        started_at: Some(started),
        modified: std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_millis(started)),
        bytes,
    }
}

fn indexed_catalog(dir: &Path) -> oven_store::Result<Vec<super::TraceSummary>> {
    use oven_store::{index, store_root};
    index::query(store_root(dir, "traces"), |tx| {
        let mut insert = tx.prepare("INSERT INTO trace_runs VALUES(?1,?2,?3,?4)")?;
        index::refresh(tx, dir, "runs", |source, id, path, _| {
            if !is_safe_id(id) {
                return Err(std::io::Error::other("invalid trace id").into());
            }
            for (run, at, bytes) in segments(path, id)? {
                insert.execute((source, run, at as i64, bytes as i64))?;
            }
            Ok(())
        })?;
        let mut query=tx.prepare("SELECT name,run,started,bytes FROM trace_runs JOIN sources ON sources.id=trace_runs.source")?;
        let mut result = query.query([])?;
        let mut rows = Vec::new();
        while let Some(row) = result.next()? {
            rows.push(summary(
                row.get(0)?,
                row.get(1)?,
                row.get::<_, i64>(2)? as u64,
                row.get::<_, i64>(3)? as u64,
            ));
        }
        Ok(rows)
    })
}

pub async fn catalog(
    dir: &Path,
    query: Option<&str>,
) -> Result<Vec<super::TraceSummary>, TraceError> {
    let mut rows = vec![];
    if query.is_none() {
        rows = reader::list_traces(&dir.join("runs")).await?;
        let root = dir.to_owned();
        match oven_store::blocking(move || indexed_catalog(&root)).await {
            Ok(runs) => {
                rows.extend(runs);
                rows.sort_by_key(|r| std::cmp::Reverse(r.started_at));
                return Ok(rows);
            }
            Err(error) => tracing::warn!(%error,"reading trace catalog without the index"),
        }
    }
    let mut files = reader::list_traces(dir).await?;
    if let Some(id) = query {
        if files.iter().any(|f| f.id == id) {
            files.retain(|f| f.id == id);
        } else {
            files.retain(|f| reader::session_matches(&f.id, id));
            if files.len() > 1 {
                return Err(TraceError::AmbiguousSession { session: id.into() });
            }
        }
    }
    for file in files {
        let path = path(dir, &file.id)?;
        let source = path.clone();
        let id = file.id.clone();
        let runs = tokio::task::spawn_blocking(move || segments(&source, &id))
            .await
            .map_err(|e| io(&path, e.into()))?
            .map_err(|e| io(&path, e))?;
        for (run, at, bytes) in runs {
            rows.push(summary(file.id.clone(), run, at, bytes));
        }
    }
    rows.sort_by_key(|r| std::cmp::Reverse(r.started_at));
    Ok(rows)
}

/// Preserve other runs byte for byte. Even an empty file marks this session
/// as imported, so a later read won't resurrect a manually removed run.
pub async fn remove_history_run(dir: &Path, session: &str, id: &str) -> Result<(), TraceError> {
    let path = path(dir, session)?;
    let _guard = retention::cleanup_guard(dir)
        .await
        .map_err(|e| io(dir, e))?;
    let marker = active_path(dir, id)?;
    let _active = retention::ActiveRun::acquire(&marker).await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::WouldBlock {
            TraceError::Active { id: id.to_owned() }
        } else {
            io(&marker, e)
        }
    })?;
    let temp = tempfile::NamedTempFile::new_in(dir).map_err(|e| io(dir, e))?;
    let mut writer =
        tokio::io::BufWriter::new(fs::File::from_std(temp.reopen().map_err(|e| io(dir, e))?));
    let mut reader = BufReader::new(fs::File::open(&path).await.map_err(|e| io(&path, e))?);
    let mut line = Vec::new();
    let mut skip = false;
    let mut found = false;
    loop {
        line.clear();
        if reader
            .read_until(b'\n', &mut line)
            .await
            .map_err(|e| io(&path, e))?
            == 0
        {
            break;
        }
        if let Some(run) = header(&line) {
            if run.version() > TRACE_FORMAT_VERSION {
                return Err(TraceError::NewerFormat {
                    path,
                    version: run.version(),
                });
            }
            skip = run.id() == id && run.session_id() == Some(session);
            found |= skip;
        }
        if !skip {
            writer.write_all(&line).await.map_err(|e| io(&path, e))?;
        }
    }
    if !found {
        return Err(TraceError::NoSuchTrace { id: id.into() });
    }
    writer.flush().await.map_err(|e| io(&path, e))?;
    drop(writer);
    drop(reader);
    temp.persist(&path).map_err(|e| io(&path, e.error))?;
    Ok(())
}
