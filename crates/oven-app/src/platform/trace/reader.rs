use super::{TRACE_FORMAT_VERSION, TraceError, TraceRun, io, trace_dir, trace_path};
use crate::platform::id;
use oven_proto::{AgentEvent, AgentEventEnvelope, TurnEvent};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use tokio::{
    fs,
    io::{AsyncBufReadExt, BufReader},
};

/// One trace of a workspace.
#[derive(Debug, Clone)]
pub struct TraceSummary {
    /// The run that wrote the trace.
    pub id: String,
    /// The session the run belonged to, when the file names it.
    pub session_id: Option<String>,
    /// When the run started, in Unix milliseconds, when the file names it.
    pub started_at: Option<u64>,
    /// How much the trace holds.
    pub bytes: u64,
    /// When it was last written.
    pub modified: Option<SystemTime>,
}

/// The traces of a workspace, newest first.
pub async fn list_traces(root: &Path) -> Result<Vec<TraceSummary>, TraceError> {
    let dir = trace_dir(root);
    let mut entries = match fs::read_dir(&dir).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(io(&dir, error)),
    };
    let mut traces = Vec::new();
    while let Some(entry) = entries.next_entry().await.map_err(|e| io(&dir, e))? {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("jsonl") {
            continue;
        }
        let Some(id) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let metadata = match entry.metadata().await {
            Ok(metadata) if metadata.is_file() => metadata,
            Ok(_) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(io(&path, e)),
        };
        let run = read_run(&path).await;
        traces.push(TraceSummary {
            id: id.to_owned(),
            session_id: run
                .as_ref()
                .and_then(|run| run.session_id().map(str::to_owned)),
            started_at: run.as_ref().map(|run| run.started_at()),
            bytes: metadata.len(),
            modified: metadata.modified().ok(),
        });
    }
    traces.sort_by_key(|trace| std::cmp::Reverse(trace.modified));
    Ok(traces)
}

/// The runs of one session, oldest first.
///
/// A session that is resumed writes a run of its own, so the runs of a
/// session are the traces that name it. The ones that were pruned are
/// gone: what is left is what the session still has.
pub async fn traces_of_session(
    root: &Path,
    session: &str,
) -> Result<Vec<TraceSummary>, TraceError> {
    let mut traces = Vec::new();
    let mut ids = std::collections::BTreeSet::new();
    for summary in list_traces(root).await? {
        let path = trace_path(root, &summary.id);
        let file = match fs::File::open(&path).await {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(io(&path, error)),
        };
        let mut reader = BufReader::new(file);
        let mut line = Vec::new();
        let mut sessions = std::collections::BTreeSet::new();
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
            // Avoid decoding large tool results and text deltas while listing.
            if std::str::from_utf8(&line).is_ok_and(|s| s.contains(r#""context""#))
                && let Ok(AgentEventEnvelope {
                    event:
                        AgentEvent::Turn(TurnEvent::Context {
                            session_id: Some(id),
                            ..
                        }),
                    ..
                }) = serde_json::from_slice(&line)
            {
                sessions.insert(id);
            }
        }
        if sessions.is_empty() {
            sessions.extend(summary.session_id.clone());
        }
        for id in sessions
            .into_iter()
            .filter(|id| session_matches(id, session))
        {
            ids.insert(id.clone());
            traces.push(TraceSummary {
                session_id: Some(id),
                ..summary.clone()
            });
        }
    }
    if ids.contains(session) {
        traces.retain(|s| s.session_id.as_deref() == Some(session));
    } else if ids.len() > 1 {
        return Err(TraceError::AmbiguousSession {
            session: session.into(),
        });
    }
    traces.sort_by_key(|trace| trace.started_at.unwrap_or_default());
    Ok(traces)
}

/// The traces of the runs of one session, oldest first.
pub async fn read_session(
    root: &Path,
    session: &str,
    tail: Option<usize>,
) -> Result<Vec<Trace>, TraceError> {
    let mut traces = Vec::new();
    for summary in traces_of_session(root, session).await? {
        let path = trace_path(root, &summary.id);
        traces.push(read_file(&path, tail, summary.session_id.as_deref()).await?);
    }
    Ok(traces)
}

/// Read one run using the same turn boundaries as the session timeline.
pub async fn read_session_trace(root: &Path, id: &str, session: &str) -> Result<Trace, TraceError> {
    let path = find_trace(root, id).await?;
    read_file(&path, None, Some(session)).await
}

/// Whether a query names a session id.
///
/// The query may be the whole id, a prefix of it, or the short form a
/// listing shows: the last few characters of the id. A suffix shorter than
/// that is no name — it would match more than one id.
pub fn session_matches(session: &str, query: &str) -> bool {
    if query.is_empty() {
        return false;
    }
    if session == query || session.starts_with(query) {
        return true;
    }
    query.chars().count() >= id::SHORT_ID_LEN && session.ends_with(query)
}

/// The trace of one run, read back as the events it holds.
#[derive(Debug, Clone)]
pub struct Trace {
    /// The run that wrote the trace, when the file names it.
    pub run: Option<TraceRun>,
    /// The events, oldest first.
    pub events: Vec<AgentEventEnvelope>,
    /// How many lines could not be read. A run that was killed mid-write
    /// leaves one behind; the rest of the trace is still worth reading.
    pub damaged: usize,
    /// How far into the run the first event happened, in the milliseconds
    /// the run counts from. The times of a timeline are counted from it,
    /// so a tail of a trace still says where it sits in the run.
    pub base_elapsed_ms: u64,
}

/// Reads the trace of a run.
///
/// The id names the run, or is a prefix of it that names one run and no
/// other. `tail` keeps the last events only, so a long trace does not have
/// to be held in memory whole; the moment the run started at is kept all
/// the same, so a tail still says where it sits in the run.
pub async fn read_trace(root: &Path, id: &str, tail: Option<usize>) -> Result<Trace, TraceError> {
    let path = find_trace(root, id).await?;
    read_file(&path, tail, None).await
}

/// The file of the run named by `id`, or by a unique prefix of it.
pub(super) async fn find_trace(root: &Path, id: &str) -> Result<PathBuf, TraceError> {
    if !id::is_safe_id(id) {
        return Err(TraceError::BadId { id: id.to_owned() });
    }
    let exact = trace_path(root, id);
    if fs::try_exists(&exact).await.map_err(|e| io(&exact, e))? {
        return Ok(exact);
    }
    let dir = trace_dir(root);
    let mut entries = match fs::read_dir(&dir).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(TraceError::NoSuchTrace { id: id.to_owned() });
        }
        Err(error) => return Err(io(&dir, error)),
    };
    let mut found: Vec<PathBuf> = Vec::new();
    while let Some(entry) = entries.next_entry().await.map_err(|e| io(&dir, e))? {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("jsonl") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if stem.starts_with(id) {
            found.push(path);
        }
    }
    match found.len() {
        0 => Err(TraceError::NoSuchTrace { id: id.to_owned() }),
        1 => Ok(found.remove(0)),
        _ => {
            let candidates = found
                .iter()
                .filter_map(|path| path.file_stem())
                .filter_map(|stem| stem.to_str())
                .collect::<Vec<_>>()
                .join(", ");
            Err(TraceError::AmbiguousTrace {
                id: id.to_owned(),
                candidates,
            })
        }
    }
}

/// Reads a trace file, line by line.
async fn read_file(
    path: &Path,
    tail: Option<usize>,
    session: Option<&str>,
) -> Result<Trace, TraceError> {
    let file = fs::File::open(path).await.map_err(|e| io(path, e))?;
    let mut lines = BufReader::new(file);
    let mut line = Vec::new();
    let mut included = std::collections::HashMap::new();
    let mut trace = Trace {
        run: None,
        events: Vec::new(),
        damaged: 0,
        base_elapsed_ms: 0,
    };
    let mut events: VecDeque<AgentEventEnvelope> = VecDeque::new();
    let mut first_damage: Option<(usize, serde_json::Error)> = None;
    let mut base: Option<u64> = None;
    let mut number = 0usize;
    loop {
        line.clear();
        if lines
            .read_until(b'\n', &mut line)
            .await
            .map_err(|e| io(path, e))?
            == 0
        {
            break;
        }
        number += 1;
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match serde_json::from_slice::<AgentEventEnvelope>(&line) {
            Ok(envelope) => {
                base.get_or_insert(envelope.elapsed_ms);
                if let Some(session) = session {
                    let key = (envelope.agent_id, envelope.turn_id);
                    if let AgentEvent::Turn(TurnEvent::Context { session_id, .. }) = &envelope.event
                    {
                        included.insert(key, session_id.as_deref() == Some(session));
                    }
                    let initial = trace
                        .run
                        .as_ref()
                        .is_some_and(|run| run.version() < 2 && run.session_id() == Some(session));
                    if !included.get(&key).copied().unwrap_or(initial) {
                        continue;
                    }
                }
                events.push_back(envelope);
            }
            Err(error) => match serde_json::from_slice::<TraceRun>(&line) {
                Ok(run) if run.version() > TRACE_FORMAT_VERSION => {
                    return Err(TraceError::NewerFormat {
                        path: path.to_path_buf(),
                        version: run.version(),
                    });
                }
                Ok(run) => trace.run = Some(run),
                Err(_) => {
                    trace.damaged += 1;
                    first_damage.get_or_insert((number, error));
                }
            },
        }
        if let Some(limit) = tail {
            while events.len() > limit {
                events.pop_front();
            }
        }
    }
    if trace.damaged > 0 && trace.run.is_none() && events.is_empty() {
        let (line, source) = first_damage.expect("a damaged line was counted");
        return Err(TraceError::Parse {
            path: path.to_path_buf(),
            line,
            source,
        });
    }
    if let (Some(session), Some(TraceRun::Run { session_id, .. })) = (session, &mut trace.run) {
        *session_id = Some(session.to_owned());
    }
    trace.events = events.into_iter().collect();
    trace.base_elapsed_ms = base.unwrap_or_default();
    Ok(trace)
}

/// The run a trace file names, when its first line names one.
async fn read_run(path: &Path) -> Option<TraceRun> {
    let file = fs::File::open(path).await.ok()?;
    let mut lines = BufReader::new(file).lines();
    let line = lines.next_line().await.ok()??;
    serde_json::from_str(&line).ok()
}
