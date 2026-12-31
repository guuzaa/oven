//! The bus every event a frontend can see travels on.
//!
//! The event vocabulary itself belongs to `oven-proto`; what stays here is
//! the fan-out: one bus, many subscribers, and the sink a turn publishes
//! through.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use oven_errors::Report;
use oven_proto::{
    AgentEvent, AgentEventEnvelope, AgentId, AppEvent, AppEventKind, EventSink, StreamEvent,
    ToolEvent, TurnEvent, TurnId,
};
use tokio::sync::{broadcast, mpsc};

use crate::platform::trace::{self, TraceSettings, TraceWriter};

const UI_EVENT_CAPACITY: usize = 512;

/// The channels the bus fans out to.
///
/// The event is shared, not copied: a subscriber that reads a 64 KB tool
/// result or a stream of text deltas takes a handle, so the bus hands the
/// same event to every subscriber at the cost of one reference count.
#[derive(Clone, Default)]
pub(crate) struct Subscribers(Arc<Mutex<Routes>>);

/// Ordered replay boundaries are private to the session owner. A watch
/// receiver can skip the idle state between two consecutive commands.
#[derive(Clone)]
pub enum SessionEvent {
    Published(Arc<AppEvent>),
    Submitted(oven_proto::QueuedInput),
    HistoryCommitted,
    InputFinished,
}

#[derive(Default)]
struct Routes {
    sessions: Vec<mpsc::UnboundedSender<SessionEvent>>,
    frontends: Vec<mpsc::UnboundedSender<Arc<AppEvent>>>,
    ui: Option<broadcast::Sender<Arc<AppEvent>>>,
    trace: Option<TraceTask>,
}

impl Subscribers {
    fn lock(&self) -> std::sync::MutexGuard<'_, Routes> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn subscribe_session(&self) -> mpsc::UnboundedReceiver<SessionEvent> {
        let (tx, rx) = mpsc::unbounded_channel();
        self.lock().sessions.push(tx);
        rx
    }

    pub(crate) fn subscribe_bounded(&self) -> broadcast::Receiver<Arc<AppEvent>> {
        self.lock()
            .ui
            .get_or_insert_with(|| broadcast::Sender::new(UI_EVENT_CAPACITY))
            .subscribe()
    }

    pub(crate) fn subscribe(&self) -> mpsc::UnboundedReceiver<Arc<AppEvent>> {
        let (tx, rx) = mpsc::unbounded_channel();
        self.lock().frontends.push(tx);
        rx
    }
}

/// An agent's report, published straight to the frontend.
///
/// The conversation driver and every subagent use one. A subagent's events
/// reach the frontend while the runtime is busy driving a turn of its own,
/// or idle between turns, without the runtime forwarding them.
pub(crate) struct BusSink {
    bus: EventBus,
    agent_id: AgentId,
    turn_id: TurnId,
    /// A queued chat was claimed in this turn, even if the next request fails.
    pub(crate) appended_user: bool,
}

impl BusSink {
    pub(crate) fn new(bus: EventBus, agent_id: AgentId, turn_id: TurnId) -> Self {
        Self {
            bus,
            agent_id,
            turn_id,
            appended_user: false,
        }
    }
}

impl EventSink for BusSink {
    fn emit(&mut self, event: AgentEvent) {
        self.emit_at(oven_host::monotonic_ms(), event);
    }

    fn emit_at(&mut self, elapsed_ms: u64, event: AgentEvent) {
        if matches!(event, AgentEvent::Turn(TurnEvent::UserAppended { .. })) {
            self.appended_user = true;
        }
        self.bus
            .emit_agent_at(self.agent_id, self.turn_id, elapsed_ms, event);
    }
}

/// Every event a frontend can see, fanning out to each subscriber.
///
/// Cloneable and shareable on purpose: a turn's own sink emits into the bus
/// while the runtime keeps handing commands to the same one, and neither has
/// to borrow it exclusively to do so.
#[derive(Clone)]
pub(crate) struct EventBus {
    origin_ms: Arc<std::sync::OnceLock<u64>>,
    subscribers: Subscribers,
    /// What the trace of a run keeps, and how many traces stay.
    settings: TraceSettings,
}

/// The trace of the run, and the task that writes it.
///
/// The task is kept so the run can wait for it: a trace that is still
/// being written when the app leaves is a trace whose tail is missing.
struct TraceTask {
    id: String,
    mode: trace::TraceMode,
    stats: trace::TraceStats,
    /// The writer's own end of the fan-out. Dropping it closes the
    /// channel, which is how the writer learns that the run is over.
    sender: mpsc::UnboundedSender<Arc<AppEvent>>,
    /// The task that writes the trace.
    join: tokio::task::JoinHandle<()>,
}

impl EventBus {
    pub(crate) fn new() -> Self {
        Self {
            origin_ms: Arc::default(),
            subscribers: Subscribers::default(),
            settings: TraceSettings::default(),
        }
    }

    /// What the trace of a run keeps, and how many traces stay.
    ///
    /// A quiet run writes no trace at all; the others keep the shape of
    /// the run or every word of it.
    pub(crate) fn with_trace(mut self, settings: TraceSettings) -> Self {
        self.settings = settings;
        self
    }

    pub(crate) fn subscribers(&self) -> Subscribers {
        self.subscribers.clone()
    }

    /// Records the agent's events into a trace of their own, one per line.
    ///
    /// The trace travels the same bus the frontend watches, so the file
    /// holds what the frontend saw, in the order it saw it. A run that was
    /// asked to be quiet has no writer, so it leaves no file behind.
    pub(crate) fn start_trace(&self, dir: &Path, root: &Path, session_id: Option<&str>) {
        self.origin_ms.get_or_init(oven_host::monotonic_ms);
        let run = trace::start(session_id);
        let id = run.id().to_owned();
        let path = if session_id.is_some() {
            dir.to_owned()
        } else {
            dir.join("runs")
        };
        let (sender, events) = mpsc::unbounded_channel();
        let Some(writer) = TraceWriter::new(path.clone(), run, events, self.settings) else {
            return;
        };
        tracing::info!(path = %oven_host::display_path(&path), "the run writes its trace");
        let join = tokio::spawn(writer.run(root.to_owned()));
        self.subscribers.lock().trace = Some(TraceTask {
            id,
            mode: self.settings.mode,
            stats: Default::default(),
            sender,
            join,
        });
    }

    pub(crate) fn trace_status(&self) -> String {
        let guard = self.subscribers.lock();
        match guard.trace.as_ref() {
            Some(task) if !task.sender.is_closed() => format!(
                "run {} · {}\noven trace show {}",
                task.id,
                task.stats.counts(),
                task.id
            ),
            Some(_) => "trace writer unavailable".into(),
            None => "trace disabled".into(),
        }
    }

    /// Ends the trace of the run and waits for what it holds to reach the
    /// disk.
    ///
    /// The writer's end of the fan-out is taken out first: with it gone the
    /// writer sees that the run is over, flushes what it holds and stops.
    /// Waiting for that is what keeps the tail of a run from being lost
    /// when the app leaves right after it.
    pub(crate) async fn finish_trace(&self) {
        let task = self.subscribers.lock().trace.take();
        let Some(task) = task else { return };
        drop(task.sender);
        if let Err(error) = task.join.await {
            tracing::warn!(error = %error, "the trace writer did not finish");
        }
    }

    pub(crate) fn replay_boundary(&self, item: impl Fn() -> SessionEvent) {
        self.subscribers
            .lock()
            .sessions
            .retain(|tx| tx.send(item()).is_ok());
    }

    pub(crate) fn emit(&self, kind: AppEventKind) {
        // Serialize fan-out and trace shutdown under one lock. Skip events
        // that the trace writer would discard before they enter its queue.
        let mut routes = self.subscribers.lock();
        let Routes {
            sessions,
            frontends,
            ui,
            trace,
        } = &mut *routes;
        let mut trace_sender = None;
        if let AppEventKind::Agent(envelope) = &kind {
            if let Some(task) = trace {
                task.stats.count(&envelope.event);
                let delta = matches!(
                    envelope.event,
                    AgentEvent::Stream(
                        StreamEvent::TextDelta { .. } | StreamEvent::ThinkingDelta { .. }
                    ) | AgentEvent::Tool(ToolEvent::OutputDelta { .. })
                );
                if !delta || task.mode == trace::TraceMode::Full {
                    trace_sender = Some(&task.sender);
                }
            }
            // Context is trace metadata, never part of the frontend lifecycle.
            if matches!(envelope.event, AgentEvent::Turn(TurnEvent::Context { .. })) {
                if let Some(tx) = trace_sender {
                    let _ = tx.send(Arc::new(AppEvent { kind }));
                }
                return;
            }
        }
        let ui = ui.as_ref().filter(|sender| sender.receiver_count() > 0);
        if sessions.is_empty() && frontends.is_empty() && ui.is_none() && trace_sender.is_none() {
            return;
        }
        let event = Arc::new(AppEvent { kind });
        if let Some(ui) = ui {
            let _ = ui.send(Arc::clone(&event));
        }
        sessions.retain(|tx| tx.send(SessionEvent::Published(event.clone())).is_ok());
        frontends.retain(|subscriber| subscriber.send(Arc::clone(&event)).is_ok());
        if let Some(tx) = trace_sender {
            let _ = tx.send(event);
        }
    }

    /// Emits an agent event the runtime raises itself, rather than one it
    /// forwards from the agent's own event channel.
    ///
    /// Every agent event passes here: it is stamped with the moment it
    /// happened and projected onto the log before it reaches the
    /// subscribers.
    pub(crate) fn emit_agent(&self, agent_id: AgentId, turn_id: TurnId, event: AgentEvent) {
        self.emit_agent_at(agent_id, turn_id, oven_host::monotonic_ms(), event);
    }

    /// Emits an agent event that happened at a known moment.
    ///
    /// An event the agent only reports once the call it belongs to is over
    /// keeps the moment it happened at, so the timeline it lands on says
    /// where the time went.
    pub(crate) fn emit_agent_at(
        &self,
        agent_id: AgentId,
        turn_id: TurnId,
        elapsed_ms: u64,
        event: AgentEvent,
    ) {
        let envelope = AgentEventEnvelope {
            agent_id,
            turn_id,
            at: wall_clock_at(elapsed_ms),
            elapsed_ms: elapsed_ms
                .saturating_sub(*self.origin_ms.get_or_init(oven_host::monotonic_ms)),
            event,
        };
        trace::project(&envelope);
        self.emit(AppEvent::agent(envelope).kind);
    }

    pub(crate) fn emit_report(&self, report: Report) {
        tracing::warn!(code = ?report.code(), error = %report, "app error");
        self.emit(AppEvent::reported(report).kind);
    }
}

/// The wall-clock time of a moment on the monotonic clock.
fn wall_clock_at(elapsed_ms: u64) -> u64 {
    oven_host::now_ms().saturating_sub(oven_host::monotonic_ms().saturating_sub(elapsed_ms))
}

impl Subscribers {
    pub(crate) fn forward(&self, kind: AppEventKind) {
        let event = Arc::new(AppEvent { kind });
        let mut routes = self.lock();
        if let Some(tx) = &routes.ui {
            let _ = tx.send(event.clone());
        }
        routes.frontends.retain(|tx| tx.send(event.clone()).is_ok());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_suspended_view_detects_lag_without_blocking_other_views() {
        let bus = EventBus::new();
        let mut suspended = bus.subscribers.subscribe_bounded();
        let mut live = bus.subscribers.subscribe_bounded();
        for index in 0..=UI_EVENT_CAPACITY {
            bus.emit(AppEventKind::Notification {
                text: index.to_string(),
            });
            assert!(live.try_recv().is_ok());
        }
        assert!(matches!(
            suspended.try_recv(),
            Err(broadcast::error::TryRecvError::Lagged(1))
        ));
        drop(suspended);
        drop(live);
        let mut reopened = bus.subscribers.subscribe_bounded();
        assert!(matches!(
            reopened.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ));
        bus.emit(AppEventKind::Exited);
        assert!(matches!(
            reopened.try_recv().unwrap().kind,
            AppEventKind::Exited
        ));
    }

    #[test]
    fn two_trace_buses_have_independent_origins() {
        let first = EventBus::new();
        let second = EventBus::new();
        first.origin_ms.set(10).unwrap();
        second.origin_ms.set(50).unwrap();
        for (bus, expected) in [(&first, 90), (&second, 50)] {
            let mut rx = bus.subscribers.subscribe();
            bus.clone().emit_agent_at(
                AgentId(1),
                TurnId(1),
                100,
                AgentEvent::Turn(oven_proto::TurnEvent::Started),
            );
            let event = rx.try_recv().unwrap();
            let AppEventKind::Agent(env) = &event.kind else {
                panic!("missing agent event")
            };
            assert_eq!(env.elapsed_ms, expected);
        }
    }

    #[tokio::test]
    async fn trace_filtering_keeps_frontend_deltas_and_private_context_separate() {
        for mode in [trace::TraceMode::Skeleton, trace::TraceMode::Full] {
            let bus = EventBus::new();
            let mut a = bus.subscribers.subscribe();
            let mut b = bus.subscribers.subscribe_bounded();
            let (sender, mut trace) = mpsc::unbounded_channel();
            bus.subscribers.lock().trace = Some(TraceTask {
                id: "test".into(),
                mode,
                stats: Default::default(),
                sender,
                join: tokio::spawn(async {}),
            });
            bus.emit_agent(
                AgentId(1),
                TurnId(1),
                AgentEvent::Turn(TurnEvent::Context {
                    session_id: None,
                    model: "test".into(),
                    parent: None,
                }),
            );
            trace.try_recv().unwrap();
            assert!(a.try_recv().is_err() && b.try_recv().is_err());
            bus.emit_agent(
                AgentId(1),
                TurnId(1),
                AgentEvent::Stream(StreamEvent::TextDelta {
                    text: "hello".into(),
                }),
            );
            let delta = a.try_recv().unwrap();
            assert!(Arc::ptr_eq(&delta, &b.try_recv().unwrap()));
            if mode == trace::TraceMode::Full {
                assert!(Arc::ptr_eq(&delta, &trace.try_recv().unwrap()));
            }
            bus.emit(AppEventKind::Exited);
            assert!(matches!(a.try_recv().unwrap().kind, AppEventKind::Exited));
            assert!(trace.try_recv().is_err());
            bus.finish_trace().await;
        }
    }

    async fn dispatch_sample(mode: trace::TraceMode) -> std::time::Duration {
        let root = tempdir::TempDir::new("oven-bus").unwrap();
        let bus = EventBus::new().with_trace(TraceSettings {
            mode,
            keep: 0,
            ..Default::default()
        });
        bus.start_trace(root.path(), root.path(), None);
        let mut rx = bus.subscribers.subscribe();
        let start = std::time::Instant::now();
        for _ in 0..25_000 {
            bus.emit_agent(
                AgentId(1),
                TurnId(1),
                AgentEvent::Stream(StreamEvent::TextDelta {
                    text: "hello".into(),
                }),
            );
        }
        for _ in 0..25_000 {
            rx.recv().await.unwrap();
        }
        bus.finish_trace().await;
        start.elapsed()
    }

    #[tokio::test]
    #[ignore = "manual timing of event dispatch and trace drain"]
    async fn bench_event_loop_dispatch() {
        for mode in [
            trace::TraceMode::Quiet,
            trace::TraceMode::Skeleton,
            trace::TraceMode::Full,
        ] {
            let mut samples = Vec::new();
            for _ in 0..7 {
                samples.push(dispatch_sample(mode).await);
            }
            samples.sort();
            eprintln!("{mode:?}, 25k deltas: {:?}", samples[3]);
        }
    }
}
