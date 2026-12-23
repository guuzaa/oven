use super::{
    TraceMode, TraceRun, TraceSettings,
    retention::{ActiveRun, prune_closed},
    skeleton::skeleton,
    trace_path,
};
use oven_proto::{AgentEvent, AgentEventEnvelope, AppEvent, AppEventKind, TurnEvent};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::{
    fs,
    io::{AsyncWriteExt, BufWriter},
    sync::mpsc,
};

/// How much of the trace is held in memory before it reaches the disk.
const WRITE_BUFFER_BYTES: usize = 64 * 1024;
/// What the trace file keeps of the run.
///
/// A quiet run keeps no trace at all, so it has no writer: this is what a
/// writer that exists keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kept {
    /// The shape of the run: what happened, when, and how it ended.
    Skeleton,
    /// Everything the run said, as it said it.
    Full,
}

/// Records the agent's events into a trace file, one per line.
///
pub struct TraceWriter {
    root: PathBuf,
    run: TraceRun,
    events: mpsc::UnboundedReceiver<Arc<AppEvent>>,
    /// What the file keeps of the run.
    kept: Kept,
    max_bytes: u64,
    keep: usize,
    file: Option<BufWriter<fs::File>>,
    /// The events that are written but not yet on the disk.
    pending: usize,
    lost: usize,
}

impl TraceWriter {
    /// The writer of a trace, when the run keeps one at all.
    ///
    /// A quiet run keeps no trace, so it has no writer: this is `None`.
    pub fn new(
        root: PathBuf,
        run: TraceRun,
        events: mpsc::UnboundedReceiver<Arc<AppEvent>>,
        settings: TraceSettings,
    ) -> Option<Self> {
        let kept = match settings.mode {
            TraceMode::Quiet => return None,
            TraceMode::Skeleton => Kept::Skeleton,
            TraceMode::Full => Kept::Full,
        };
        Some(Self {
            root,
            run,
            events,
            kept,
            keep: settings.keep,
            max_bytes: settings.max_mb.saturating_mul(1024 * 1024),
            file: None,
            pending: 0,
            lost: 0,
        })
    }

    /// Route by turn, since child turns can overlap a change of session.
    pub async fn run(mut self, workspace: PathBuf) {
        let Some(initial) = self.run.session_id().map(str::to_owned) else {
            self.run_temporary().await;
            return;
        };
        let mut sessions = std::collections::HashMap::new();
        let marker = match super::history::active_path(&self.root, self.run.id()) {
            Ok(path) => path,
            Err(error) => {
                tracing::warn!(%error, "invalid trace identifier");
                return;
            }
        };
        let mut active = None;
        let mut migrated = std::collections::HashSet::from([initial.clone()]);
        if let Err(error) = super::migrate_session(&self.root, &workspace, &initial).await {
            tracing::warn!(%error, "could not import legacy trace");
        }
        let mut target = initial.clone();
        let mut buffer = Vec::new();
        loop {
            let event = self.events.recv().await;
            let Some(event) = event else {
                self.write_chunk(&target, &mut buffer).await;
                break;
            };
            let AppEventKind::Agent(envelope) = &event.kind else {
                continue;
            };
            if active.is_none() {
                let lock = async {
                    fs::create_dir_all(&self.root).await?;
                    ActiveRun::acquire(&marker).await
                }
                .await;
                match lock {
                    Ok(guard) => active = Some(guard),
                    Err(error) => {
                        tracing::warn!(%error, "cannot lock session trace");
                        return;
                    }
                }
            }
            let key = (envelope.agent_id, envelope.turn_id);
            if let AgentEvent::Turn(TurnEvent::Context {
                session_id: Some(id),
                ..
            }) = &envelope.event
            {
                sessions.insert(key, id.clone());
            }
            let session = sessions.get(&key).unwrap_or(&initial);
            if session != &target {
                self.write_chunk(&target, &mut buffer).await;
                target = session.clone();
                if migrated.insert(target.clone())
                    && let Err(error) =
                        super::migrate_session(&self.root, &workspace, &target).await
                {
                    tracing::warn!(%error, "could not import legacy trace");
                }
            }
            match self.line(envelope) {
                Ok(Some(line)) => buffer.extend_from_slice(line.as_bytes()),
                Ok(None) => {}
                Err(error) => tracing::warn!(%error, "could not encode trace event"),
            }
            if ends_turn(envelope) || buffer.len() >= WRITE_BUFFER_BYTES {
                self.write_chunk(&target, &mut buffer).await;
            }
        }
    }

    async fn write_chunk(&self, session: &str, buffer: &mut Vec<u8>) {
        if buffer.is_empty() {
            return;
        }
        if let Err(error) = super::history::append(&self.root, session, &self.run, buffer).await {
            tracing::warn!(%error, "could not append session trace");
        }
        buffer.clear();
    }

    /// The file the run's trace lives in.
    fn path(&self) -> PathBuf {
        trace_path(&self.root, self.run.id())
    }

    /// Writes the events as they arrive, until the bus stops publishing.
    ///
    /// A write that fails does not end the trace: the event is lost, the
    /// rest of the run is still worth having, and the loss is reported when
    /// the run ends.
    pub(super) async fn run_temporary(mut self) {
        let active = match self.open().await {
            Ok(active) => active,
            Err(error) => {
                tracing::warn!(
                    path = %oven_host::display_path(self.path()),
                    error = %error,
                    "the trace could not be opened"
                );
                return;
            }
        };
        while let Some(event) = self.events.recv().await {
            let AppEventKind::Agent(envelope) = &event.kind else {
                continue;
            };
            if let Err(error) = self.append(envelope).await {
                self.lost += 1;
                tracing::warn!(
                    path = %oven_host::display_path(self.path()),
                    error = %error,
                    lost = self.lost,
                    "the trace could not be written"
                );
                continue;
            }
            if ends_turn(envelope) {
                self.flush().await;
            }
        }
        self.flush().await;
        if self.lost > 0 {
            tracing::error!(
                path = %oven_host::display_path(self.path()),
                lost = self.lost,
                "the trace is incomplete: some events were lost"
            );
        }
        drop(self.file.take());
        if self.keep == 0 {
            return;
        }
        let _guard = match super::retention::cleanup_guard(&self.root).await {
            Ok(guard) => guard,
            Err(error) => {
                tracing::warn!(%error, "skipping trace cleanup");
                return;
            }
        };
        drop(active);
        self.prune().await;
    }

    /// Keeps the newest temporary traces and drops the older ones,
    /// so the space they take is bounded.
    async fn prune(&self) {
        if let Err(error) = prune_closed(
            &self.root,
            Some(self.keep),
            None,
            Some(self.run.id()),
            self.max_bytes,
        )
        .await
        {
            tracing::warn!(
                error = %error,
                "the older traces could not be removed"
            );
        }
    }

    /// Opens the trace and writes its header.
    ///
    /// The file exists from the start of the run, so a run that raised no
    /// event at all is still a run that happened.
    async fn open(&mut self) -> std::io::Result<ActiveRun> {
        let path = self.path();
        let dir = self.root.clone();
        fs::create_dir_all(&dir).await?;
        let active = ActiveRun::acquire(&path).await?;
        let run = self.run.clone();
        // Keep ownership of both files on the worker through publication.
        // Cancelling the async task cannot strand a partially written header.
        let (active, file) = tokio::task::spawn_blocking(move || {
            use std::io::Write;
            let mut pending = tempfile::Builder::new()
                .prefix(run.id())
                .rand_bytes(0)
                .suffix(".pending")
                .tempfile_in(dir)?;
            serde_json::to_writer(&mut pending, &run)?;
            pending.write_all(b"\n")?;
            let file = pending.persist_noclobber(path).map_err(|e| e.error)?;
            Ok::<_, std::io::Error>((active, file))
        })
        .await??;
        self.file = Some(BufWriter::with_capacity(
            WRITE_BUFFER_BYTES,
            fs::File::from_std(file),
        ));
        Ok(active)
    }

    /// Appends one event.
    async fn append(&mut self, envelope: &AgentEventEnvelope) -> std::io::Result<()> {
        let Some(line) = self.line(envelope)? else {
            return Ok(());
        };
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| std::io::Error::other("the trace file is not open"))?;
        file.write_all(line.as_bytes()).await?;
        self.pending += 1;
        Ok(())
    }

    /// The line the event is written as: the event itself when the trace
    /// keeps everything, and the shape of it when the trace keeps the
    /// shape. An event the shape leaves out is not written at all.
    fn line(&self, envelope: &AgentEventEnvelope) -> Result<Option<String>, std::io::Error> {
        let mut line = match self.kept {
            Kept::Full => serde_json::to_string(envelope),
            Kept::Skeleton => match skeleton(envelope) {
                Some(event) => serde_json::to_string(&event),
                None => return Ok(None),
            },
        }
        .map_err(std::io::Error::other)?;
        line.push('\n');
        Ok(Some(line))
    }

    /// Puts what is buffered on the disk.
    ///
    /// The events that were waiting for it are lost when the flush fails,
    /// and they are counted: the trace says how much of it is missing.
    async fn flush(&mut self) {
        let Some(file) = self.file.as_mut() else {
            return;
        };
        match file.flush().await {
            Ok(()) => self.pending = 0,
            Err(error) => {
                self.lost += self.pending;
                self.pending = 0;
                tracing::warn!(
                    path = %oven_host::display_path(self.path()),
                    error = %error,
                    lost = self.lost,
                    "the trace could not be flushed"
                );
            }
        }
    }
}

/// Whether the event ends a turn.
///
/// The trace is flushed there, so the file is current at the end of every
/// turn and not only at the end of the run.
fn ends_turn(envelope: &AgentEventEnvelope) -> bool {
    matches!(
        envelope.event,
        AgentEvent::Turn(
            TurnEvent::Completed { .. }
                | TurnEvent::Failed { .. }
                | TurnEvent::Cancelled { .. }
                | TurnEvent::LoopLimitReached { .. }
        )
    )
}
