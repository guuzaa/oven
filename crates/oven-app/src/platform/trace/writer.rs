use super::{
    TraceMode, TraceRun, TraceSettings, retention::prune_closed, skeleton::skeleton, trace_path,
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
/// What the trace directory tells git, so a trace never lands in a commit
/// with the workspace it belongs to.
///
/// The rule ignores the directory itself, so git does not report the
/// workspace as changed because a run wrote a trace into it.
const GITIGNORE: &str = "*\n";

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
/// The file is the run as it happened: the events, in the order they
/// happened, with the moment each one landed. It sits beside the
/// workspace rather than in the session file, because the session file is
/// the conversation and has to stay resumable.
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

    /// The file the run's trace lives in.
    fn path(&self) -> PathBuf {
        trace_path(&self.root, self.run.id())
    }

    /// Writes the events as they arrive, until the bus stops publishing.
    ///
    /// A write that fails does not end the trace: the event is lost, the
    /// rest of the run is still worth having, and the loss is reported when
    /// the run ends.
    pub async fn run(mut self) {
        if let Err(error) = self.open().await {
            tracing::warn!(
                path = %self.path().display(),
                error = %error,
                "the trace could not be opened"
            );
            return;
        }
        while let Some(event) = self.events.recv().await {
            let AppEventKind::Agent(envelope) = &event.kind else {
                continue;
            };
            if let Err(error) = self.append(envelope).await {
                self.lost += 1;
                tracing::warn!(
                    path = %self.path().display(),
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
                path = %self.path().display(),
                lost = self.lost,
                "the trace is incomplete: some events were lost"
            );
        }
        if self.keep == 0 {
            return;
        }
        let _guard = match super::retention::cleanup_guard(&self.root).await {
            Ok(guard) => guard,
            Err(error) => {
                tracing::warn!(%error,"skipping trace cleanup");
                return;
            }
        };
        if let Some(file) = self.file.take() {
            let file = file.into_inner().into_std().await;
            if let Err(error) = file.unlock() {
                tracing::warn!(%error, "could not release trace lock");
            }
        }
        self.prune().await;
    }

    /// Keeps the newest traces of the workspace and drops the older ones,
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
    async fn open(&mut self) -> std::io::Result<()> {
        let path = self.path();
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).await?;
            match fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(dir.join(".gitignore"))
                .await
            {
                Ok(mut file) => {
                    file.write_all(GITIGNORE.as_bytes()).await?;
                    file.flush().await?;
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        let pending = path.with_extension("pending");
        let file = fs::OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&pending)
            .await?
            .into_std()
            .await;
        file.try_lock_shared()?;
        let file = fs::File::from_std(file);
        let mut line = serde_json::to_string(&self.run).map_err(std::io::Error::other)?;
        line.push('\n');
        let mut file = BufWriter::with_capacity(WRITE_BUFFER_BYTES, file);
        file.write_all(line.as_bytes()).await?;
        file.flush().await?;
        fs::rename(&pending, &path).await?;
        self.file = Some(file);
        Ok(())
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
                    path = %self.path().display(),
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
