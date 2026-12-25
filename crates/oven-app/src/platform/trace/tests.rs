use super::retention::prune_closed;
use oven_proto::{
    AgentEvent, AgentEventEnvelope, AppEvent, AppEventKind, StreamEvent, ToolEvent, ToolResult,
};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tokio::sync::mpsc;

use std::sync::{Arc, Mutex};

use oven_llm::{StopReason, Usage};
use oven_proto::{AgentError, AgentId, TurnEvent, TurnId};
use tracing_subscriber::fmt::MakeWriter;

use super::*;

/// Keeps what the projection wrote, so a test can read it back.
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Capture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Capture {
    type Writer = Capture;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

fn capture(projected: impl FnOnce()) -> String {
    let capture = Capture::default();
    let subscriber = tracing_subscriber::fmt()
        .with_target(false)
        .with_ansi(false)
        .with_writer(capture.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, projected);
    let written = capture.0.lock().unwrap().clone();
    String::from_utf8(written).expect("the log is text")
}

fn envelope(event: AgentEvent) -> AgentEventEnvelope {
    AgentEventEnvelope {
        agent_id: AgentId(1),
        turn_id: TurnId(2),
        at: 0,
        elapsed_ms: 0,
        event,
    }
}

fn event(index: usize) -> AppEvent {
    AppEvent::new(AppEventKind::Agent(envelope(AgentEvent::Turn(
        TurnEvent::StepStarted { index, model: None },
    ))))
}

/// An event that happened at a known moment of the run.
fn timed(index: usize, elapsed_ms: u64) -> AppEvent {
    AppEvent::new(AppEventKind::Agent(AgentEventEnvelope {
        agent_id: AgentId(1),
        turn_id: TurnId(2),
        at: 0,
        elapsed_ms,
        event: AgentEvent::Turn(TurnEvent::StepStarted { index, model: None }),
    }))
}

/// The event that ends a turn.
fn completed() -> AppEvent {
    AppEvent::new(AppEventKind::Agent(envelope(AgentEvent::Turn(
        TurnEvent::Completed {
            usage: Usage::default(),
            duration_ms: 12,
        },
    ))))
}

/// Waits for the trace to hold `marker`, the way a reader of a run in
/// progress sees it.
async fn wait_for(path: &Path, marker: &str) -> String {
    for _ in 0..200 {
        if let Ok(written) = std::fs::read_to_string(path)
            && written.contains(marker)
        {
            return written;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the trace did not reach the disk: {path:?}");
}

/// Writes a trace of two events, and returns the file it wrote.
async fn write_trace(dir: &Path) -> PathBuf {
    write_trace_at(dir, TraceSettings::default()).await
}

/// Writes a trace of two events, as deep as it is asked for, and
/// returns the file it wrote.
async fn write_trace_at(dir: &Path, settings: TraceSettings) -> PathBuf {
    let run = start(Some("session-1"));
    let path = trace_path(dir, run.id());
    let (sender, events) = mpsc::unbounded_channel();
    let writer =
        TraceWriter::new(dir.to_path_buf(), run, events, settings).expect("the run keeps a trace");
    let task = tokio::spawn(writer.run_temporary());
    for index in 1..=2 {
        sender.send(Arc::new(event(index))).unwrap();
    }
    drop(sender);
    task.await.expect("the writer finishes when the bus stops");
    path
}

#[tokio::test]
async fn the_trace_is_on_the_disk_at_the_end_of_a_turn() {
    let dir = tempdir::TempDir::new("oven-trace-flush").unwrap();
    let run = start(Some("session-1"));
    let path = trace_path(dir.path(), run.id());
    let (sender, events) = mpsc::unbounded_channel();
    let writer = TraceWriter::new(
        dir.path().to_path_buf(),
        run,
        events,
        TraceSettings::default(),
    )
    .expect("the run keeps a trace");
    let task = tokio::spawn(writer.run_temporary());

    sender.send(Arc::new(event(1))).unwrap();
    sender.send(Arc::new(completed())).unwrap();

    let written = wait_for(&path, "\"kind\":\"completed\"").await;
    assert!(written.contains("\"index\":1"), "{written}");

    drop(sender);
    task.await.expect("the writer finishes when the bus stops");
}

#[test]
fn a_retried_call_is_one_line() {
    let line = capture(|| {
        project(&envelope(AgentEvent::Turn(TurnEvent::ProviderRetried {
            retry: 1,
            waited_ms: 30_000,
            status: Some(429),
        })));
    });

    assert!(line.contains("provider asked again"), "{line}");
    assert!(line.contains("agent_id=1"), "{line}");
    assert!(line.contains("turn_id=2"), "{line}");
    assert!(line.contains("retry=1"), "{line}");
    assert!(line.contains("waited_ms=30000"), "{line}");
    assert!(line.contains("status=Some(429)"), "{line}");
}

#[test]
fn a_rejected_reply_says_what_the_provider_sent() {
    let line = capture(|| {
        project(&envelope(AgentEvent::Turn(TurnEvent::StepRejected {
            index: 2,
            error: AgentError::from("the model returned no answer"),
            stop_reason: Some(StopReason::EndTurn),
            blocks: 1,
            usage: Some(Usage {
                input_tokens: 1200,
                output_tokens: 653,
                cache_read_tokens: None,
                reasoning_tokens: 653,
            }),
            provider_ms: 410,
        })));
    });

    assert!(line.contains("the reply cannot end the turn"), "{line}");
    assert!(line.contains("index=2"), "{line}");
    assert!(
        line.contains("error=the model returned no answer"),
        "{line}"
    );
    assert!(line.contains("stop_reason=Some(EndTurn)"), "{line}");
    assert!(line.contains("blocks=1"), "{line}");
    assert!(line.contains("output_tokens=653"), "{line}");
    assert!(line.contains("provider_ms=410"), "{line}");
}

#[test]
fn a_finished_call_says_how_long_it_took() {
    let line = capture(|| {
        project(&envelope(AgentEvent::Tool(ToolEvent::Finished {
            call_id: oven_proto::ToolCallId(7),
            name: "file_read".into(),
            result: ToolResult::Success {
                output: "ok".into(),
            },
            detail: None,
            duration_ms: 42,
        })));
    });

    assert!(line.contains("tool finished"), "{line}");
    assert!(line.contains("name=file_read"), "{line}");
    assert!(line.contains("duration_ms=42"), "{line}");
}

#[tokio::test]
async fn the_trace_holds_the_events_in_order() {
    let dir = tempdir::TempDir::new("oven-trace").unwrap();
    let path = write_trace(dir.path()).await;
    assert_eq!(
        path.parent(),
        Some(dir.path()),
        "the writer uses the supplied directory"
    );

    let written = std::fs::read_to_string(&path).unwrap();
    let lines: Vec<_> = written.lines().collect();
    assert_eq!(lines.len(), 3, "{written}");
    assert!(lines[0].contains("\"kind\":\"run\""), "{}", lines[0]);
    assert!(lines[1].contains("\"index\":1"), "{}", lines[1]);
    assert!(lines[2].contains("\"index\":2"), "{}", lines[2]);
    assert!(lines[1].contains("\"turn_id\":2"), "{}", lines[1]);
}

#[tokio::test]
async fn a_trace_is_read_back_as_the_events_it_holds() {
    let dir = tempdir::TempDir::new("oven-trace-read").unwrap();
    let path = write_trace(dir.path()).await;
    let id = path.file_stem().unwrap().to_str().unwrap().to_owned();

    let trace = read_trace(dir.path(), &id, None).await.unwrap();
    assert_eq!(trace.events.len(), 2);
    assert!(
        matches!(
            trace.events[0].event,
            AgentEvent::Turn(TurnEvent::StepStarted {
                index: 1,
                model: None
            })
        ),
        "the event comes back as it went in"
    );
    assert_eq!(trace.run.as_ref().unwrap().session_id(), Some("session-1"));

    let traces = list_traces(dir.path()).await.unwrap();
    assert_eq!(traces.len(), 1);
    assert_eq!(traces[0].id, id);
    assert_eq!(traces[0].session_id.as_deref(), Some("session-1"));
    assert!(traces[0].bytes > 0);
}

#[tokio::test]
async fn a_run_without_events_is_still_a_run() {
    let dir = tempdir::TempDir::new("oven-trace-empty").unwrap();
    let run = start(Some("session-1"));
    let (sender, events) = mpsc::unbounded_channel();
    let writer = TraceWriter::new(
        dir.path().to_path_buf(),
        run,
        events,
        TraceSettings::default(),
    )
    .expect("the run keeps a trace");
    let task = tokio::spawn(writer.run_temporary());
    drop(sender);
    task.await.unwrap();

    let traces = list_traces(dir.path()).await.unwrap();
    assert_eq!(traces.len(), 1, "the run left a trace behind");
    assert_eq!(traces[0].session_id.as_deref(), Some("session-1"));
}

#[tokio::test]
async fn a_damaged_line_does_not_hide_the_rest_of_the_trace() {
    let dir = tempdir::TempDir::new("oven-trace-damaged").unwrap();
    let path = write_trace(dir.path()).await;
    let mut written = std::fs::read_to_string(&path).unwrap();
    written.push_str("{\"agent_id\":1,\"turn_id\":2,\"at\":0,\"even");
    std::fs::write(&path, written).unwrap();
    let id = path.file_stem().unwrap().to_str().unwrap().to_owned();

    let trace = read_trace(dir.path(), &id, None).await.unwrap();
    assert_eq!(trace.events.len(), 2, "the good events are still there");
    assert_eq!(trace.damaged, 1, "the damaged line is counted");
}

#[tokio::test]
async fn a_trace_of_nothing_but_damage_is_an_error() {
    let dir = tempdir::TempDir::new("oven-trace-broken").unwrap();
    let path = trace_path(dir.path(), "broken");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "{\"agent_id\":1,\"turn_id\":2,\"at\":0,\"even").unwrap();

    let error = read_trace(dir.path(), "broken", None).await.unwrap_err();
    assert!(
        matches!(error, TraceError::Parse { line: 1, .. }),
        "{error}"
    );
}

/// The trace as the first build that wrote traces wrote it: a header
/// without a version, envelopes without `elapsed_ms`, and `attempts`
/// where the field is now called `retry`.
const LEGACY_TRACE: &str = r#"{"kind":"run","id":"0193c2a1b4d5","session_id":"session-1","started_at":1000}
{"agent_id":1,"turn_id":2,"at":1001,"event":{"kind":"turn","data":{"kind":"started"}}}
{"agent_id":1,"turn_id":2,"at":1002,"event":{"kind":"turn","data":{"kind":"step_finished","index":1,"stop":"final_answer","provider_ms":5}}}
{"agent_id":1,"turn_id":2,"at":1003,"event":{"kind":"turn","data":{"kind":"provider_retried","attempts":2,"waited_ms":300,"status":429}}}
{"agent_id":1,"turn_id":2,"at":1004,"event":{"kind":"tool","data":{"kind":"finished","call_id":7,"name":"bash","result":{"kind":"success","output":"hi"},"detail":null,"duration_ms":42}}}
"#;

#[tokio::test]
async fn a_trace_written_before_the_format_named_itself_still_reads() {
    let dir = tempdir::TempDir::new("oven-trace-legacy").unwrap();
    let path = trace_path(dir.path(), "legacy");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, LEGACY_TRACE).unwrap();

    let trace = read_trace(dir.path(), "legacy", None).await.unwrap();
    assert_eq!(trace.damaged, 0, "every line of the old shape reads");
    assert_eq!(trace.events.len(), 4);
    assert_eq!(
        trace.run.as_ref().unwrap().version(),
        0,
        "the header names no version"
    );
    assert_eq!(
        trace.events[0].elapsed_ms, 0,
        "the moment the old trace did not carry reads as zero"
    );
    assert!(
        matches!(
            &trace.events[2].event,
            AgentEvent::Turn(TurnEvent::ProviderRetried { retry: 2, .. })
        ),
        "the field the old trace called attempts reads as the retry number: {:?}",
        trace.events[2].event
    );
}

/// The lines of a trace, as this build writes them. The shape is
/// persisted: changing it moves the version, rather than breaking the
/// files that are already out there.
const PINNED_RUN: &str =
    r#"{"kind":"run","version":2,"id":"0193c2a1b4d5","session_id":"session-1","started_at":1000}"#;
const PINNED_FINISHED: &str = r#"{"agent_id":1,"turn_id":2,"at":3,"elapsed_ms":4,"event":{"kind":"tool","data":{"kind":"finished","call_id":7,"name":"bash","result":{"kind":"success","output":"hi"},"detail":null,"duration_ms":42}}}"#;
const PINNED_COMPLETED: &str = r#"{"agent_id":1,"turn_id":2,"at":5,"elapsed_ms":6,"event":{"kind":"turn","data":{"kind":"completed","usage":{"input_tokens":1,"output_tokens":2},"duration_ms":7}}}"#;

#[test]
fn the_lines_of_a_trace_keep_their_shape() {
    let run = TraceRun::Run {
        version: TRACE_FORMAT_VERSION,
        id: "0193c2a1b4d5".to_owned(),
        session_id: Some("session-1".to_owned()),
        started_at: 1000,
    };
    assert_eq!(&serde_json::to_string(&run).unwrap(), PINNED_RUN);

    let finished = AgentEventEnvelope {
        agent_id: AgentId(1),
        turn_id: TurnId(2),
        at: 3,
        elapsed_ms: 4,
        event: AgentEvent::Tool(ToolEvent::Finished {
            call_id: oven_proto::ToolCallId(7),
            name: "bash".into(),
            result: ToolResult::Success {
                output: "hi".to_owned(),
            },
            detail: None,
            duration_ms: 42,
        }),
    };
    assert_eq!(&serde_json::to_string(&finished).unwrap(), PINNED_FINISHED);

    let completed = AgentEventEnvelope {
        agent_id: AgentId(1),
        turn_id: TurnId(2),
        at: 5,
        elapsed_ms: 6,
        event: AgentEvent::Turn(TurnEvent::Completed {
            usage: Usage {
                input_tokens: 1,
                output_tokens: 2,
                ..Usage::default()
            },
            duration_ms: 7,
        }),
    };
    assert_eq!(
        &serde_json::to_string(&completed).unwrap(),
        PINNED_COMPLETED
    );
}

#[tokio::test]
async fn a_trace_of_a_newer_oven_is_refused_with_its_version() {
    let dir = tempdir::TempDir::new("oven-trace-newer").unwrap();
    let path = trace_path(dir.path(), "newer");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let header = TraceRun::Run {
        version: TRACE_FORMAT_VERSION + 1,
        id: "newer".to_owned(),
        session_id: None,
        started_at: 1000,
    };
    std::fs::write(&path, serde_json::to_string(&header).unwrap()).unwrap();

    let error = read_trace(dir.path(), "newer", None).await.unwrap_err();
    assert!(
        matches!(
            error,
            TraceError::NewerFormat { version, .. }
                if version == TRACE_FORMAT_VERSION + 1
        ),
        "{error}"
    );
}

#[tokio::test]
async fn a_trace_id_cannot_leave_the_trace_directory() {
    let dir = tempdir::TempDir::new("oven-trace-escape").unwrap();
    let error = read_trace(dir.path(), "../../../outside", None)
        .await
        .unwrap_err();
    assert!(matches!(error, TraceError::BadId { .. }), "{error}");
}

#[tokio::test]
async fn the_tail_keeps_the_last_events_only() {
    let dir = tempdir::TempDir::new("oven-trace-tail").unwrap();
    let path = write_trace(dir.path()).await;
    let id = path.file_stem().unwrap().to_str().unwrap().to_owned();

    let trace = read_trace(dir.path(), &id, Some(1)).await.unwrap();
    assert_eq!(trace.events.len(), 1);
    assert!(matches!(
        trace.events[0].event,
        AgentEvent::Turn(TurnEvent::StepStarted {
            index: 2,
            model: None
        })
    ));
}

#[tokio::test]
async fn a_tail_still_says_where_the_run_started() {
    let dir = tempdir::TempDir::new("oven-trace-tail-base").unwrap();
    let run = start(Some("session-1"));
    let path = trace_path(dir.path(), run.id());
    let (sender, events) = mpsc::unbounded_channel();
    let writer = TraceWriter::new(
        dir.path().to_path_buf(),
        run,
        events,
        TraceSettings::default(),
    )
    .expect("the run keeps a trace");
    let task = tokio::spawn(writer.run_temporary());
    for (index, elapsed_ms) in [(1, 100), (2, 200), (3, 300)] {
        sender.send(Arc::new(timed(index, elapsed_ms))).unwrap();
    }
    drop(sender);
    task.await.unwrap();
    let id = path.file_stem().unwrap().to_str().unwrap().to_owned();

    let trace = read_trace(dir.path(), &id, Some(1)).await.unwrap();
    assert_eq!(trace.events.len(), 1, "the tail keeps the last event");
    assert_eq!(
        trace.base_elapsed_ms, 100,
        "the run still starts at its first event"
    );
}

#[tokio::test]
async fn a_trace_can_be_removed_and_pruned() {
    let dir = tempdir::TempDir::new("oven-trace-prune").unwrap();
    let first = write_trace(dir.path()).await;
    let second = write_trace(dir.path()).await;
    let id = second.file_stem().unwrap().to_str().unwrap().to_owned();

    remove_trace(dir.path(), &id).await.unwrap();
    assert!(!second.exists(), "the trace is gone");
    assert!(first.exists(), "the other trace is not touched");

    let removed = prune_traces(dir.path(), Some(0), None).await.unwrap();
    assert_eq!(removed, 1);
    assert!(!first.exists());
}

#[tokio::test]
async fn the_run_being_closed_counts_as_one_of_the_newest() {
    let dir = tempdir::TempDir::new("oven-trace-prune-current").unwrap();
    let other = write_run(dir.path(), run_of("run-a", "session-1", 100)).await;
    let current = write_run(dir.path(), run_of("run-b", "session-1", 200)).await;
    // The clocks of the files are not the clocks of the runs: they can
    // agree on a moment, and a correction can leave a finished run's
    // file reading as the newest.
    set_modified(&other, SystemTime::now() + Duration::from_secs(3600));

    let removed = prune_closed(dir.path(), Some(1), None, Some("run-b"), 0)
        .await
        .unwrap();

    assert_eq!(removed, 1);
    assert!(!other.exists(), "the run that is over goes");
    assert!(
        current.exists(),
        "the run being closed is one of the newest whatever its age"
    );
}

#[tokio::test]
async fn a_workspace_without_traces_lists_none() {
    let dir = tempdir::TempDir::new("oven-trace-none").unwrap();
    assert!(list_traces(dir.path()).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_workspace_keeps_only_the_newest_traces() {
    let dir = tempdir::TempDir::new("oven-trace-keep").unwrap();
    for _ in 0..=DEFAULT_KEEP {
        write_trace(dir.path()).await;
    }

    let traces = list_traces(dir.path()).await.unwrap();
    assert_eq!(traces.len(), DEFAULT_KEEP, "the older traces are gone");
}

#[tokio::test]
async fn a_workspace_keeps_as_many_traces_as_it_is_told() {
    let dir = tempdir::TempDir::new("oven-trace-keep-three").unwrap();
    let settings = TraceSettings {
        keep: 3,
        ..TraceSettings::default()
    };
    for _ in 0..4 {
        write_trace_at(dir.path(), settings).await;
    }

    let traces = list_traces(dir.path()).await.unwrap();
    assert_eq!(traces.len(), 3, "the older traces are gone");
}

#[tokio::test]
async fn a_workspace_that_keeps_no_limit_keeps_every_trace() {
    let dir = tempdir::TempDir::new("oven-trace-keep-all").unwrap();
    let settings = TraceSettings {
        keep: 0,
        ..TraceSettings::default()
    };
    for _ in 0..3 {
        write_trace_at(dir.path(), settings).await;
    }

    let traces = list_traces(dir.path()).await.unwrap();
    assert_eq!(traces.len(), 3, "nothing is pruned");
}

/// Writes a trace of one event, and returns the file it wrote.
async fn write_event(dir: &Path, settings: TraceSettings, event: AppEvent) -> PathBuf {
    let run = start(Some("session-1"));
    let path = trace_path(dir, run.id());
    let (sender, events) = mpsc::unbounded_channel();
    let writer =
        TraceWriter::new(dir.to_path_buf(), run, events, settings).expect("the run keeps a trace");
    let task = tokio::spawn(writer.run_temporary());
    sender.send(Arc::new(event)).unwrap();
    drop(sender);
    task.await.expect("the writer finishes when the bus stops");
    path
}

/// The event that carries a word as it was said.
fn said(text: &str) -> AppEvent {
    AppEvent::new(AppEventKind::Agent(envelope(AgentEvent::Stream(
        StreamEvent::TextDelta {
            text: text.to_owned(),
        },
    ))))
}

/// The event that says a tool printed something.
fn printed(output: &str) -> AppEvent {
    AppEvent::new(AppEventKind::Agent(envelope(AgentEvent::Tool(
        ToolEvent::Finished {
            call_id: oven_proto::ToolCallId(7),
            name: "bash".into(),
            result: ToolResult::Success {
                output: output.to_owned(),
            },
            detail: None,
            duration_ms: 42,
        },
    ))))
}

#[tokio::test]
async fn the_skeleton_leaves_out_the_text_as_it_streamed() {
    let dir = tempdir::TempDir::new("oven-trace-shape").unwrap();
    let path = write_event(dir.path(), TraceSettings::default(), said("hello")).await;

    let written = std::fs::read_to_string(&path).unwrap();
    assert!(!written.contains("text_delta"), "{written}");
    assert!(!written.contains("hello"), "{written}");
}

#[tokio::test]
async fn the_full_trace_keeps_every_word() {
    let dir = tempdir::TempDir::new("oven-trace-full").unwrap();
    let path = write_event(
        dir.path(),
        TraceSettings {
            mode: TraceMode::Full,
            ..TraceSettings::default()
        },
        said("hello"),
    )
    .await;

    let written = std::fs::read_to_string(&path).unwrap();
    assert!(written.contains("text_delta"), "{written}");
    assert!(written.contains("hello"), "{written}");
}

#[tokio::test]
async fn a_quiet_run_has_no_writer() {
    let dir = tempdir::TempDir::new("oven-trace-quiet").unwrap();
    let run = start(Some("session-1"));
    let path = trace_path(dir.path(), run.id());
    let (_sender, events) = mpsc::unbounded_channel();
    let writer = TraceWriter::new(
        dir.path().to_path_buf(),
        run,
        events,
        TraceSettings {
            mode: TraceMode::Quiet,
            ..TraceSettings::default()
        },
    );

    assert!(writer.is_none(), "a quiet run writes no trace at all");
    assert!(!path.exists(), "the run left no file behind");
}

#[tokio::test]
async fn the_skeleton_omits_tool_output() {
    let dir = tempdir::TempDir::new("oven-trace-output").unwrap();
    let path = write_event(
        dir.path(),
        TraceSettings::default(),
        printed("private body"),
    )
    .await;
    let written = std::fs::read_to_string(path).unwrap();
    assert!(!written.contains("private body"));
    assert!(written.contains("success"));
}

#[tokio::test]
async fn trace_recovers_a_split_utf8_character() {
    let dir = tempdir::TempDir::new("oven-trace-utf8").unwrap();
    let path = write_trace(dir.path()).await;
    let mut bytes = std::fs::read(&path).unwrap();
    bytes.extend_from_slice(&[0xe4, 0xb8]);
    std::fs::write(&path, bytes).unwrap();
    let trace = read_trace(
        dir.path(),
        path.file_stem().unwrap().to_str().unwrap(),
        None,
    )
    .await
    .unwrap();
    assert_eq!((trace.events.len(), trace.damaged), (2, 1));
}

#[tokio::test]
async fn active_trace_allows_data_io_and_recovers_an_abandoned_lock() {
    let dir = tempdir::TempDir::new("oven-trace-live-io").unwrap();
    let run = start(None);
    let id = run.id().to_owned();
    let path = trace_path(dir.path(), &id);
    let marker = path.with_extension("lock");
    let (tx, rx) = mpsc::unbounded_channel();
    let settings = TraceSettings {
        keep: 0,
        ..Default::default()
    };
    let writer = TraceWriter::new(dir.path().into(), run, rx, settings).unwrap();
    let task = tokio::spawn(writer.run_temporary());
    tx.send(Arc::new(completed())).unwrap();
    wait_for(&path, "completed").await;
    assert!(marker.exists());
    // A shared lock on the JSONL would block writes on Windows. On Unix
    // this independent exclusive lock also catches that regression.
    let data = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    data.try_lock().unwrap();
    data.unlock().unwrap();
    drop(data);
    assert_eq!(
        read_trace(dir.path(), &id, None)
            .await
            .unwrap()
            .events
            .len(),
        1
    );
    tx.send(Arc::new(completed())).unwrap();
    drop(tx);
    task.await.unwrap();
    assert!(!marker.exists());
    assert_eq!(
        read_trace(dir.path(), &id, None)
            .await
            .unwrap()
            .events
            .len(),
        2
    );

    // A killed writer leaves a marker but no OS lock.
    std::fs::write(&marker, b"").unwrap();
    assert_eq!(prune_traces(dir.path(), Some(0), None).await.unwrap(), 1);
    assert!(!marker.exists());
    assert!(!path.exists());
}

#[tokio::test]
async fn failed_publication_cleans_up_the_pending_file_and_lock() {
    let dir = tempfile::tempdir().unwrap();
    let run = start(None);
    let path = trace_path(dir.path(), run.id());
    std::fs::write(&path, b"existing trace").unwrap();
    let (_, rx) = mpsc::unbounded_channel();
    TraceWriter::new(dir.path().into(), run, rx, TraceSettings::default())
        .unwrap()
        .run_temporary()
        .await;
    assert_eq!(std::fs::read(&path).unwrap(), b"existing trace");
    assert!(!path.with_extension("pending").exists());
    assert!(!path.with_extension("lock").exists());
}

#[tokio::test]
async fn pruning_reclaims_only_old_unlocked_run_files() {
    let dir = tempfile::tempdir().unwrap();
    let old = |name: &str| {
        let path = dir.path().join(name);
        std::fs::write(&path, b"").unwrap();
        set_modified(&path, SystemTime::now() - Duration::from_secs(7200));
        path
    };
    let lock = old("abcdef123456.lock");
    let pending = old("123456abcdef.pending");
    let busy = old("bbbbbbbbbbbb.lock");
    let peer = old("bbbbbbbbbbbb.pending");
    let held = std::fs::File::options()
        .read(true)
        .write(true)
        .open(&busy)
        .unwrap();
    held.try_lock().unwrap();
    let fresh = dir.path().join("aaaaaaaaaaaa.pending");
    std::fs::write(&fresh, b"").unwrap();
    let keep = [
        old(".prune.lock"),
        old("other.pending"),
        old("aaaaaaaaaaaa.lock"),
        fresh,
    ];
    assert_eq!(prune_traces(dir.path(), Some(20), None).await.unwrap(), 0);
    assert!(!lock.exists() && !pending.exists());
    assert!(busy.exists() && peer.exists());
    // A concurrent fork may keep a duplicate open until the child execs.
    held.unlock().unwrap();
    drop(held);
    write_trace(dir.path()).await;
    assert!(!busy.exists() && !peer.exists());
    assert!(keep.iter().all(|path| path.exists()));
}

#[tokio::test]
async fn trace_pruning_skips_active_writers() {
    let dir = tempdir::TempDir::new("oven-trace-live").unwrap();
    let run = start(None);
    let id = run.id().to_owned();
    let path = trace_path(dir.path(), &id);
    let (tx, rx) = mpsc::unbounded_channel();
    let settings = TraceSettings {
        keep: 1,
        ..Default::default()
    };
    let writer = TraceWriter::new(dir.path().into(), run, rx, settings).unwrap();
    let task = tokio::spawn(writer.run_temporary());
    wait_for(&path, "run").await;
    for _ in 0..2 {
        write_trace_at(dir.path(), settings).await;
    }
    assert_eq!(list_traces(dir.path()).await.unwrap().len(), 2);
    assert_eq!(prune_traces(dir.path(), Some(0), None).await.unwrap(), 1);
    assert!(matches!(
        remove_trace(dir.path(), &id).await,
        Err(TraceError::Active { .. })
    ));
    tx.send(Arc::new(completed())).unwrap();
    drop(tx);
    task.await.unwrap();
    assert_eq!(
        read_trace(dir.path(), &id, None)
            .await
            .unwrap()
            .events
            .len(),
        1
    );
}

#[tokio::test]
async fn trace_budget_keeps_the_latest_even_if_oversized() {
    let dir = tempdir::TempDir::new("oven-trace-budget").unwrap();
    write_trace(dir.path()).await;
    let latest = write_trace(dir.path()).await;
    let id = latest.file_stem().unwrap().to_str().unwrap();
    assert_eq!(
        prune_closed(dir.path(), Some(20), None, Some(id), 1)
            .await
            .unwrap(),
        1
    );
    assert!(latest.exists());
}

/// The moment a file was last written, as the test wants it.
fn set_modified(path: &Path, when: SystemTime) {
    let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(when).unwrap();
}

/// Writes the trace of a run that belonged to a session, and returns
/// the file it wrote.
async fn write_run(dir: &Path, run: TraceRun) -> PathBuf {
    let path = trace_path(dir, run.id());
    let (sender, events) = mpsc::unbounded_channel();
    let writer = TraceWriter::new(
        dir.to_path_buf(),
        run,
        events,
        TraceSettings {
            keep: 0,
            ..TraceSettings::default()
        },
    )
    .expect("the run keeps a trace");
    let task = tokio::spawn(writer.run_temporary());
    sender.send(Arc::new(event(1))).unwrap();
    drop(sender);
    task.await.expect("the writer finishes when the bus stops");
    path
}

/// A run of a session, named and placed in time.
fn run_of(id: &str, session: &str, started_at: u64) -> TraceRun {
    TraceRun::Run {
        version: 1,
        id: id.to_owned(),
        session_id: Some(session.to_owned()),
        started_at,
    }
}

#[tokio::test]
async fn a_directory_in_place_of_a_trace_is_an_io_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = trace_path(dir.path(), "unreadable");
    std::fs::create_dir_all(&path).unwrap();
    assert!(matches!(read_trace(dir.path(), "unreadable", None).await,
        Err(TraceError::Io { path: failed, .. }) if failed == path));
}

#[tokio::test]
async fn a_trace_prefix_must_be_unique_and_exact_ids_take_priority() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let first = write_run(root, run_of("abc1", "s", 1)).await;
    assert_eq!(reader::find_trace(root, "abc").await.unwrap(), first);
    write_run(root, run_of("abc2", "s", 2)).await;
    assert!(matches!(reader::find_trace(root, "abc").await,
        Err(TraceError::AmbiguousTrace { candidates, .. })
            if candidates.contains("abc1") && candidates.contains("abc2")));
    let exact = write_run(root, run_of("abc", "s", 3)).await;
    assert_eq!(reader::find_trace(root, "abc").await.unwrap(), exact);
}

#[tokio::test]
async fn age_limit_removes_only_expired_traces() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let old = write_run(root, run_of("old", "s", 1)).await;
    let new = write_run(root, run_of("new", "s", 2)).await;
    let age = Duration::from_secs(3600);
    set_modified(&old, SystemTime::now() - age * 2);
    assert_eq!(
        prune_closed(root, None, Some(age), None, 0).await.unwrap(),
        1
    );
    assert!(!old.exists());
    assert!(new.exists());
}

#[test]
fn a_session_is_named_by_its_id_a_prefix_of_it_or_its_short_form() {
    let id = "0193c2a1-b4d5-7e8f-9a0b-1c2d3e4f5678";

    assert!(session_matches(id, id));
    assert!(session_matches(id, "0193c2a1"));
    assert!(session_matches(id, "3e4f5678"));
    assert!(
        !session_matches(id, "3e4f567"),
        "a shorter tail names no id"
    );
    assert!(!session_matches(id, ""));
    assert!(!session_matches(id, "9a0b1c2d"));
}

#[tokio::test]
async fn the_runs_of_a_session_are_the_traces_that_name_it() {
    let dir = tempdir::TempDir::new("oven-trace-session").unwrap();
    write_run(dir.path(), run_of("run-1", "session-1", 200)).await;
    write_run(dir.path(), run_of("run-2", "session-2", 300)).await;
    write_run(dir.path(), run_of("run-3", "session-1", 100)).await;

    let runs = reader::traces_of_session(dir.path(), "session-1")
        .await
        .unwrap();

    assert_eq!(runs.len(), 2, "the runs of the session: {runs:?}");
    assert_eq!(runs[0].id, "run-3", "the oldest run comes first");
    assert_eq!(runs[1].id, "run-1");
    assert_eq!(runs[0].started_at, Some(100));
}

#[tokio::test]
async fn the_runs_of_a_session_are_read_back_together() {
    let dir = tempdir::TempDir::new("oven-trace-read-session").unwrap();
    write_run(dir.path(), run_of("run-1", "session-1", 200)).await;
    write_run(dir.path(), run_of("run-2", "session-1", 100)).await;

    let traces = reader::read_session(dir.path(), "session-1", None)
        .await
        .unwrap();

    assert_eq!(traces.len(), 2);
    assert_eq!(traces[0].events.len(), 1);
    assert_eq!(traces[0].run.as_ref().map(|run| run.id()), Some("run-2"));
    assert_eq!(traces[1].run.as_ref().map(|run| run.id()), Some("run-1"));
}

#[tokio::test]
async fn concurrent_trace_shutdown_keeps_one_complete_run() {
    let dir = tempdir::TempDir::new("oven-trace-concurrent").unwrap();
    let settings = TraceSettings {
        keep: 1,
        ..Default::default()
    };
    let (a, b) = tokio::join!(
        write_trace_at(dir.path(), settings),
        write_trace_at(dir.path(), settings)
    );
    assert_ne!(a.exists(), b.exists());
    let traces = list_traces(dir.path()).await.unwrap();
    assert_eq!(traces.len(), 1);
    assert_eq!(
        read_trace(dir.path(), &traces[0].id, None)
            .await
            .unwrap()
            .events
            .len(),
        2
    );
}

#[tokio::test]
async fn ambiguous_trace_session_prefix_is_rejected() {
    let dir = tempdir::TempDir::new("oven-trace-ambiguous-session").unwrap();
    write_run(dir.path(), run_of("run-1", "session-one", 100)).await;
    write_run(dir.path(), run_of("run-2", "session-two", 200)).await;
    assert!(matches!(
        reader::read_session(dir.path(), "session", None).await,
        Err(TraceError::AmbiguousSession { .. })
    ));
}

#[test]
fn skeleton_omits_user_and_tool_text() {
    let secret = "private words";
    for event in [
        AgentEvent::Turn(TurnEvent::StepFinished {
            index: 1,
            stop: oven_proto::StepStop::ContinuationRequested,
            provider_ms: 2,
            sources: vec![oven_proto::DecisionSource {
                plugin_id: "review".into(),
                reason: Some(secret.into()),
            }],
        }),
        AgentEvent::Turn(TurnEvent::Prompt {
            text: secret.into(),
        }),
        AgentEvent::Turn(TurnEvent::Failed {
            error: AgentError::from(secret),
            duration_ms: 10,
        }),
        AgentEvent::Tool(ToolEvent::QuestionAsked {
            request_id: oven_proto::UserRequestId(1),
            question: oven_proto::Question {
                question: secret.into(),
                options: vec![oven_proto::QuestionOption {
                    label: secret.into(),
                    description: Some(secret.into()),
                }],
            },
        }),
        AgentEvent::TodosChanged {
            todos: oven_proto::TodoList {
                items: vec![oven_proto::TodoItem {
                    id: secret.into(),
                    content: secret.into(),
                    status: oven_proto::TodoStatus::Pending,
                }],
            },
        },
    ] {
        let event = envelope(event);
        let redacted = super::skeleton::skeleton(&event).unwrap();
        assert!(!serde_json::to_string(&redacted).unwrap().contains(secret));
        assert!(serde_json::to_string(&event).unwrap().contains(secret));
    }
}

#[tokio::test]
async fn migration_splits_shared_runs_and_never_reimports_removed_history() {
    let tmp = tempfile::tempdir().unwrap();
    let legacy = tmp.path().join(".oven/trace");
    let dir = tmp.path().join("traces");
    let shared = start(Some("a"));
    std::fs::create_dir_all(&legacy).unwrap();
    let mut lines = vec![serde_json::to_string(&shared).unwrap()];
    for session in ["a", "b"] {
        let context = envelope(AgentEvent::Turn(TurnEvent::Context {
            session_id: Some(session.into()),
            model: session.into(),
            parent: None,
        }));
        lines.push(serde_json::to_string(&context).unwrap());
        lines.push(serde_json::to_string(&envelope(AgentEvent::Turn(TurnEvent::Started))).unwrap());
    }
    let original = trace_path(&legacy, shared.id());
    std::fs::write(&original, lines.join("\n")).unwrap();
    write_run(&legacy, run_of("first", "a", 1)).await;
    for id in ["a", "b", "a"] {
        migrate_session(&dir, tmp.path(), id).await.unwrap();
    }
    assert_eq!(read_session(&dir, "a", None).await.unwrap().len(), 2);
    assert_eq!(read_session(&dir, "b", None).await.unwrap().len(), 1);
    for id in ["a", "b"] {
        let trace = history_run(&dir, id, shared.id(), None).await.unwrap();
        assert_eq!(trace.events.len(), 2);
        assert!(
            matches!(&trace.events[0].event,AgentEvent::Turn(TurnEvent::Context{model,..}) if model==id)
        );
    }
    remove_history_run(&dir, "a", shared.id()).await.unwrap();
    remove_history_run(&dir, "b", shared.id()).await.unwrap();
    migrate_session(&dir, tmp.path(), "b").await.unwrap();
    assert!(read_session(&dir, "b", None).await.unwrap().is_empty());
    assert_eq!(catalog(&dir, None).await.unwrap()[0].id, "first");
    assert_eq!(std::fs::read_to_string(original).unwrap(), lines.join("\n"));
}

#[tokio::test]
async fn concurrent_history_chunks_keep_their_run_and_recover_after_a_partial_line() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let a = start(Some("chat"));
    let b = start(Some("chat"));
    let mut line = serde_json::to_vec(&envelope(AgentEvent::Turn(TurnEvent::Started))).unwrap();
    line.push(b'\n');
    let (one, two) = tokio::join!(
        history::append(dir, "chat", &a, &line),
        history::append(dir, "chat", &b, &line)
    );
    one.unwrap();
    two.unwrap();
    let initial = catalog(dir, None).await.unwrap();
    assert_eq!(initial.len(), 2);
    let before = initial.iter().find(|r| r.id == a.id()).unwrap().bytes;
    use std::io::Write;
    std::fs::OpenOptions::new()
        .append(true)
        .open(dir.join("chat.jsonl"))
        .unwrap()
        .write_all(b"{")
        .unwrap();
    history::append(dir, "chat", &a, &line).await.unwrap();
    let runs = read_session(dir, "chat", None).await.unwrap();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs.iter().map(|r| r.damaged).sum::<usize>(), 1);
    assert_eq!(
        history_run(dir, "chat", a.id(), None)
            .await
            .unwrap()
            .events
            .len(),
        2
    );
    assert_eq!(
        history_run(dir, "chat", a.id(), Some(1))
            .await
            .unwrap()
            .events
            .len(),
        1
    );
    assert!(read_session(dir, "../outside", None).await.is_err());
    let refreshed = catalog(dir, None).await.unwrap();
    assert_eq!(refreshed.len(), 2);
    assert!(refreshed.iter().find(|r| r.id == a.id()).unwrap().bytes > before);
    remove_history_run(dir, "chat", a.id()).await.unwrap();
    let remaining = catalog(dir, None).await.unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, b.id());
}

#[tokio::test]
async fn session_history_rejects_removing_a_live_run() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let run = start(Some("chat"));
    let id = run.id().to_owned();
    let (tx, rx) = mpsc::unbounded_channel();
    let writer = TraceWriter::new(dir.to_owned(), run, rx, TraceSettings::default()).unwrap();
    let task = tokio::spawn(writer.run(dir.to_owned()));
    tx.send(Arc::new(event(1))).unwrap();
    tx.send(Arc::new(completed())).unwrap();
    wait_for(&trace_path(dir, "chat"), "completed").await;
    assert!(matches!(
        remove_history_run(dir, "chat", &id).await,
        Err(TraceError::Active { .. })
    ));
    drop(tx);
    task.await.unwrap();
    remove_history_run(dir, "chat", &id).await.unwrap();
}
