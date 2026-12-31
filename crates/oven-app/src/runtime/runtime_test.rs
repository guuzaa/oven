use crate::capabilities::compat::{TaskTool, TodoWriteTool};
use crate::capabilities::subagent::{SubagentParts, Subagents};
const MOVED_TO_BACKGROUND: &str =
    "is still running: the user wrote to you, so it moved to the background.";
use crate::core::config::{AppConfig, ProviderConfig, ProviderSelection};
use crate::core::event::EventBus;
use crate::core::memory::{DESCRIPTION_LABEL, KIND_LABEL, SOURCE_LABEL};
use crate::core::session::{Session, canonical_root};
use crate::memory::{AMBIGUOUS_MEMORY, MEMORY_DISABLED, NO_MEMORIES, REMOVED_MEMORY};
use crate::platform::trace::TraceMode;
use crate::test_support::MockProvider;
use crate::{App, AppBuilder, NOTICE_MARK, NodeStatus};
use crate::{LocalShell, runtime::*};
use oven_mem::NOT_FOUND;
use oven_proto::{AppEvent, AppEventKind, AppId, CompactionEvent, ShellEvent};
use oven_proto::{
    AppPhase, AppState, Command, CommandResult, Delivery, HistoryChangeReason, InputId,
};
use std::borrow::Borrow;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tokio::sync::oneshot;

use std::pin::Pin;
use std::task::{Context, Poll};

use async_trait::async_trait;
use futures::Stream;
use futures::stream::BoxStream;
use oven_agent::{Agent, PendingInbox, PendingInput, Tool, ToolOutcome, TurnContext};
use oven_llm::{
    CallOptions, ContentBlock, Delta, Message, ModelId, ModelInfo, Provider, ProviderError,
    ProviderName, ReasoningEffort, Request, Response, Role, Router, StopReason, StreamEvent,
    ToolUse, Usage,
};
use oven_proto::{
    AgentError, AgentEvent, AgentEventEnvelope, AgentId, AgentMode, AnswerResponse,
    ApprovalDecision, LoopLimitDecision, MAX_ITERS_EXCEEDED, Record, SESSION_FORMAT_VERSION,
    ToolEvent, TurnEvent, TurnId, UserResponse,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Notify;
use tokio::sync::mpsc;

#[path = "delegation_test.rs"]
mod delegation;
#[path = "environment_test.rs"]
mod environment;
#[path = "subagent_queue_test.rs"]
mod subagent_queue;
#[path = "title_test.rs"]
mod titles;
#[path = "watch_test.rs"]
mod watch;

fn agent_from(provider: Box<dyn Provider>) -> AppAgents {
    let mut router = Router::new();
    router.register(provider);
    agents_from(Agent::new(router, Vec::new()))
}

/// Wire a bare agent onto the app bus and an empty subagent supervisor:
/// these tests drive the runtime, not delegation.
fn agents_from(mut agent: Agent) -> AppAgents {
    // These low-level tests exercise legacy hooks without an AppBuilder.
    let mut selection = agent.selection();
    selection.set_permissions(oven_proto::PermissionSettings {
        profile: oven_proto::PermissionProfile::Legacy,
        ..Default::default()
    });
    agent.set_selection(selection);
    let events = EventBus::new();
    let (wake, wake_rx) = mpsc::channel(1);
    // One queue, the way the builder wires it: a finished subagent reaches
    // the turn that is running through here, so the two must not each have
    // their own.
    let inbox = Arc::new(Scheduler::default());
    let subagents = Subagents::new(SubagentParts {
        parent: agent.id(),
        router: agent.router_handle(),
        roles: Vec::new(),
        max_concurrent: 1,
        max_iters: 1,
        long_max_iters: 1,
        events: events.clone(),
        wake,
        inbox: Arc::clone(&inbox),
    });
    AppAgents {
        permission_source: String::new(),
        legacy_context: false,
        bundled_commands: oven_js::profile::load(true, "").unwrap().commands.clone(),
        plugin_runtime: Arc::new(oven_js::JsRuntime),
        main: agent,
        subagents,
        events,
        wake_rx,
        inbox,
        memory: None,
        session: None,
    }
}

#[test]
fn subagent_updates_share_one_wake_until_consumed() {
    let mut agents = agents_from(Agent::new(Router::new(), Vec::new()));
    for _ in 0..1000 {
        agents.subagents.clear();
    }
    assert_eq!(agents.wake_rx.len(), 1);
    agents.wake_rx.try_recv().unwrap();
    assert_eq!(agents.subagents.revision(), 1000);
    agents.subagents.clear();
    agents.wake_rx.try_recv().unwrap();
}

async fn spawn_app(app: &AppBuilder, provider: Box<dyn Provider>) -> App {
    let agents = app.build_agent_with_provider(provider).await.unwrap();
    spawn_runtime(
        AppId::next(),
        agents,
        None,
        app.root().to_path_buf(),
        app.config().clone(),
        None,
    )
}

async fn spawn_app_session(app: &AppBuilder, provider: Box<dyn Provider>, session: Session) -> App {
    let prior = session.load_records().await.unwrap();
    let sessions = crate::core::session::SessionStore::new(
        session.clone(),
        app.root(),
        false,
        crate::core::session::session_format_version(&prior),
    );
    let mut agents = app
        .build_agent_with_provider_session(provider, Some(sessions))
        .await
        .unwrap();
    hydrate_session(&mut agents.main, &prior);
    agents.main.ensure_session_meta(canonical_root(app.root()));
    spawn_runtime(
        AppId::next(),
        agents,
        Some(session),
        app.root().to_path_buf(),
        app.config().clone(),
        None,
    )
}

fn text_response(text: &str) -> Response {
    Response {
        id: "resp".into(),
        model: "mock".into(),
        role: Role::Assistant,
        content: vec![ContentBlock::text(text)],
        stop_reason: Some(StopReason::EndTurn),
        usage: Some(Usage {
            input_tokens: 10,
            output_tokens: 5,
            cache_read_tokens: None,
            reasoning_tokens: 0,
        }),
    }
}

fn history(handle: &App) -> Vec<Arc<Message>> {
    handle
        .state()
        .history
        .iter()
        .map(|entry| entry.message.clone())
        .collect()
}

fn timed_thinking_ms(handle: &App) -> Vec<Option<u64>> {
    handle
        .state()
        .history
        .iter()
        .map(|entry| entry.thinking_ms)
        .collect()
}

fn thinking_response(thinking: &str, text: &str) -> Response {
    let mut response = text_response(text);
    response.content.insert(0, ContentBlock::thinking(thinking));
    response
}

/// Provider that records every request model and echoes it back, so tests
/// can observe which provider/model handled a turn.
struct RecordingProvider {
    seen: Arc<Mutex<Vec<String>>>,
}

impl RecordingProvider {
    fn new(seen: Arc<Mutex<Vec<String>>>) -> Self {
        Self { seen }
    }
}

#[async_trait]
impl Provider for RecordingProvider {
    async fn complete(
        &self,
        _req: &Request,
        options: &CallOptions,
    ) -> Result<Response, ProviderError> {
        self.seen
            .lock()
            .unwrap()
            .push(format!("request:{}", options.model.as_str()));
        Ok(text_response(&format!("echo:{}", options.model.as_str())))
    }

    async fn stream(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
        Err(ProviderError::Api {
            status: 500,
            body: "stream disabled in mock".into(),
        })
    }

    fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        ModelInfo::non_streaming(&self.provider_name(), id)
    }

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom("mock".into())
    }
}

fn recorder() -> Arc<Mutex<Vec<String>>> {
    Arc::new(Mutex::new(Vec::new()))
}

/// Mock provider that also advertises a model catalog entry with a context
/// window, so context-based paths (auto-compaction, ctx state) activate.
struct WindowedProvider {
    inner: MockProvider,
    info: ModelInfo,
    image_requests: Option<Arc<Mutex<Vec<Request>>>>,
}

impl WindowedProvider {
    fn new(context_window: u32, responses: Vec<Response>) -> Self {
        let mut info = ModelInfo::minimal("default", ProviderName::Custom("mock".into()));
        info.context_window = context_window;
        Self {
            inner: MockProvider::new(responses),
            image_requests: None,
            info,
        }
    }
}

#[async_trait]
impl Provider for WindowedProvider {
    async fn complete(
        &self,
        req: &Request,
        options: &CallOptions,
    ) -> Result<Response, ProviderError> {
        if let Some(requests) = &self.image_requests {
            requests.lock().unwrap().push(req.clone());
        }
        self.inner.complete(req, options).await
    }

    async fn stream(
        &self,
        req: &Request,
        options: &CallOptions,
    ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
        self.inner.stream(req, options).await
    }

    fn resolve_model(&self, _id: &ModelId) -> Option<&ModelInfo> {
        Some(&self.info)
    }

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom("mock".into())
    }
}

fn response_with_usage(text: &str, input: u32, output: u32) -> Response {
    let mut response = text_response(text);
    response.usage = Some(Usage {
        input_tokens: input,
        output_tokens: output,
        cache_read_tokens: None,
        reasoning_tokens: 0,
    });
    response
}

fn compaction_of(ev: &AppEvent) -> Option<&CompactionEvent> {
    match &ev.kind {
        AppEventKind::Compaction(event) => Some(event),
        _ => None,
    }
}

fn turn_started(ev: &AppEvent, main: AgentId) -> bool {
    matches!(
        &ev.kind,
        AppEventKind::Agent(env)
            if env.agent_id == main && matches!(env.event, AgentEvent::Turn(TurnEvent::Started))
    )
}

/// The driver's checklist, as the turn writes it.
fn wrote_todos(ev: &AppEvent) -> bool {
    matches!(
        &ev.kind,
        AppEventKind::Agent(env)
            if matches!(&env.event, AgentEvent::TodosChanged { todos } if !todos.is_empty())
    )
}

fn is_turn_completed(ev: &AppEvent) -> bool {
    matches!(
        ev.kind,
        AppEventKind::Agent(ref env) if matches!(env.event, AgentEvent::Turn(TurnEvent::Completed { .. }))
    )
}

fn is_turn_cancelled(ev: &AppEvent) -> bool {
    matches!(
        ev.kind,
        AppEventKind::Agent(ref env) if matches!(env.event, AgentEvent::Turn(TurnEvent::Cancelled { .. }))
    )
}

fn is_shell_done(ev: &AppEvent) -> bool {
    matches!(
        ev.kind,
        AppEventKind::Shell(ShellEvent::Finished { .. })
            | AppEventKind::Shell(ShellEvent::Failed { .. })
    )
}

fn is_exited(ev: &AppEvent) -> bool {
    matches!(ev.kind, AppEventKind::Exited)
}

fn notification(ev: &AppEvent) -> Option<&str> {
    match &ev.kind {
        AppEventKind::Notification { text } => Some(text.as_str()),
        _ => None,
    }
}

fn history_change_reason(ev: &AppEvent) -> Option<HistoryChangeReason> {
    match &ev.kind {
        AppEventKind::HistoryChanged { reason } => Some(*reason),
        _ => None,
    }
}

fn is_history_changed(ev: &AppEvent) -> bool {
    history_change_reason(ev).is_some()
}

fn turn_id_of(ev: &AppEvent) -> Option<TurnId> {
    match &ev.kind {
        AppEventKind::Agent(env) => Some(env.turn_id),
        _ => None,
    }
}

fn settle_timeout() -> std::time::Duration {
    std::time::Duration::from_secs(if cfg!(windows) { 15 } else { 2 })
}

async fn wait_state(handle: &App, ready: impl FnMut(&AppState) -> bool) {
    tokio::time::timeout(settle_timeout(), handle.watch_state().wait_for(ready))
        .await
        .expect("timed out waiting for the state to settle")
        .expect("the runtime went away");
}

async fn wait_for_active_subagent(handle: &App) {
    wait_state(handle, |state| {
        state
            .levels
            .subagents
            .iter()
            .any(|agent| agent.status.is_active())
    })
    .await;
}

async fn wait_turn_id(sub: &mut mpsc::UnboundedReceiver<Arc<AppEvent>>) -> TurnId {
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            match sub.recv().await {
                Some(ev) => {
                    if let AppEventKind::Agent(env) = &ev.kind
                        && matches!(env.event, AgentEvent::Turn(TurnEvent::Started))
                    {
                        return env.turn_id;
                    }
                }
                None => panic!("channel closed before TurnStarted"),
            }
        }
    })
    .await
    .expect("timeout waiting for TurnStarted")
}

async fn wait_settled(sub: &mut mpsc::UnboundedReceiver<Arc<AppEvent>>) {
    tokio::time::timeout(settle_timeout(), async {
        loop {
            match sub.recv().await {
                Some(ev)
                    if is_turn_completed(&ev)
                        || is_turn_cancelled(&ev)
                        || is_shell_done(&ev)
                        || is_exited(&ev)
                        || notification(&ev).is_some() =>
                {
                    return;
                }
                Some(ev) if matches!(ev.kind, AppEventKind::Error(_)) => return,
                Some(_) => {}
                None => panic!("channel closed before settle"),
            }
        }
    })
    .await
    .expect("timeout waiting for command to settle");
}

#[tokio::test]
async fn spawn_prompt_emits_done_and_idle() {
    let tmp = tempdir::TempDir::new("app-runtime").unwrap();
    let app = AppBuilder::new(tmp.path());
    let mock = MockProvider::new(vec![text_response("hello")]);
    let handle = spawn_app(&app, Box::new(mock)).await;

    let mut rx = handle.subscribe();
    assert!(
        handle.session_id().is_none(),
        "no session id without persistence"
    );
    let text = handle.prompt("hi").await.unwrap();
    assert_eq!(text, "hello");

    let mut saw_completed = false;
    while let Ok(ev) = rx.try_recv() {
        if is_turn_completed(&ev) {
            saw_completed = true;
        }
    }
    assert!(saw_completed);
    assert!(matches!(handle.state().levels.phase, AppPhase::Idle));

    handle.shutdown().await;
}

#[tokio::test]
async fn handle_exposes_slash_commands() {
    let tmp = tempdir::TempDir::new("app-runtime-slash").unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let mock = MockProvider::new(vec![]);
    let handle = spawn_app(&app, Box::new(mock)).await;

    let commands = handle.slash_commands();
    let names: Vec<&str> = commands.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "clear",
            "compact",
            "exit",
            "model",
            "setup",
            "plan",
            "ask",
            "agents",
            "memory",
            "trace",
            "watch",
            "permissions",
            "mode",
            "plugins",
            "loop",
            "usage",
            "usage week",
            "usage month",
            "usage year",
            "usage all"
        ]
    );
    assert!(commands.iter().all(|(_, d)| !d.is_empty()));

    handle.shutdown().await;
}

#[tokio::test]
async fn plan_slash_on_idle_switches() {
    let tmp = tempdir::TempDir::new("app-runtime-plan").unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let mock = MockProvider::new(vec![]);
    let handle = spawn_app(&app, Box::new(mock)).await;

    let status = handle.prompt("/plan").await.unwrap();
    assert!(status.contains("current mode: agent"));
    assert!(status.contains("0 todos"));

    let _ = handle.prompt("/plan on").await.unwrap();
    assert!(handle.state().levels.planning);

    let status = handle.prompt("/plan").await.unwrap();
    assert!(status.contains("current mode: agent · planning on"));

    handle.shutdown().await;
}

#[tokio::test]
async fn model_slash_switch_uses_the_selected_model() {
    let seen = recorder();
    let mut agents = agent_from(Box::new(RecordingProvider::new(seen.clone())));
    agents.main.set_model("gpt-4o");
    let handle = spawn_runtime(
        AppId::next(),
        agents,
        None,
        PathBuf::from("/tmp"),
        AppConfig::default(),
        None,
    );

    let mut rx = handle.subscribe();
    let out = handle.prompt("/model gpt-4o-turbo low").await.unwrap();
    assert_eq!(out, "model switched to mock/gpt-4o-turbo (effort: low)");
    let mut saw_reply = false;
    let mut saw_done = false;
    while let Ok(ev) = rx.try_recv() {
        match &ev.kind {
            AppEventKind::Notification { text }
                if text == "model switched to mock/gpt-4o-turbo (effort: low)" =>
            {
                saw_reply = true;
            }
            AppEventKind::Agent(env)
                if matches!(env.event, AgentEvent::Turn(TurnEvent::Completed { .. })) =>
            {
                saw_done = true;
            }
            _ => {}
        }
    }
    assert!(saw_reply);
    assert!(!saw_done);
    // The switch only changes the model carried by subsequent requests;
    // the provider object is never rebuilt or replaced.
    assert_eq!(
        handle.prompt("hello").await.unwrap(),
        "echo:mock/gpt-4o-turbo"
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn slash_reply_emits_reply_not_done() {
    let tmp = tempdir::TempDir::new("app-runtime-slash-reply").unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let mock = MockProvider::new(vec![]);
    let handle = spawn_app(&app, Box::new(mock)).await;

    let mut rx = handle.subscribe();
    let out = handle.prompt("/model").await.unwrap();
    assert!(out.contains("current model"));

    let mut saw_reply = false;
    let mut saw_done = false;
    while let Ok(ev) = rx.try_recv() {
        match &ev.kind {
            AppEventKind::Notification { text } if text.contains("current model") => {
                saw_reply = true;
            }
            AppEventKind::Agent(env)
                if matches!(env.event, AgentEvent::Turn(TurnEvent::Completed { .. })) =>
            {
                saw_done = true;
            }
            _ => {}
        }
    }
    assert!(saw_reply);
    assert!(!saw_done);
    handle.shutdown().await;
}

#[tokio::test]
async fn stop_controls_report_missing_and_empty_subagents_to_the_subscriber() {
    let root = tempfile::tempdir().unwrap();
    let app = App::builder(root.path());
    let handle = spawn_app(&app, Box::new(MockProvider::new(vec![]))).await;
    let mut events = handle.subscribe();
    let id = AgentId::next();
    handle.stop_subagent(id);
    handle.stop_subagents();
    tokio::time::timeout(settle_timeout(), async {
        let mut missing = false;
        while let Some(event) = events.recv().await {
            match &event.kind {
                AppEventKind::Error(message) => {
                    assert_eq!(message.to_string(), format!("no subagent {id:?} to stop"));
                    missing = true;
                }
                AppEventKind::Notification { text } if text == "cancelled 0 subagents" => {
                    assert!(missing);
                    return;
                }
                _ => {}
            }
        }
        panic!("stop responses were lost");
    })
    .await
    .unwrap();
    handle.shutdown().await;
}

#[tokio::test]
async fn slash_exit_emits_exit_event() {
    let tmp = tempdir::TempDir::new("app-runtime-exit").unwrap();
    let app = AppBuilder::new(tmp.path());
    let mock = MockProvider::new(vec![]);
    let handle = spawn_app(&app, Box::new(mock)).await;

    let mut rx = handle.subscribe();
    handle.submit(handle.classify("/exit")).await.unwrap();

    let mut saw_exit = false;
    while let Some(ev) = rx.recv().await {
        if is_exited(&ev) {
            saw_exit = true;
            break;
        }
    }
    assert!(saw_exit);
    handle.shutdown().await;
}

#[tokio::test]
async fn slash_clear_does_not_call_provider() {
    let tmp = tempdir::TempDir::new("app-runtime-clear-noprovider").unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let mock = MockProvider::new(vec![]);
    let handle = spawn_app(&app, Box::new(mock)).await;
    assert_eq!(handle.prompt("/clear").await.unwrap(), "history cleared");
    handle.shutdown().await;
}

#[tokio::test]
async fn slash_clear_emits_history_cleared_and_resets_usage() {
    let tmp = tempdir::TempDir::new("app-runtime-clear-events").unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let mock = MockProvider::new(vec![text_response("one")]);
    let handle = spawn_app(&app, Box::new(mock)).await;

    assert_eq!(handle.prompt("hello").await.unwrap(), "one");

    let mut rx = handle.subscribe();
    let out = handle.prompt("/clear").await.unwrap();
    assert_eq!(out, "history cleared");

    let mut cleared = None;
    while let Ok(ev) = rx.try_recv() {
        if let Some(reason) = history_change_reason(&ev) {
            cleared = Some(reason);
        }
    }
    assert_eq!(cleared, Some(HistoryChangeReason::Cleared));
    assert!(handle.todos().is_empty());
    let usage = handle.last_turn_usage();
    assert_eq!(usage.input_tokens, 0);
    assert_eq!(usage.output_tokens, 0);
    handle.shutdown().await;
}

const FIRST_STEP_USAGE: Usage = Usage {
    input_tokens: 40,
    output_tokens: 7,
    cache_read_tokens: None,
    reasoning_tokens: 0,
};

const LAST_STEP_USAGE: Usage = Usage {
    input_tokens: 90,
    output_tokens: 4,
    cache_read_tokens: Some(5),
    reasoning_tokens: 0,
};

#[tokio::test]
async fn usage_reaches_subscribers_before_the_turn_completes() {
    let tmp = tempdir::TempDir::new("app-runtime-usage-stream").unwrap();
    std::fs::write(tmp.path().join("note.txt"), "hello").unwrap();
    let app = AppBuilder::new(tmp.path());
    let mut first = tool_response("c1", "file_read", serde_json::json!({"path": "note.txt"}));
    first.usage = Some(FIRST_STEP_USAGE);
    let mut last = text_response("done");
    last.usage = Some(LAST_STEP_USAGE);
    let handle = spawn_app(&app, Box::new(MockProvider::new(vec![first, last]))).await;

    let mut rx = handle.subscribe();
    handle
        .submit(handle.classify("read note.txt"))
        .await
        .unwrap();
    let mut events = Vec::new();
    while let Some(ev) = rx.recv().await {
        let completed = is_turn_completed(&ev);
        events.push(ev);
        if completed {
            break;
        }
    }

    let completed_at = events.iter().position(|ev| is_turn_completed(ev));
    let usage_at = events.iter().position(|ev| {
        matches!(
            &ev.kind,
            AppEventKind::Agent(env)
                if matches!(env.event, AgentEvent::Usage { usage, .. } if usage == FIRST_STEP_USAGE)
        )
    });
    assert!(
        usage_at < completed_at,
        "the first step's usage must be reported mid-turn: {usage_at:?} vs {completed_at:?}"
    );

    assert_eq!(handle.last_turn_usage(), LAST_STEP_USAGE);

    handle.shutdown().await;
}

#[tokio::test]
async fn slash_compact_archives_history_and_keeps_session() {
    let tmp = tempdir::TempDir::new("app-runtime-compact").unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let mock = MockProvider::new(vec![text_response("one"), text_response("the summary")]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock), session).await;

    assert_eq!(handle.prompt("hello").await.unwrap(), "one");
    assert_eq!(handle.session_id().as_deref(), Some("s1"));

    let mut rx = handle.subscribe();
    let out = handle.prompt("/compact").await.unwrap();
    assert_eq!(out, "context compacted: 10 \u{2192} 5 tokens");

    let mut saw_started = false;
    let mut completed = None;
    let mut compacted = None;
    while let Ok(ev) = rx.try_recv() {
        if let Some(reason) = history_change_reason(&ev) {
            compacted = Some(reason);
        }
        match compaction_of(&ev) {
            Some(CompactionEvent::Started) => saw_started = true,
            Some(CompactionEvent::Completed {
                before_tokens,
                after_tokens,
            }) => completed = Some((*before_tokens, *after_tokens)),
            _ => {}
        }
    }
    assert!(saw_started);
    assert_eq!(completed, Some((10, 5)));
    assert_eq!(compacted, Some(HistoryChangeReason::Compacted));

    let history = history(&handle);
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].role, Role::User);

    let new_id = handle.session_id().expect("session id after compact");
    assert_eq!(new_id, "s1");
    let archive = handle.state().levels.session.archive.unwrap();
    assert_eq!(archive.segments, 1);
    assert_eq!(archive.first_prompt, "hello");
    let page = Session::archive_page(
        &dir,
        &new_id,
        crate::session::ArchiveCursor::latest(&archive),
    )
    .unwrap();
    assert_eq!(page.messages.len(), 2);
    assert_eq!(page.messages[0].message.text(), "hello");
    assert_eq!(page.messages[1].message.text(), "one");
    assert!(page.earlier.is_none());
    let records = Session::open(&dir, &new_id)
        .await
        .unwrap()
        .load_records()
        .await
        .unwrap();
    assert!(records.iter().any(|r| matches!(
        r,
        Record::Message { message, .. } if message.role == Role::User
    )));
    handle.shutdown().await;
}

#[tokio::test]
async fn slash_compact_on_empty_history_notifies_without_provider_call() {
    let tmp = tempdir::TempDir::new("app-runtime-compact-empty").unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let mock = MockProvider::new(vec![]);
    let handle = spawn_app(&app, Box::new(mock)).await;
    assert_eq!(
        handle.prompt("/compact").await.unwrap(),
        "nothing to compact"
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn failed_compact_keeps_history_and_reports_error() {
    let tmp = tempdir::TempDir::new("app-runtime-compact-fail").unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let mock = MockProvider::new(vec![text_response("one")]);
    let handle = spawn_app(&app, Box::new(mock)).await;

    assert_eq!(handle.prompt("hello").await.unwrap(), "one");
    let err = handle.prompt("/compact").await.unwrap_err();
    assert!(err.to_string().contains("compact failed"), "got: {err}");
    assert_eq!(history(&handle).len(), 2);
    handle.shutdown().await;
}

#[tokio::test]
async fn auto_compact_triggers_when_context_exceeds_threshold() {
    let tmp = tempdir::TempDir::new("app-runtime-autocompact").unwrap();
    let app = AppBuilder::new(tmp.path());
    let provider = WindowedProvider::new(
        10_000,
        vec![
            response_with_usage("one", 9_000, 5),
            response_with_usage("the summary", 9_000, 5),
        ],
    );
    let session = Session::open(tmp.path(), "auto").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(provider), session).await;

    let mut rx = handle.subscribe();
    assert_eq!(handle.prompt("hello").await.unwrap(), "one");

    let completed = tokio::time::timeout(settle_timeout(), async {
        loop {
            let ev = rx.recv().await.expect("event stream open");
            if let Some(CompactionEvent::Completed {
                before_tokens,
                after_tokens,
            }) = compaction_of(&ev)
            {
                return (*before_tokens, *after_tokens);
            }
        }
    })
    .await
    .expect("auto-compaction should complete");
    assert_eq!(completed, (9_000, 5));
    assert_eq!(history(&handle).len(), 1);
    assert_eq!(handle.session_id().as_deref(), Some("auto"));
    assert_eq!(handle.state().levels.session.archive.unwrap().segments, 1);
    handle.shutdown().await;
}

#[tokio::test]
async fn oversized_drafts_leave_history_and_usage_untouched() {
    let tmp = tempdir::TempDir::new("draft-overflow").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let session = Session::open(&dir, "draft").await.unwrap();
    let provider = WindowedProvider::new(
        12_000,
        vec![
            response_with_usage("first", 2600, 10),
            text_response("next"),
        ],
    );
    let handle = spawn_app_session(&app, Box::new(provider), session.clone()).await;
    let big = "X".repeat(42_000);
    let mut events = handle.subscribe();
    for initial in [true, false] {
        let before = handle.state();
        // Also check a draft that only overflows once tools and system are included.
        for draft in [&big, &big, &big[..35_000]] {
            let err = handle.prompt(draft).await.unwrap_err();
            assert!(err.to_string().contains("Shorten or split"), "{err}");
            assert_eq!(history(&handle).len(), before.history.len());
            assert_eq!(
                handle.state().levels.last_turn_usage,
                before.levels.last_turn_usage
            );
        }
        let answer = handle.prompt("hi").await.unwrap();
        assert_eq!(answer, if initial { "first" } else { "next" });
    }
    assert_eq!(history(&handle).len(), 4);
    while let Ok(event) = events.try_recv() {
        assert!(compaction_of(&event).is_none());
    }
    handle.shutdown().await;
    let records = session.load_records().await.unwrap();
    assert_eq!(
        records
            .iter()
            .filter(|r| matches!(r, Record::Message { .. }))
            .count(),
        4
    );
    assert!(
        !std::fs::read_to_string(session.path())
            .unwrap()
            .contains(&big)
    );
}

#[tokio::test]
async fn preflight_compacts_only_old_messages_and_runs_the_draft_once() {
    let tmp = tempdir::TempDir::new("preflight-compact").unwrap();
    let app = AppBuilder::new(tmp.path());
    let mut provider = WindowedProvider::new(
        12_000,
        vec![
            text_response("first"),
            text_response("brief summary"),
            text_response("second"),
        ],
    );
    let requests = Arc::new(Mutex::new(Vec::new()));
    provider.image_requests = Some(requests.clone());
    let session = Session::open(tmp.path(), "auto").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(provider), session).await;
    let old = "a".repeat(18_000);
    let draft = "b".repeat(18_000);
    assert_eq!(handle.prompt(&old).await.unwrap(), "first");
    assert_eq!(handle.prompt(&draft).await.unwrap(), "second");
    assert_eq!(history(&handle).len(), 3);
    {
        let sent = requests.lock().unwrap();
        assert_eq!(sent.len(), 3);
        let body = |i: usize| serde_json::to_string(&sent[i].messages).unwrap();
        assert!(body(1).contains(&old) && !body(1).contains(&draft));
        assert!(body(2).contains("brief summary") && !body(2).contains(&old));
        assert_eq!(body(2).matches(&draft).count(), 1);
    }
    assert_eq!(handle.session_id().as_deref(), Some("auto"));
    assert_eq!(handle.state().levels.session.archive.unwrap().segments, 1);
    handle.shutdown().await;
}

#[tokio::test]
async fn preflight_respects_disabled_compaction_and_rechecks_after_one_summary() {
    for enabled in [false, true] {
        let tmp = tempdir::TempDir::new("preflight-limit").unwrap();
        let app = AppBuilder::new(tmp.path())
            .with_config(AppConfig {
                compact_threshold: if enabled { 0.9 } else { 0.0 },
                ..Default::default()
            })
            .await;
        let mut provider = WindowedProvider::new(
            12_000,
            vec![text_response("ok"), text_response(&"s".repeat(18_000))],
        );
        let requests = Arc::new(Mutex::new(Vec::new()));
        provider.image_requests = Some(requests.clone());
        let handle = spawn_app(&app, Box::new(provider)).await;
        handle.prompt(&"a".repeat(18_000)).await.unwrap();
        let draft = "b".repeat(18_000);
        let err = handle.prompt(&draft).await.unwrap_err();
        assert!(err.to_string().contains("context window"), "{err}");
        assert_eq!(requests.lock().unwrap().len(), if enabled { 2 } else { 1 });
        assert!(!user_texts(&history(&handle)).contains(&draft));
        handle.shutdown().await;
    }
}

#[tokio::test]
async fn cancelling_preflight_keeps_the_original_session_and_does_not_send() {
    let mut armed = arm_summary(CompactKind::Manual, CompactPoint::Before);
    armed.provider.info = gate_info(12_000);
    let calls = armed.provider.calls.clone();
    let (_tmp, handle, dir) = open_compact_session(Box::new(armed.provider)).await;
    handle.prompt(&"a".repeat(18_000)).await.unwrap();
    let before = compact_snap(&handle, &dir).await;
    let mut events = handle.subscribe();
    handle
        .submit(handle.classify(&"b".repeat(18_000)))
        .await
        .unwrap();
    tokio::time::timeout(settle_timeout(), armed.started)
        .await
        .unwrap()
        .unwrap();
    handle.cancel_compaction();
    let report = wait_compaction_cancelled(&handle, &mut events).await;
    assert_eq!(report.cancel_count, 1);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let after = compact_snap(&handle, &dir).await;
    assert_eq!(before.id, after.id);
    assert_eq!(before.history, after.history);
    assert_eq!(before.session_bytes, after.session_bytes);
    assert_eq!(before.files, after.files);
    handle.shutdown().await;
}

#[tokio::test]
async fn preflight_failure_preserves_the_original_conversation() {
    let tmp = tempdir::TempDir::new("preflight-failure").unwrap();
    let app = AppBuilder::new(tmp.path());
    let provider = WindowedProvider::new(12_000, vec![text_response("first")]);
    let handle = spawn_app(&app, Box::new(provider)).await;
    let big = "a".repeat(18_000);
    handle.prompt(&big).await.unwrap();
    let before = replay_shape(&history(&handle));
    let err = handle.prompt(&big).await.unwrap_err();
    assert!(err.to_string().contains("compact failed"), "{err}");
    assert_eq!(replay_shape(&history(&handle)), before);
    handle.shutdown().await;
}

#[tokio::test]
async fn auto_compact_skipped_when_window_unknown() {
    let tmp = tempdir::TempDir::new("app-runtime-autocompact-skip").unwrap();
    let app = AppBuilder::new(tmp.path());
    let mock = MockProvider::new(vec![
        response_with_usage("one", 1_000_000, 5),
        text_response("two"),
    ]);
    let handle = spawn_app(&app, Box::new(mock)).await;

    let mut rx = handle.subscribe();
    assert_eq!(handle.prompt("first").await.unwrap(), "one");
    assert_eq!(handle.prompt("second").await.unwrap(), "two");

    while let Ok(ev) = rx.try_recv() {
        assert!(
            compaction_of(&ev).is_none(),
            "no compaction should run without a known context window"
        );
    }
    assert_eq!(history(&handle).len(), 4);
    handle.shutdown().await;
}

#[tokio::test]
async fn slash_exit_returns_goodbye() {
    let tmp = tempdir::TempDir::new("app-runtime-exit-prompt").unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let mock = MockProvider::new(vec![]);
    let handle = spawn_app(&app, Box::new(mock)).await;
    assert_eq!(handle.prompt("/exit").await.unwrap(), "goodbye");
    handle.shutdown().await;
}

#[tokio::test]
async fn model_slash_model_only_restores_target_default() {
    let seen = recorder();
    let mut agents = agent_from(Box::new(RecordingProvider::new(seen.clone())));
    agents.main.set_model("gpt-4o");
    agents
        .main
        .set_reasoning_effort(Some(oven_llm::ReasoningEffort::Low));
    let handle = spawn_runtime(
        AppId::next(),
        agents,
        None,
        PathBuf::from("/tmp"),
        AppConfig::default(),
        None,
    );

    let out = handle.prompt("/model gpt-4o-turbo").await.unwrap();
    assert_eq!(out, "model switched to mock/gpt-4o-turbo");
    assert_eq!(
        handle.prompt("hello").await.unwrap(),
        "echo:mock/gpt-4o-turbo"
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn controls_are_served_during_setup_discovery() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tmp = tempdir::TempDir::new("app-setup-controls").unwrap();
    let handle = spawn_runtime(
        AppId::next(),
        agent_from(Box::new(MockProvider::new(vec![]))),
        None,
        tmp.path().to_owned(),
        AppConfig::default(),
        None,
    );
    let setup = format!(
        "/setup name=fixture api_key=dummy base_url=http://{} model=local protocol=completions",
        listener.local_addr().unwrap()
    );
    let mut events = handle.subscribe();
    handle.submit(handle.classify(&setup)).await.unwrap();
    let (socket, _) = tokio::time::timeout(Duration::from_secs(2), listener.accept())
        .await
        .unwrap()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(1), async {
        handle.set_mode(AgentMode::Plan).await.unwrap();
        assert!(
            !handle
                .respond(
                    oven_proto::UserRequestId::next(),
                    UserResponse::LoopLimit(LoopLimitDecision::Exit)
                )
                .await
        );
    })
    .await
    .expect("controls waited for discovery");
    assert!(handle.state().levels.planning);
    drop(socket);
    drop(listener);
    wait_settled(&mut events).await;
    assert_eq!(handle.model(), "fixture/local");
    assert!(handle.state().levels.planning);
    handle.shutdown().await;
}

#[tokio::test]
async fn ollama_discovery_drives_both_the_menu_and_native_chat() {
    use oven_llm::EffortSupport;
    use serde_json::json;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{body_partial_json, path},
    };

    let server = MockServer::start().await;
    Mock::given(path("/api/tags"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"models":[
            {"name":"team/model:8b"}, {"name":"switch"}, {"name":"plain"}, {"name":"legacy"}
        ]})))
        .expect(1)
        .mount(&server)
        .await;
    for (id, values) in [
        ("team/model:8b", json!(["low", "medium", "high"])),
        ("switch", json!([true, false])),
        ("plain", json!([false])),
    ] {
        Mock::given(path("/api/show"))
            .and(body_partial_json(json!({"model":id})))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"thinking":{"values":values}})),
            )
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(path("/api/chat")).and(body_partial_json(json!({"model":"team/model:8b","think":"high"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"model":"team/model:8b","message":{"role":"assistant","content":"OK"},"done":true,"done_reason":"stop"})))
        .expect(1).mount(&server).await;
    let tmp = tempdir::TempDir::new("ollama-effort").unwrap();
    let handle = spawn_runtime(
        AppId::next(),
        agent_from(Box::new(MockProvider::new(vec![]))),
        None,
        tmp.path().to_owned(),
        AppConfig::default(),
        None,
    );
    wait_setup(
        &handle,
        &format!(
            "/setup name=ollama model=team/model:8b protocol=ollama base_url={}/api",
            server.uri()
        ),
    )
    .await;
    let levels = handle.state().levels;
    let support = |name: &str| {
        levels
            .models
            .iter()
            .find(|m| m.id == name)
            .unwrap()
            .effort_support
            .clone()
    };
    assert_eq!(support("ollama/switch"), EffortSupport::Toggle);
    assert_eq!(support("ollama/plain"), EffortSupport::Unsupported);
    assert_eq!(support("ollama/legacy"), EffortSupport::Unknown);
    assert_eq!(
        support("ollama/team/model:8b").choices(),
        &[
            ReasoningEffort::Low,
            ReasoningEffort::Medium,
            ReasoningEffort::High
        ]
    );
    let notice = handle
        .prompt("/model ollama/team/model:8b max")
        .await
        .unwrap();
    assert!(notice.contains("effort: high"), "{notice}");
    assert_eq!(handle.prompt("test").await.unwrap(), "OK");
    handle.shutdown().await;
}

#[tokio::test]
async fn setup_retries_rejected_provider_and_keeps_other_discovered_models() {
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

    let server = MockServer::start().await;
    Mock::given(path("/bad/models"))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/good/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "data": [{"id": "extra"}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let tmp = tempdir::TempDir::new("app-setup-retry").unwrap();
    let config = tmp.path().join("config.toml");
    let handle = spawn_runtime(
        AppId::next(),
        agent_from(Box::new(MockProvider::new(vec![]))),
        None,
        tmp.path().to_path_buf(),
        AppConfig::default(),
        Some(config.clone()),
    );
    let setup = |route: &str| {
        format!(
            "/setup name=fixture api_key=dummy base_url={}/{route} model=local protocol=completions",
            server.uri()
        )
    };
    let mut events = handle.subscribe();
    handle.submit(handle.classify(&setup("bad"))).await.unwrap();
    wait_settled(&mut events).await;
    assert!(!config.exists());
    assert!(handle.configured_providers().is_empty());
    wait_setup(&handle, &setup("good")).await;
    assert_eq!(handle.state().levels.model, "fixture/local");
    wait_setup(&handle, "/setup name=fixture model=another").await;
    assert_eq!(handle.state().levels.model, "fixture/another");
    assert!(
        handle
            .state()
            .levels
            .models
            .iter()
            .any(|m| m.id == "fixture/extra")
    );
    wait_setup(
        &handle,
        "/setup name=deepseek api_key=dummy base_url=http://127.0.0.1:1/v1",
    )
    .await;
    let levels = handle.state().levels;
    assert_eq!(levels.model, "deepseek/deepseek-v4-flash");
    assert!(levels.models.iter().any(|m| m.id == "fixture/extra"));
    handle.shutdown().await;
}

#[tokio::test]
async fn setup_slash_persists_and_registers_provider() {
    let tmp = tempdir::TempDir::new("app-runtime-setup").unwrap();
    let cfg_path = tmp.path().join("config.toml");
    let agents = agent_from(Box::new(MockProvider::new(vec![])));
    let handle = spawn_runtime(
        AppId::next(),
        agents,
        None,
        tmp.path().to_path_buf(),
        AppConfig::default(),
        Some(cfg_path.clone()),
    );

    let mut rx = handle.subscribe();
    handle
        .submit(
            handle.classify("/setup name=deepseek api_key=sk-test base_url=http://127.0.0.1:1/v1"),
        )
        .await
        .unwrap();
    let mut out = String::new();
    loop {
        match rx.recv().await {
            Some(ev) => {
                if let Some(text) = notification(&ev) {
                    out.push_str(text);
                    break;
                }
                if matches!(ev.kind, AppEventKind::Error(_)) {
                    panic!("setup failed: {ev:?}");
                }
            }
            None => panic!("channel closed before notify"),
        }
    }
    assert!(out.contains("provider updated"));
    assert!(out.contains("name=deepseek"));
    assert!(!out.contains("kind="));
    assert!(out.contains("model=deepseek-v4-flash"));
    assert!(out.contains("base_url=http://127.0.0.1:1/v1"));
    assert!(out.contains("api_key=(set)"));
    assert!(!out.contains("sk-test"));
    assert!(out.contains(cfg_path.to_str().unwrap()));

    let saved = std::fs::read_to_string(&cfg_path).unwrap();
    assert!(saved.contains("active = \"deepseek\""));
    assert!(!saved.contains("kind"));
    assert!(saved.contains("model = \"deepseek-v4-flash\""));
    assert!(saved.contains("base_url = \"http://127.0.0.1:1/v1\""));
    assert!(saved.contains("api_key = \"sk-test\""));
    assert!(!saved.contains("reasoning_effort"));
    assert!(!out.contains("reasoning_effort="));

    let current = handle.prompt("/model").await.unwrap();
    assert!(current.contains("reasoning effort: default"));
    handle.shutdown().await;
}

/// `/setup` rebuilds the router from config, so a vendor configured earlier
/// has to stay registered: switching to it must still resolve afterwards.
#[tokio::test]
async fn setup_registers_without_dropping_existing_vendor() {
    let tmp = tempdir::TempDir::new("app-runtime-setup-keep").unwrap();
    let agents = agent_from(Box::new(MockProvider::new(vec![])));
    let handle = spawn_runtime(
        AppId::next(),
        agents,
        None,
        tmp.path().to_path_buf(),
        AppConfig::default(),
        None,
    );

    let notice = wait_setup(
        &handle,
        "/setup name=xai api_key=xai-key base_url=http://127.0.0.1:1/v1",
    )
    .await;
    assert!(notice.contains("base_url=http://127.0.0.1:1/v1"));
    wait_setup(
        &handle,
        "/setup name=deepseek api_key=sk-test base_url=http://127.0.0.1:1/v1",
    )
    .await;

    let providers = handle.configured_providers();
    assert!(providers.contains(&"xai".to_string()), "{providers:?}");
    assert!(providers.contains(&"deepseek".to_string()), "{providers:?}");
    let switched = handle.prompt("/model xai/grok-4.6").await.unwrap();
    assert!(
        switched.contains("model switched to xai/grok-4.6"),
        "{switched}"
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn model_slash_persists_model_and_effort() {
    let tmp = tempdir::TempDir::new("app-runtime-model-save").unwrap();
    let cfg_path = tmp.path().join("config.toml");
    let agents = agent_from(Box::new(MockProvider::new(vec![])));
    let handle = spawn_runtime(
        AppId::next(),
        agents,
        None,
        tmp.path().to_path_buf(),
        AppConfig::default(),
        Some(cfg_path.clone()),
    );

    let out = handle.prompt("/model gpt-4o-turbo high").await.unwrap();
    assert!(out.contains("model switched to mock/gpt-4o-turbo (effort: high)"));
    assert!(out.contains(cfg_path.to_str().unwrap()));

    let saved = std::fs::read_to_string(&cfg_path).unwrap();
    assert!(saved.contains("active = \"mock\""));
    assert!(saved.contains("[providers.mock]"));
    assert!(saved.contains("model = \"gpt-4o-turbo\""));
    assert!(saved.contains("reasoning_effort = \"high\""));
    handle.shutdown().await;
}

#[tokio::test]
async fn model_effort_round_trips_and_reset_removes_only_the_target() {
    let tmp = tempdir::TempDir::new("oven-effort").unwrap();
    let path = tmp.path().join("config.toml");
    let handle = spawn_runtime(
        AppId::next(),
        agent_from(Box::new(MockProvider::new(vec![]))),
        None,
        tmp.path().to_path_buf(),
        AppConfig::default(),
        Some(path.clone()),
    );
    for (args, expected) in [
        ("one high", "high"),
        ("two", "default"),
        ("two none", "none"),
        ("one", "high"),
        ("one default", "default"),
        ("two", "none"),
        ("one", "default"),
    ] {
        handle.prompt(&format!("/model {args}")).await.unwrap();
        let summary = handle.prompt("/model").await.unwrap();
        assert!(
            summary.contains(&format!("reasoning effort: {expected})")),
            "{args}: {summary}"
        );
        let saved = AppConfig::load_file(&path).await.unwrap().unwrap();
        let active = saved.active_provider_config().unwrap();
        assert_eq!(
            active
                .reasoning_effort
                .unwrap_or(ReasoningEffort::Default)
                .to_string(),
            expected
        );
    }
    let mut saved = AppConfig::load_file(&path).await.unwrap().unwrap();
    let provider = saved.active_provider_config_mut().unwrap();
    assert_eq!(provider.model_efforts["two"], ReasoningEffort::Off);
    provider.merge_fields(&ProviderConfig {
        model: Some("two".into()),
        ..Default::default()
    });
    assert_eq!(provider.reasoning_effort, Some(ReasoningEffort::Off));
    handle.shutdown().await;
}

#[tokio::test]
async fn setup_uses_target_provider_reasoning_effort() {
    let tmp = tempdir::TempDir::new("app-runtime-setup-keep-effort").unwrap();
    let cfg_path = tmp.path().join("config.toml");
    let mut agents = agent_from(Box::new(MockProvider::new(vec![])));
    agents
        .main
        .set_reasoning_effort(Some(oven_llm::ReasoningEffort::High));
    let handle = spawn_runtime(
        AppId::next(),
        agents,
        None,
        tmp.path().to_path_buf(),
        AppConfig {
            active_provider: ProviderSelection {
                name: "mock".into(),
            },
            providers: [(
                "mock".into(),
                ProviderConfig {
                    name: Some("mock".into()),
                    reasoning_effort: Some(oven_llm::ReasoningEffort::High),
                    ..Default::default()
                },
            )]
            .into_iter()
            .collect(),
            ..AppConfig::default()
        },
        Some(cfg_path.clone()),
    );

    let mut rx = handle.subscribe();
    handle
        .submit(
            handle.classify("/setup name=deepseek api_key=sk-test base_url=http://127.0.0.1:1/v1"),
        )
        .await
        .unwrap();
    loop {
        match rx.recv().await {
            Some(ev)
                if notification(&ev).is_some() || matches!(ev.kind, AppEventKind::Error(_)) =>
            {
                break;
            }
            Some(_) => {}
            None => panic!("channel closed before notify"),
        }
    }
    let current = handle.prompt("/model").await.unwrap();
    assert!(current.contains("reasoning effort: default"));
    let saved = std::fs::read_to_string(&cfg_path).unwrap();
    assert!(!saved.contains("reasoning_effort"));
    handle.shutdown().await;
}

async fn wait_setup(handle: &App, input: &str) -> String {
    let mut rx = handle.subscribe();
    handle.submit(handle.classify(input)).await.unwrap();
    loop {
        match rx.recv().await {
            Some(ev) => {
                if let Some(text) = notification(&ev) {
                    return text.to_string();
                }
                if let AppEventKind::Error(message) = &ev.kind {
                    panic!("setup failed: {message}");
                }
            }
            None => panic!("channel closed before notify"),
        }
    }
}

#[tokio::test]
async fn setup_persists_multiple_vendors_and_reuses_saved_key() {
    let tmp = tempdir::TempDir::new("app-runtime-setup-multi").unwrap();
    let cfg_path = tmp.path().join("config.toml");
    let agents = agent_from(Box::new(MockProvider::new(vec![])));
    let handle = spawn_runtime(
        AppId::next(),
        agents,
        None,
        tmp.path().to_path_buf(),
        AppConfig::default(),
        Some(cfg_path.clone()),
    );

    wait_setup(
        &handle,
        "/setup name=deepseek api_key=sk-ds base_url=http://127.0.0.1:1/v1",
    )
    .await;
    wait_setup(
        &handle,
        "/setup name=xai api_key=xai-key base_url=http://127.0.0.1:1/v1",
    )
    .await;

    let saved = std::fs::read_to_string(&cfg_path).unwrap();
    assert!(saved.contains("[providers.deepseek]"));
    assert!(saved.contains("[providers.xai]"));
    assert!(saved.contains("sk-ds"));
    assert!(saved.contains("xai-key"));
    assert_eq!(handle.provider_view().name.as_deref(), Some("xai"));

    let out = wait_setup(&handle, "/setup name=deepseek").await;
    assert!(out.contains("name=deepseek"));
    assert_eq!(handle.provider_view().name.as_deref(), Some("deepseek"));
    let saved = std::fs::read_to_string(&cfg_path).unwrap();
    assert!(saved.contains("sk-ds"));
    assert!(saved.contains("xai-key"));

    let switched = handle.prompt("/model xai/grok-4.6").await.unwrap();
    assert!(
        switched.contains("model switched to xai/grok-4.6"),
        "{switched}"
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn settings_save_keeps_the_session_and_saved_selection() {
    let tmp = tempdir::TempDir::new("app-settings-save").unwrap();
    let path = tmp.path().join("config.toml");
    let handle = spawn_runtime(
        AppId::next(),
        agent_from(Box::new(MockProvider::new(vec![]))),
        None,
        tmp.path().to_owned(),
        AppConfig::empty(),
        Some(path.clone()),
    );
    wait_setup(
        &handle,
        "/setup name=deepseek api_key=example base_url=http://127.0.0.1:1/v1 model=deepseek-v4-flash",
    ).await;
    handle
        .prompt("/model deepseek/deepseek-v4-flash high")
        .await
        .unwrap();
    let original = handle.state().levels;
    assert_eq!(original.reasoning_effort, Some(ReasoningEffort::High));
    for input in [
        "/setup name=ollama protocol=ollama base_url=http://127.0.0.1:1 model=qwen3.5:9b activate=false",
        "/setup name=ollama model=ollama/team/code:7b context_window=64000 activate=false",
        "/setup name=ollama alternate_url=http://127.0.0.1:2 activate=false",
        "/setup name=deepseek model=deepseek-v4-pro model_reasoning=toggle activate=false",
        "/setup name=deepseek model=manual activate=false",
    ] {
        let notice = wait_setup(&handle, input).await;
        if input.contains("model=manual") {
            assert!(notice.contains("model=manual"), "{notice}");
        }
        let levels = handle.state().levels;
        assert_eq!(levels.model, original.model, "{input}");
        assert_eq!(levels.reasoning_effort, original.reasoning_effort);
        assert_eq!(levels.provider, original.provider);
        let saved = AppConfig::load_file(&path).await.unwrap().unwrap();
        assert_eq!(saved.active_provider.name, "deepseek");
        assert_eq!(
            saved.providers["deepseek"].model.as_deref(),
            Some("deepseek-v4-flash")
        );
        assert_eq!(
            saved.providers["ollama"].model.as_deref(),
            Some("qwen3.5:9b")
        );
    }
    let levels = handle.state().levels;
    let local = &levels.provider_settings["ollama"];
    assert_eq!(local.base_url.as_deref(), Some("http://127.0.0.1:1"));
    assert_eq!(local.alternate_urls, ["http://127.0.0.1:2"]);
    assert_eq!(
        local.models["ollama/team/code:7b"].context_window,
        Some(64000)
    );
    assert_eq!(
        levels.provider_settings["deepseek"].models["deepseek-v4-pro"].reasoning,
        Some(oven_llm::EffortSupport::Toggle)
    );
    for id in [
        "ollama/qwen3.5:9b",
        "ollama/team/code:7b",
        "deepseek/manual",
    ] {
        assert_eq!(
            levels.models.iter().filter(|m| m.id == id).count(),
            1,
            "{id}"
        );
    }
    // A different window can change the saved selection while settings are open.
    AppConfig::save_provider_at(
        &path,
        &ProviderConfig {
            name: Some("ollama".into()),
            model: Some("other".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    wait_setup(&handle, "/setup name=deepseek model=extra activate=false").await;
    wait_setup(&handle, "/setup name=ollama model=extra activate=false").await;
    let saved = AppConfig::load_file(&path).await.unwrap().unwrap();
    assert_eq!(saved.active_provider.name, "ollama");
    assert_eq!(saved.providers["ollama"].model.as_deref(), Some("other"));
    assert_eq!(handle.state().levels.model, original.model);
    handle.prompt("/model ollama/qwen3.5:9b").await.unwrap();
    assert_eq!(handle.state().levels.model, "ollama/qwen3.5:9b");
    handle.shutdown().await;
    let saved = AppConfig::load_file(&path).await.unwrap().unwrap();
    assert_eq!(saved.active_provider.name, "ollama");
    assert_eq!(
        saved.providers["ollama"].models["ollama/team/code:7b"].context_window,
        Some(64000)
    );
    assert!(saved.providers["deepseek"].models.contains_key("manual"));
}

#[tokio::test]
async fn offline_provider_default_survives_discovery_without_a_declaration() {
    let tmp = tempdir::TempDir::new("app-offline-model").unwrap();
    let config: AppConfig = toml::from_str(
        r#"
active = "deepseek"
[providers.deepseek]
api_key = "example"
model = "deepseek-v4-flash"
base_url = "http://127.0.0.1:1/v1"
[providers.ollama]
model = "team/qwen:9b"
base_url = "http://127.0.0.1:1"
"#,
    )
    .unwrap();
    let handle = spawn_runtime(
        AppId::next(),
        agent_from(Box::new(MockProvider::new(vec![]))),
        None,
        tmp.path().to_owned(),
        config,
        None,
    );
    wait_state(&handle, |s| !s.levels.models.is_empty()).await;
    let levels = handle.state().levels;
    assert!(
        levels
            .configured_providers
            .iter()
            .any(|slug| slug == "ollama")
    );
    assert!(
        levels.models.iter().any(|m| m.id == "ollama/team/qwen:9b"),
        "{:?}",
        levels.models
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn setup_keeps_manual_models_and_reuses_only_the_target_providers_key() {
    let tmp = tempdir::TempDir::new("app-setup-shared").unwrap();
    let path = tmp.path().join("config.toml");
    let config: AppConfig = toml::from_str(
        r#"
active = "other"
[providers.other]
api_key = "other-key"
base_url = "http://127.0.0.1:1"
model = "first"
[providers.gateway]
api_key = "gateway-key"
base_url = "http://127.0.0.1:1/v1"
alternate_urls = ["http://127.0.0.1:1/backup"]
protocol = "responses"
model = "original"
context_window = 64000
"#,
    )
    .unwrap();
    AppConfig::save_at(&path, &config).await.unwrap();
    let handle = spawn_runtime(
        AppId::next(),
        agent_from(Box::new(MockProvider::new(vec![]))),
        None,
        tmp.path().to_path_buf(),
        config,
        Some(path.clone()),
    );
    wait_setup(&handle, "/setup name=gateway model=second").await;
    wait_setup(
        &handle,
        "/setup name=gateway model=third context_window=128000",
    )
    .await;
    let levels = handle.state().levels;
    for id in ["gateway/original", "gateway/second", "gateway/third"] {
        assert!(levels.models.iter().any(|m| m.id == id), "{id}");
    }
    assert_eq!(levels.model, "gateway/third");
    assert_eq!(levels.context_window, Some(128000));
    assert!(levels.provider.has_api_key);
    let saved = AppConfig::load_file(&path).await.unwrap().unwrap();
    let provider = &saved.providers["gateway"];
    assert_eq!(provider.api_key.as_deref(), Some("gateway-key"));
    assert_eq!(provider.view(), levels.provider);
    assert_eq!(provider.models.len(), 3);
    assert_eq!(
        provider.view().alternate_urls,
        ["http://127.0.0.1:1/backup"]
    );
    assert_eq!(provider.protocol, Some(oven_llm::ProviderKind::Responses));
    assert_eq!(
        saved.providers["other"].api_key.as_deref(),
        Some("other-key")
    );

    let mut rotated = saved;
    rotated.providers.get_mut("gateway").unwrap().api_key = Some("rotated".into());
    AppConfig::save_at(&path, &rotated).await.unwrap();
    handle.prompt("/model gateway/second").await.unwrap();
    assert_eq!(handle.state().levels.context_window, Some(64000));
    wait_setup(&handle, "/setup name=gateway model=fourth").await;
    handle.shutdown().await;
    let saved = AppConfig::load_file(&path).await.unwrap().unwrap();
    assert_eq!(
        saved.providers["gateway"].api_key.as_deref(),
        Some("rotated")
    );
}

#[tokio::test]
async fn builtin_reasoning_settings_restore_deepseek_after_clearing_overrides() {
    use oven_llm::EffortSupport;
    let tmp = tempdir::TempDir::new("builtin-reasoning").unwrap();
    let path = tmp.path().join("config.toml");
    let config: AppConfig = toml::from_str(
        r#"
active = "deepseek"
[providers.deepseek]
api_key = "saved-key"
model = "deepseek-v4-flash"
base_url = "http://127.0.0.1:1/v1"
"#,
    )
    .unwrap();
    AppConfig::save_at(&path, &config).await.unwrap();
    let handle = spawn_runtime(
        AppId::next(),
        agent_from(Box::new(MockProvider::new(vec![]))),
        None,
        tmp.path().to_owned(),
        config,
        Some(path.clone()),
    );
    wait_setup(&handle, "/setup name=deepseek reasoning=toggle").await;
    assert_eq!(
        handle.state().levels.effort_support(),
        EffortSupport::Toggle
    );
    wait_setup(
        &handle,
        "/setup name=deepseek model=deepseek-v4-flash model_reasoning=low,high",
    )
    .await;
    let levels = handle.state().levels;
    let saved = &levels.provider_settings["deepseek"];
    assert_eq!(saved.reasoning, Some(EffortSupport::Toggle));
    assert_eq!(
        saved.models["deepseek-v4-flash"].reasoning,
        Some(levels.effort_support())
    );
    assert_eq!(
        levels.effort_support().levels(),
        &[ReasoningEffort::Low, ReasoningEffort::High]
    );
    assert!(
        levels.models.iter().any(
            |m| m.id == "deepseek/deepseek-v4-pro" && m.effort_support == EffortSupport::Toggle
        )
    );
    wait_setup(
        &handle,
        "/setup name=deepseek model=deepseek-v4-flash model_reasoning=-",
    )
    .await;
    assert_eq!(
        handle.state().levels.effort_support(),
        EffortSupport::Toggle
    );
    wait_setup(&handle, "/setup name=deepseek reasoning=-").await;
    assert_eq!(
        handle.state().levels.effort_support(),
        oven_llm::model_support(&ProviderName::DeepSeek, "deepseek-v4-flash")
    );
    handle.shutdown().await;
    let restored = AppConfig::load_file(&path).await.unwrap().unwrap();
    let provider = &restored.providers["deepseek"];
    assert!(provider.metadata.reasoning.is_none());
    assert!(provider.models.values().all(|m| m.reasoning.is_none()));
    assert_eq!(provider.api_key.as_deref(), Some("saved-key"));
}

#[tokio::test]
async fn setup_reasoning_restores_inheritance_in_the_router_and_on_disk() {
    use oven_llm::EffortSupport;
    let tmp = tempdir::TempDir::new("app-setup-reasoning").unwrap();
    let path = tmp.path().join("config.toml");
    let config: AppConfig = toml::from_str(
        r#"
active = "gateway"
[providers.gateway]
api_key = "saved-key"
base_url = "http://127.0.0.1:1/v1"
protocol = "completions"
model = "one"
reasoning = "toggle"
[providers.gateway.models.one]
supports_vision = false
context_window = 65536
[providers.gateway.models.two]
reasoning = "fixed"
"#,
    )
    .unwrap();
    AppConfig::save_at(&path, &config).await.unwrap();
    let handle = spawn_runtime(
        AppId::next(),
        agent_from(Box::new(MockProvider::new(vec![]))),
        None,
        tmp.path().to_owned(),
        config,
        Some(path.clone()),
    );
    let settings = &handle.state().levels.provider_settings["gateway"];
    assert_eq!(settings.reasoning, Some(EffortSupport::Toggle));
    assert!(settings.models["one"].reasoning.is_none());
    wait_setup(
        &handle,
        "/setup name=gateway model=one model_reasoning=high,none,low,low",
    )
    .await;
    let levels = handle.state().levels;
    assert_eq!(
        levels.effort_support().levels(),
        &[
            ReasoningEffort::Off,
            ReasoningEffort::Low,
            ReasoningEffort::High
        ]
    );
    assert_eq!(
        levels.provider_settings["gateway"].models["one"].reasoning,
        Some(levels.effort_support())
    );
    wait_setup(&handle, "/setup name=gateway model=one model_reasoning=-").await;
    assert_eq!(
        handle.state().levels.effort_support(),
        EffortSupport::Toggle
    );
    wait_setup(&handle, "/setup name=gateway base_url=http://127.0.0.1:1/v1 protocol=completions reasoning=1024..8192").await;
    assert_eq!(
        handle.state().levels.effort_support(),
        EffortSupport::Budget {
            min: 1024,
            max: 8192
        }
    );
    wait_setup(&handle, "/setup name=gateway reasoning=-").await;
    assert_eq!(
        handle.state().levels.effort_support(),
        EffortSupport::Unknown
    );
    handle.shutdown().await;
    let saved = AppConfig::load_file(&path).await.unwrap().unwrap();
    let p = &saved.providers["gateway"];
    assert!(p.metadata.reasoning.is_none());
    assert!(p.models["one"].reasoning.is_none());
    assert_eq!(p.models["one"].context_window, Some(65536));
    assert_eq!(p.models["one"].supports_vision, Some(false));
    assert_eq!(
        p.models["two"].reasoning.as_ref().unwrap().0,
        EffortSupport::Fixed
    );
    assert_eq!(p.api_key.as_deref(), Some("saved-key"));
}

#[tokio::test]
async fn setup_new_vendor_without_key_errors() {
    let tmp = tempdir::TempDir::new("app-runtime-setup-need-key").unwrap();
    let agents = agent_from(Box::new(MockProvider::new(vec![])));
    let handle = spawn_runtime(
        AppId::next(),
        agents,
        None,
        tmp.path().to_path_buf(),
        AppConfig::default(),
        None,
    );
    let err = handle.prompt("/setup name=xai").await.unwrap_err();
    assert!(
        err.to_string().contains("api_key required"),
        "unexpected error: {err}"
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn open_session_without_api_key_starts() {
    let tmp = tempdir::TempDir::new("app-first-run").unwrap();
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let app = AppBuilder::new(tmp.path());
    let handle = app.open_session_in(&dir, None).await.unwrap();
    handle.shutdown().await;
}

/// Write a session file whose meta records `working_dir`.
fn write_session_with_working_dir(dir: &Path, id: &str, working_dir: Option<&str>) {
    std::fs::create_dir_all(dir).unwrap();
    let meta = Record::SessionMeta(oven_proto::SessionMeta {
        archive: None,
        title: None,
        root: canonical_root(dir),
        created_at: 1,
        format_version: SESSION_FORMAT_VERSION,
        working_dir: working_dir.map(str::to_string),
    });
    std::fs::write(
        dir.join(format!("{id}.jsonl")),
        format!("{}\n", serde_json::to_string(&meta).unwrap()),
    )
    .unwrap();
}

#[tokio::test]
async fn a_session_resumed_in_another_directory_says_so() {
    let tmp = tempdir::TempDir::new("app-session-elsewhere").unwrap();
    let dir = tmp.path().join("sessions");
    write_session_with_working_dir(&dir, "elsewhere", Some("/elsewhere"));

    let app = AppBuilder::new(tmp.path());
    let handle = app.open_session_in(&dir, Some("elsewhere")).await.unwrap();
    let notice = handle
        .startup_notice()
        .expect("a session started elsewhere must say so");
    assert!(notice.contains("/elsewhere"), "{notice}");
    handle.shutdown().await;
}

#[tokio::test]
async fn session_writer_is_released_on_shutdown() {
    let tmp = tempdir::TempDir::new("app-session-writer").unwrap();
    let dir = tmp.path().join("sessions");
    write_session_with_working_dir(&dir, "shared", Some(&canonical_root(tmp.path())));
    let builder = AppBuilder::new(tmp.path());
    let handle = builder.open_session_in(&dir, Some("shared")).await.unwrap();
    assert!(!handle.is_read_only());
    let first = builder.open_session_in(&dir, Some("shared")).await.unwrap();
    let second = builder.open_session_in(&dir, Some("shared")).await.unwrap();
    for reader in [&first, &second] {
        assert!(reader.is_read_only());
        assert!(reader.state().levels.session.read_only);
        assert_eq!(reader.session_id().as_deref(), Some("shared"));
        for command in [
            Command::Submit {
                input: Input::Chat("no write".into()),
            },
            Command::Rewind,
            Command::SetMode {
                mode: AgentMode::Plan,
            },
        ] {
            assert!(matches!(
                reader.apply(command).await,
                Err(crate::AppError::Session(SessionError::ReadOnly))
            ));
        }
    }
    first.shutdown().await;
    handle.set_mode(AgentMode::Plan).await.unwrap();
    handle.shutdown().await;
    let again = builder.open_session_in(&dir, Some("shared")).await.unwrap();
    assert!(!again.is_read_only());
    assert!(second.rewind().await.is_err());
    second.shutdown().await;
    again.shutdown().await;
}

#[tokio::test]
async fn session_reader_follows_append_and_rewind_without_writing() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("sessions");
    let writer = Session::open(&dir, "shared")
        .await
        .unwrap()
        .lock_writer()
        .await
        .unwrap();
    let record = |text: &str| Record::Message {
        timestamp: 1,
        message: Message::user_text(text),
        model: None,
    };
    writer.append_records(&[record("first")]).await.unwrap();
    let open = AppBuilder::new(tmp.path());
    let reader = open.open_session_in(&dir, Some("shared")).await.unwrap();
    let mut rx = reader.watch_state();
    assert!(reader.is_read_only());
    assert_eq!(reader.state().history.len(), 1);
    let wait = |n| move |s: &AppState| s.history.len() == n;
    writer.append_records(&[record("second")]).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), rx.wait_for(wait(2)))
        .await
        .unwrap()
        .unwrap();
    writer.overwrite(&[record("rewound")]).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), rx.wait_for(wait(1)))
        .await
        .unwrap()
        .unwrap();
    assert!(reader.prompt("/clear").await.is_err());
    reader.shutdown().await;
    assert_eq!(writer.load_records().await.unwrap().len(), 1);
    assert!(!dir.join("cwd_latest.json").exists());
    assert!(!dir.join("shared.plugins.json").exists());
    assert!(!tmp.path().join("traces").exists());
}

#[tokio::test]
async fn live_session_reader_tolerates_an_incomplete_last_record_only() {
    let tmp = tempfile::tempdir().unwrap();
    let writer = Session::open(tmp.path(), "busy")
        .await
        .unwrap()
        .lock_writer()
        .await
        .unwrap();
    std::fs::write(writer.path(), b"{\"type\":").unwrap();
    assert!(writer.load_records().await.is_err());
    let builder = AppBuilder::new(tmp.path());
    let reader = builder
        .open_session_in(tmp.path(), Some("busy"))
        .await
        .unwrap();
    assert!(reader.is_read_only());
    reader.shutdown().await;
    std::fs::write(writer.path(), b"{\"type\":\n").unwrap();
    assert!(
        builder
            .open_session_in(tmp.path(), Some("busy"))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_session_resumed_in_the_same_directory_says_nothing() {
    let tmp = tempdir::TempDir::new("app-session-same").unwrap();
    let dir = tmp.path().join("sessions");
    write_session_with_working_dir(&dir, "same", Some(&canonical_root(tmp.path())));

    let app = AppBuilder::new(tmp.path());
    let handle = app.open_session_in(&dir, Some("same")).await.unwrap();
    assert!(handle.startup_notice().is_none());
    handle.shutdown().await;
}

#[tokio::test]
async fn a_session_without_a_working_dir_is_ignored() {
    let tmp = tempdir::TempDir::new("app-session-old").unwrap();
    let dir = tmp.path().join("sessions");
    write_session_with_working_dir(&dir, "old", None);

    let app = AppBuilder::new(tmp.path());
    let handle = app.open_session_in(&dir, Some("old")).await.unwrap();
    assert!(handle.startup_notice().is_none());
    handle.shutdown().await;
}

#[tokio::test]
async fn a_resumed_session_keeps_the_format_it_was_written_in() {
    let tmp = tempdir::TempDir::new("app-session-format").unwrap();
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    // A session file written before the meta recorded the format: it says
    // nothing about the version it is in.
    let message = Record::Message {
        timestamp: 1,
        model: None,
        message: Message::user_text("old"),
    };
    std::fs::write(
        dir.join("s1.jsonl"),
        format!("{}\n", serde_json::to_string(&message).unwrap()),
    )
    .unwrap();

    let app = AppBuilder::new(tmp.path());
    let handle = app.open_session_in(&dir, Some("s1")).await.unwrap();
    let mut sub = handle.subscribe();
    handle.rewind().await.unwrap();
    wait_rewound(&mut sub).await;
    handle.shutdown().await;

    let text = std::fs::read_to_string(dir.join("s1.jsonl")).unwrap();
    assert!(
        text.contains(r#""format_version":1"#),
        "a session keeps the format it was written in: {text}"
    );
    assert!(
        !text.contains("working_dir"),
        "a format that does not know the working directory does not get one: {text}"
    );
}

#[tokio::test]
async fn spawn_without_api_key_still_errors() {
    let tmp = tempdir::TempDir::new("app-headless-no-key").unwrap();
    let app = AppBuilder::new(tmp.path());
    if !app.config().needs_setup() {
        return;
    }
    let err = match app.open().await {
        Ok(_) => panic!("headless spawn should fail without an API key"),
        Err(e) => e,
    };
    assert!(
        err.to_string().contains("no API key"),
        "unexpected error: {err}"
    );
}

#[tokio::test]
async fn setup_slash_rejects_kind() {
    let tmp = tempdir::TempDir::new("app-runtime-setup-bad").unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let handle = spawn_app(&app, Box::new(MockProvider::new(vec![]))).await;
    let err = handle.prompt("/setup kind=chat").await.unwrap_err();
    assert!(err.to_string().contains("kind is no longer used"));
    handle.shutdown().await;
}

#[tokio::test]
async fn spawn_applies_configured_reasoning_effort() {
    let tmp = tempdir::TempDir::new("app-spawn-effort").unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path())
        .with_config(AppConfig {
            active_provider: ProviderSelection {
                name: "mock".into(),
            },
            providers: [(
                "mock".into(),
                ProviderConfig {
                    name: Some("mock".into()),
                    reasoning_effort: Some(oven_llm::ReasoningEffort::Medium),
                    ..Default::default()
                },
            )]
            .into_iter()
            .collect(),
            ..AppConfig::default()
        })
        .await;
    let handle = spawn_app(&app, Box::new(MockProvider::new(vec![]))).await;
    let out = handle.prompt("/model").await.unwrap();
    assert!(out.contains("reasoning effort: medium"));
    handle.shutdown().await;
}

#[tokio::test]
async fn session_persists_across_spawns() {
    let tmp = tempdir::TempDir::new("app-runtime-sess").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();

    let mock1 = MockProvider::new(vec![text_response("one")]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock1), session).await;
    assert_eq!(handle.prompt("first").await.unwrap(), "one");
    handle.shutdown().await;

    let loaded = loaded_messages(&dir, "s1").await;
    assert!(loaded.iter().any(|m| {
        m.role == Role::User
            && m.content
                .iter()
                .any(|b| matches!(b, ContentBlock::Text { text } if text == "first"))
    }));
    assert!(loaded.iter().any(|m| {
        m.role == Role::Assistant
            && m.content
                .iter()
                .any(|b| matches!(b, ContentBlock::Text { text } if text == "one"))
    }));

    let mock2 = MockProvider::new(vec![text_response("two")]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock2), session).await;
    assert_eq!(handle.prompt("second").await.unwrap(), "two");
    handle.shutdown().await;

    let loaded = loaded_messages(&dir, "s1").await;
    assert_eq!(loaded.iter().filter(|m| m.role == Role::User).count(), 2);
}

#[tokio::test]
async fn resumed_session_restores_usage_and_rewind_rolls_it_back() {
    let tmp = tempdir::TempDir::new("app-runtime-resume-usage").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();

    // First process: two turns, each mocked as 10 in / 5 out.
    let mock1 = MockProvider::new(vec![text_response("one"), text_response("two")]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock1), session).await;
    assert_eq!(handle.prompt("first").await.unwrap(), "one");
    assert_eq!(handle.prompt("second").await.unwrap(), "two");
    assert_eq!(
        (
            handle.last_turn_usage().input_tokens,
            handle.last_turn_usage().output_tokens
        ),
        (10, 5)
    );
    handle.shutdown().await;

    // The persisted file carries one TokenUsage record per turn; the
    // cumulative sum survives the restart. The TUI status bar shows the
    // last turn's record, not the session total.
    let records = Session::open(&dir, "s1")
        .await
        .unwrap()
        .load_records()
        .await
        .unwrap();
    let persisted: Usage = records
        .iter()
        .filter_map(|r| match r {
            Record::TokenUsage { usage, .. } => Some(*usage),
            _ => None,
        })
        .fold(Usage::default(), |acc, u| acc + u);
    assert_eq!((persisted.input_tokens, persisted.output_tokens), (20, 10));
    let last_persisted = records.iter().rev().find_map(|r| match r {
        Record::TokenUsage { usage, .. } => Some(*usage),
        _ => None,
    });
    assert_eq!(
        last_persisted.map(|u| (u.input_tokens, u.output_tokens)),
        Some((10, 5))
    );

    // Second process: resume, then rewind the last exchange.
    let mock2 = MockProvider::new(vec![text_response("three")]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock2), session).await;
    let timed = handle.state().history;
    assert_eq!(timed.len(), history(&handle).len());
    assert!(
        timed.iter().any(|entry| entry.timestamp > 0),
        "resumed history keeps Record timestamps"
    );
    assert_eq!(
        (
            handle.last_turn_usage().input_tokens,
            handle.last_turn_usage().output_tokens
        ),
        (10, 5)
    );
    let mut sub = handle.subscribe();
    handle.rewind().await.unwrap();
    wait_rewound(&mut sub).await;
    assert_eq!(user_texts(&history(&handle)), vec!["first"]);
    assert_eq!(
        (
            handle.last_turn_usage().input_tokens,
            handle.last_turn_usage().output_tokens
        ),
        (10, 5)
    );

    assert_eq!(handle.prompt("third").await.unwrap(), "three");
    assert_eq!(
        (
            handle.last_turn_usage().input_tokens,
            handle.last_turn_usage().output_tokens
        ),
        (10, 5)
    );
    handle.rewind().await.unwrap();
    wait_rewound(&mut sub).await;

    handle.shutdown().await;
}

#[tokio::test]
async fn thinking_duration_survives_a_session_resume() {
    const THINKING: &str = "weighing options";
    let tmp = tempdir::TempDir::new("app-runtime-resume-thinking").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();

    let mock = MockProvider::new(vec![thinking_response(THINKING, "one")]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock), session).await;
    assert_eq!(handle.prompt("first").await.unwrap(), "one");
    assert!(
        timed_thinking_ms(&handle)
            .iter()
            .flatten()
            .any(|ms| *ms > 0),
        "a streamless provider must still time its thinking"
    );
    handle.shutdown().await;

    assert!(
        Session::open(&dir, "s1")
            .await
            .unwrap()
            .load_records()
            .await
            .unwrap()
            .iter()
            .any(
                |record| matches!(record, Record::Thinking { duration_ms, .. } if *duration_ms > 0)
            ),
        "the transcript rebuilds thinking time from the persisted record"
    );

    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(MockProvider::new(vec![])), session).await;
    assert!(
        timed_thinking_ms(&handle)
            .iter()
            .flatten()
            .any(|ms| *ms > 0),
        "resumed history keeps thinking durations"
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn slash_clear_starts_new_session() {
    let tmp = tempdir::TempDir::new("app-runtime-clear").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();

    // Turn 1 persists a message so the file is non-empty.
    let mock = MockProvider::new(vec![text_response("one"), text_response("fresh")]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock), session).await;
    assert_eq!(handle.prompt("first").await.unwrap(), "one");

    // `/clear` switches the runtime to a fresh uuid v7 session.
    let mut rx = handle.subscribe();
    handle.submit(handle.classify("/clear")).await.unwrap();
    wait_settled(&mut rx).await;

    // Turn 3 continues in the same handle and persists to the new session.
    assert_eq!(handle.prompt("hello").await.unwrap(), "fresh");
    let sid_after_clear = handle.session_id().expect("session id present");
    assert!(uuid::Uuid::parse_str(&sid_after_clear).is_ok());
    handle.shutdown().await;

    let old_trace = crate::trace::read_session(&tmp.path().join("traces"), "s1", None)
        .await
        .unwrap();
    let new_trace = crate::trace::read_session(&tmp.path().join("traces"), &sid_after_clear, None)
        .await
        .unwrap();
    let single = crate::trace::history_run(
        &tmp.path().join("traces"),
        &sid_after_clear,
        new_trace[0].run.as_ref().unwrap().id(),
        None,
    )
    .await
    .unwrap();
    assert_eq!(single.events, new_trace[0].events);
    for traces in [&old_trace, &new_trace] {
        assert_eq!(traces.len(), 1);
        assert_eq!(
            traces[0]
                .events
                .iter()
                .filter(|e| matches!(e.event, AgentEvent::Turn(TurnEvent::Completed { .. })))
                .count(),
            1
        );
    }
    assert_ne!(
        old_trace[0].events[0].turn_id,
        new_trace[0].events[0].turn_id
    );
    let old = loaded_messages(&dir, "s1").await;
    assert!(old.iter().any(|m| {
        m.role == Role::User
            && m.content
                .iter()
                .any(|b| matches!(b, ContentBlock::Text { text } if text == "first"))
    }));
    assert!(!old.iter().any(|m| {
        m.role == Role::User
            && m.content
                .iter()
                .any(|b| matches!(b, ContentBlock::Text { text } if text == "hello"))
    }));

    let mut fresh_ids: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().to_string();
        if let Some(stem) = name.strip_suffix(".jsonl")
            && stem != "s1"
        {
            let parsed = uuid::Uuid::parse_str(stem).expect("session id must be a uuid");
            assert_eq!(parsed.get_version_num(), 7);
            fresh_ids.push(stem.to_string());
        }
    }
    assert_eq!(fresh_ids.len(), 1, "expected one fresh uuid session file");
    assert_eq!(fresh_ids, [sid_after_clear]);
    let fresh = loaded_messages(&dir, &fresh_ids[0]).await;
    assert_eq!(fresh.iter().filter(|m| m.role == Role::User).count(), 1);
    assert!(fresh.iter().any(|m| {
        m.role == Role::User
            && m.content
                .iter()
                .any(|b| matches!(b, ContentBlock::Text { text } if text == "hello"))
    }));
}

#[tokio::test]
async fn open_session_creates_uuid_when_id_missing() {
    let tmp = tempdir::TempDir::new("app-tui-session").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();

    let mock = MockProvider::new(vec![text_response("one")]);
    let session = Session::resolve(&dir, Some("missing")).await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock), session).await;
    assert!(history(&handle).is_empty(), "fresh session has no history");
    assert_eq!(handle.prompt("hello").await.unwrap(), "one");
    handle.shutdown().await;

    assert!(!dir.join("missing.jsonl").exists());
    let files: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .filter(|n| n.ends_with(".jsonl"))
        .collect();
    assert_eq!(files.len(), 1);
    let stem = files[0].strip_suffix(".jsonl").unwrap();
    let parsed = uuid::Uuid::parse_str(stem).unwrap();
    assert_eq!(parsed.get_version_num(), 7);
}

#[tokio::test]
async fn fresh_session_without_messages_has_no_id_and_no_file() {
    let tmp = tempdir::TempDir::new("app-runtime-fresh").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();

    let mock = MockProvider::new(vec![]);
    let session = Session::resolve(&dir, None).await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock), session).await;
    assert!(
        handle.session_id().is_none(),
        "empty session must not expose an id"
    );
    handle.shutdown().await;

    let files: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
    assert!(
        files.is_empty(),
        "no jsonl should be created for an empty session"
    );
}

#[tokio::test]
async fn clear_without_new_messages_has_no_id_and_no_file() {
    let tmp = tempdir::TempDir::new("app-runtime-clear-empty").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();

    let mock = MockProvider::new(vec![text_response("one")]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock), session).await;
    assert_eq!(handle.prompt("first").await.unwrap(), "one");

    // `/clear` switches to a fresh empty session; nothing written after.
    let mut rx = handle.subscribe();
    handle.submit(handle.classify("/clear")).await.unwrap();
    wait_settled(&mut rx).await;
    assert!(
        handle.session_id().is_none(),
        "cleared session has no content yet"
    );
    handle.shutdown().await;

    let files: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .filter(|n| n.ends_with(".jsonl"))
        .collect();
    assert_eq!(files, ["s1.jsonl"]);
}

#[tokio::test]
async fn open_session_without_id_creates_uuid() {
    let tmp = tempdir::TempDir::new("app-tui-session").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();

    let mock = MockProvider::new(vec![text_response("one")]);
    let session = Session::resolve(&dir, None).await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock), session).await;
    assert_eq!(handle.prompt("hi").await.unwrap(), "one");
    let sid = handle.session_id().expect("session id present");
    assert!(uuid::Uuid::parse_str(&sid).is_ok());
    handle.shutdown().await;

    let files: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .filter(|n| n.ends_with(".jsonl"))
        .collect();
    assert_eq!(files.len(), 1);
    let stem = files[0].strip_suffix(".jsonl").unwrap();
    let parsed = uuid::Uuid::parse_str(stem).unwrap();
    assert_eq!(parsed.get_version_num(), 7);
    assert_eq!(sid, stem);
}

#[tokio::test]
async fn open_session_resumes_existing_id() {
    let tmp = tempdir::TempDir::new("app-tui-session").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();

    let mock1 = MockProvider::new(vec![text_response("one")]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock1), session).await;
    assert_eq!(handle.prompt("first").await.unwrap(), "one");
    handle.shutdown().await;

    let mock2 = MockProvider::new(vec![text_response("two")]);
    let session = Session::resolve(&dir, Some("s1")).await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock2), session).await;
    assert_eq!(handle.session_id().as_deref(), Some("s1"));
    let resumed = history(&handle);
    assert_eq!(resumed.iter().filter(|m| m.role == Role::User).count(), 1);
    assert!(resumed.iter().any(|m| {
        m.role == Role::User
            && m.content
                .iter()
                .any(|b| matches!(b, ContentBlock::Text { text } if text == "first"))
    }));
    assert!(resumed.iter().any(|m| {
        m.role == Role::Assistant
            && m.content
                .iter()
                .any(|b| matches!(b, ContentBlock::Text { text } if text == "one"))
    }));
    assert_eq!(handle.prompt("second").await.unwrap(), "two");
    handle.shutdown().await;

    let files: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .filter(|n| n.ends_with(".jsonl"))
        .collect();
    assert_eq!(files, ["s1.jsonl"]);
    let loaded = loaded_messages(&dir, "s1").await;
    assert_eq!(loaded.iter().filter(|m| m.role == Role::User).count(), 2);
}

struct BlockOnceProvider {
    name: &'static str,
    reply: &'static str,
    release: Mutex<Option<oneshot::Receiver<()>>>,
}

#[async_trait]
impl Provider for BlockOnceProvider {
    async fn complete(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> Result<Response, ProviderError> {
        let rx = self.release.lock().unwrap().take();
        if let Some(rx) = rx {
            let _ = rx.await;
        }
        Ok(text_response(self.reply))
    }

    async fn stream(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
        Err(ProviderError::Api {
            status: 500,
            body: "no stream".into(),
        })
    }

    fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        ModelInfo::non_streaming(&self.provider_name(), id)
    }

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom(self.name.into())
    }
}

fn block_once(name: &'static str, reply: &'static str) -> (oneshot::Sender<()>, BlockOnceProvider) {
    let (tx, rx) = oneshot::channel();
    (
        tx,
        BlockOnceProvider {
            name,
            reply,
            release: Mutex::new(Some(rx)),
        },
    )
}

#[tokio::test]
async fn cancel_during_turn_returns_idle() {
    // stream fails → agent falls back to complete, which blocks
    // until we cancel (cancel wins the select over complete).
    let (tx, provider) = block_once("block", "late");

    let tmp = tempdir::TempDir::new("app-runtime-cancel").unwrap();
    let app = AppBuilder::new(tmp.path());
    let handle = spawn_app(&app, Box::new(provider)).await;
    let mut sub = handle.subscribe();
    handle.submit(handle.classify("block")).await.unwrap();
    let turn_id = wait_turn_id(&mut sub).await;
    handle.cancel(turn_id);

    let mut saw_cancelled = false;
    let mut saw_error = false;
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(2), sub.recv()).await {
            Ok(Some(ev)) if is_turn_cancelled(&ev) => {
                saw_cancelled = true;
                break;
            }
            Ok(Some(ev)) if matches!(ev.kind, AppEventKind::Error(_)) => saw_error = true,
            Ok(Some(_)) => {}
            Ok(None) => break,
            Err(_) => panic!("timeout waiting for cancel"),
        }
    }
    assert!(saw_cancelled);
    assert!(!saw_error);
    drop(tx);
    handle.shutdown().await;
}

#[tokio::test]
async fn user_input_during_turn_is_buffered_and_runs_after() {
    // The first turn blocks until released; a UserInput sent while it is
    // in flight must be buffered and run as its own turn afterwards.
    let (tx, provider) = block_once("block-once", "done");

    let tmp = tempdir::TempDir::new("app-runtime-buffer").unwrap();
    let app = AppBuilder::new(tmp.path());
    let handle = spawn_app(&app, Box::new(provider)).await;
    let mut sub = handle.subscribe();

    handle.submit(handle.classify("first")).await.unwrap();
    tokio::task::yield_now().await;
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    handle.submit(handle.classify("second")).await.unwrap();

    drop(tx);

    let mut completed = 0usize;
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(2), sub.recv()).await {
            Ok(Some(ev)) if is_turn_completed(&ev) => {
                completed += 1;
                if completed == 2 {
                    break;
                }
            }
            Ok(Some(_)) => {}
            Ok(None) => break,
            Err(_) => panic!("timeout waiting for two completed turns"),
        }
    }
    assert_eq!(completed, 2);
    handle.shutdown().await;
}

#[tokio::test]
async fn unconsumed_steering_runs_once_in_submission_order_after_disconnect() {
    let (release, provider) = block_once("delivery", "done");
    let tmp = tempdir::TempDir::new("app-delivery").unwrap();
    let handle = spawn_app(&AppBuilder::new(tmp.path()), Box::new(provider)).await;
    let mut sub = handle.subscribe();
    handle.submit(handle.classify("first")).await.unwrap();
    wait_turn_id(&mut sub).await;
    let send = || {
        handle.apply(Command::Schedule {
            input: Input::Chat("repeat".into()),
            delivery: oven_proto::Delivery::CurrentTurn,
        })
    };
    let CommandResult::Accepted(first) = send().await.unwrap() else {
        panic!()
    };
    handle.submit(handle.classify("next")).await.unwrap();
    let CommandResult::Accepted(second) = send().await.unwrap() else {
        panic!()
    };
    assert_ne!(first, second);
    assert_eq!(
        handle
            .state()
            .queued_inputs
            .iter()
            .map(|q| (q.label.as_str(), q.deferred))
            .collect::<Vec<_>>(),
        [("repeat", true), ("next", false), ("repeat", true)]
    );
    assert_eq!(
        handle
            .apply(Command::Withdraw { id: second })
            .await
            .unwrap(),
        CommandResult::Withdrawn(Input::Chat("repeat".into()))
    );
    assert_eq!(
        handle
            .apply(Command::Withdraw { id: second })
            .await
            .unwrap(),
        CommandResult::Refused
    );
    drop(sub);
    drop(release);
    wait_state(&handle, |s| {
        s.levels.phase.is_idle() && s.history.len() == 6
    })
    .await;
    assert!(handle.state().queued_inputs.is_empty());
    assert_eq!(
        handle.apply(Command::Withdraw { id: first }).await.unwrap(),
        CommandResult::Refused
    );
    let messages = history(&handle);
    assert!(matches!(&messages[2].content[0],ContentBlock::Text{text} if text=="repeat"));
    assert!(matches!(&messages[4].content[0],ContentBlock::Text{text} if text=="next"));
    assert_eq!(handle.shutdown().await, 0);
}

/// A provider that records the requests it is given and waits for a release
/// before it answers, so a turn can be held open while the app is asked
/// something else.
struct SteerCapture {
    seen: Arc<Mutex<Vec<Request>>>,
    release: Mutex<Option<oneshot::Receiver<()>>>,
    responses: Mutex<std::collections::VecDeque<Response>>,
}

#[async_trait]
impl Provider for SteerCapture {
    async fn complete(
        &self,
        req: &Request,
        _options: &CallOptions,
    ) -> Result<Response, ProviderError> {
        self.seen.lock().unwrap().push(req.clone());
        let rx = self.release.lock().unwrap().take();
        if let Some(rx) = rx {
            let _ = rx.await;
        }
        self.responses
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| ProviderError::Api {
                status: 500,
                body: "no more mock responses".into(),
            })
    }

    async fn stream(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
        Err(ProviderError::Api {
            status: 500,
            body: "no stream".into(),
        })
    }

    fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        ModelInfo::non_streaming(&self.provider_name(), id)
    }

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom("steer-capture".into())
    }
}

#[tokio::test]
async fn a_steered_chat_is_appended_when_tool_results_are_uploaded() {
    check_tool_delivery(Delivery::CurrentTurn).await;
}

#[tokio::test]
async fn deliver_now_inserts_the_original_chat_after_tool_results_once() {
    check_tool_delivery(Delivery::NextTurn).await;
}

async fn check_tool_delivery(delivery: Delivery) {
    const FOLLOW_UP: &str = "also check the tests";

    let tmp = tempdir::TempDir::new("app-runtime-steer").unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(tmp.path())
            .status()
            .unwrap()
            .success()
    );
    let seen = Arc::new(Mutex::new(Vec::new()));
    let provider = SteerCapture {
        seen: Arc::clone(&seen),
        release: Mutex::new(None),
        responses: Mutex::new(
            vec![
                tool_response(
                    "c1",
                    "bash",
                    serde_json::json!({"command": write_approved_command()}),
                ),
                text_response("done"),
            ]
            .into(),
        ),
    };

    let app = AppBuilder::legacy_fixture(tmp.path());
    let handle = spawn_app(&app, Box::new(provider)).await;
    let mut sub = handle.subscribe();
    handle.set_mode(AgentMode::Ask).await.unwrap();
    handle.submit(handle.classify("run it")).await.unwrap();
    let turn_id = wait_turn_id(&mut sub).await;
    // Hold a real tool boundary, not a model that has yet to request a tool.
    wait_state(&handle, |s| s.pending_request.is_some()).await;
    let Some((_, AgentEvent::Tool(ToolEvent::ApprovalRequested { request_id, .. }))) =
        handle.state().pending_request
    else {
        panic!("expected approval")
    };
    let CommandResult::Accepted(id) = handle
        .apply(Command::Schedule {
            input: handle.classify(FOLLOW_UP),
            delivery,
        })
        .await
        .unwrap()
    else {
        panic!("a chat parks while the turn runs")
    };
    if delivery == Delivery::NextTurn {
        let promote = |turn_id| handle.apply(Command::DeliverNow { id, turn_id });
        assert_eq!(
            promote(TurnId::next()).await.unwrap(),
            CommandResult::Refused
        );
        assert_eq!(
            handle.state().queued_inputs[0].delivery,
            Some(Delivery::NextTurn)
        );
        for _ in 0..2 {
            assert_eq!(promote(turn_id).await.unwrap(), CommandResult::Applied);
        }
    }
    let queued = handle.state().queued_inputs;
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].id, id);
    assert_eq!(queued[0].delivery, Some(Delivery::CurrentTurn));
    assert!(
        handle
            .respond(
                request_id,
                UserResponse::Approval(ApprovalDecision::Rejected)
            )
            .await
    );

    let mut completed = 0usize;
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(2), sub.recv()).await {
            Ok(Some(ev)) if is_turn_completed(&ev) => {
                completed += 1;
                break;
            }
            Ok(Some(_)) => {}
            Ok(None) => break,
            Err(_) => panic!("timeout waiting for the turn"),
        }
    }
    assert_eq!(completed, 1, "the follow-up stays inside the running turn");
    assert_eq!(
        handle.apply(Command::Withdraw { id }).await.unwrap(),
        CommandResult::Refused
    );

    let reqs = seen.lock().unwrap().clone();
    assert_eq!(reqs.len(), 2);
    let uploaded = &reqs[1].messages;
    let tool_at = uploaded
        .iter()
        .rposition(|message| message.role == Role::Tool)
        .expect("tool result");
    assert!(
        matches!(&uploaded[tool_at + 1].content[0], ContentBlock::Text { text } if text == FOLLOW_UP),
        "the queued chat follows the tool result"
    );
    // Completed precedes workspace capture and publication of saved history.
    handle.wait_until_idle().await;
    assert_eq!(user_texts(&history(&handle)), vec!["run it", FOLLOW_UP]);
    assert!(!tmp.path().join(APPROVED_FILE).exists());
    let state = handle.state();
    assert_eq!(state.turn_changes.len(), 1);
    let (&last, summary) = state.turn_changes.last_key_value().unwrap();
    assert_eq!(last + 1, state.history.len());
    assert_eq!(summary.first_message(last), Some(0));
    handle.shutdown().await;
}

#[tokio::test]
async fn a_submit_command_queues_the_input_it_was_given() {
    let tmp = tempdir::TempDir::new("app-submit-command").unwrap();
    let app = AppBuilder::new(tmp.path());
    let mock = MockProvider::new(vec![text_response("one")]);
    let handle = spawn_app(&app, Box::new(mock)).await;

    let input = handle.classify("hi");
    let result = handle
        .apply(Command::Submit {
            input: input.clone(),
        })
        .await
        .unwrap();

    assert!(matches!(result,CommandResult::Submitted(queued) if queued.input==input));
    wait_state(&handle, |state| {
        state.history.len() == 2 && state.levels.phase.is_idle()
    })
    .await;
    assert_eq!(history(&handle)[0].text(), "hi");
    assert_eq!(history(&handle)[1].text(), "one");
    handle.shutdown().await;
}

#[tokio::test]
async fn current_turn_delivery_starts_a_turn_when_idle() {
    let tmp = tempdir::TempDir::new("app-steer-idle").unwrap();
    let app = AppBuilder::new(tmp.path());
    let mock = MockProvider::new(vec![text_response("one")]);
    let handle = spawn_app(&app, Box::new(mock)).await;

    let result = handle
        .apply(Command::Schedule {
            delivery: oven_proto::Delivery::CurrentTurn,
            input: handle.classify("hi"),
        })
        .await
        .unwrap();

    assert!(matches!(result, CommandResult::Accepted(_)));
    wait_state(&handle, |state| state.history.len() == 2).await;
    handle.shutdown().await;
}

#[tokio::test]
async fn an_unpark_command_takes_a_parked_chat_back() {
    const FOLLOW_UP: &str = "also check the tests";

    let tmp = tempdir::TempDir::new("app-unpark-command").unwrap();
    std::fs::write(tmp.path().join("note.txt"), "hello").unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (release_tx, release_rx) = oneshot::channel();
    let provider = SteerCapture {
        seen: Arc::clone(&seen),
        release: Mutex::new(Some(release_rx)),
        responses: Mutex::new(
            vec![
                tool_response("c1", "file_read", serde_json::json!({"path": "note.txt"})),
                text_response("done"),
            ]
            .into(),
        ),
    };

    let app = AppBuilder::new(tmp.path());
    let handle = spawn_app(&app, Box::new(provider)).await;
    handle
        .apply(Command::Submit {
            input: handle.classify("read note.txt"),
        })
        .await
        .unwrap();

    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            if !seen.lock().unwrap().is_empty() {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the first request never started");

    let parked = handle
        .apply(Command::Schedule {
            delivery: oven_proto::Delivery::CurrentTurn,
            input: handle.classify(FOLLOW_UP),
        })
        .await
        .unwrap();
    let CommandResult::Accepted(id) = parked else {
        panic!("not parked")
    };

    let taken = handle.apply(Command::Withdraw { id }).await.unwrap();
    assert_eq!(
        taken,
        CommandResult::Withdrawn(Input::Chat(FOLLOW_UP.into()))
    );

    let again = handle.apply(Command::Withdraw { id }).await.unwrap();
    assert_eq!(again, CommandResult::Refused, "it is taken back only once");

    drop(release_tx);
    handle.shutdown().await;
}

#[tokio::test]
async fn session_persists_root_meta_and_recent_index() {
    use crate::core::session::{canonical_root, recent_session_id};

    let tmp = tempdir::TempDir::new("app-runtime-meta").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();

    let mock = MockProvider::new(vec![text_response("one")]);
    let session = Session::resolve(&dir, None).await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock), session).await;
    assert_eq!(handle.prompt("hi").await.unwrap(), "one");
    let sid = handle.session_id().expect("session id after content");
    handle.shutdown().await;

    // The session file's first record is the meta with the root.
    let records = Session::open(&dir, &sid)
        .await
        .unwrap()
        .load_records()
        .await
        .unwrap();
    match &records[0] {
        Record::SessionMeta(meta) => {
            assert_eq!(meta.root, canonical_root(tmp.path()));
            assert!(meta.created_at > 0);
        }
        other => panic!("expected meta record, got {other:?}"),
    }

    // The recent index maps this root to the session id.
    assert_eq!(
        recent_session_id(&dir, tmp.path())
            .await
            .unwrap()
            .as_deref(),
        Some(sid.as_str())
    );
}

#[tokio::test]
async fn clear_updates_recent_index_to_fresh_session() {
    use crate::core::session::recent_session_id;

    let tmp = tempdir::TempDir::new("app-runtime-recent-clear").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();

    let mock = MockProvider::new(vec![text_response("one"), text_response("fresh")]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock), session).await;
    assert_eq!(handle.prompt("first").await.unwrap(), "one");

    let mut rx = handle.subscribe();
    handle.submit(handle.classify("/clear")).await.unwrap();
    wait_settled(&mut rx).await;
    assert_eq!(handle.prompt("hello").await.unwrap(), "fresh");
    let fresh = handle.session_id().expect("new session after /clear");
    handle.shutdown().await;

    assert_eq!(
        recent_session_id(&dir, tmp.path())
            .await
            .unwrap()
            .as_deref(),
        Some(fresh.as_str()),
        "/clear session becomes the recent one for the root"
    );
}

async fn loaded_messages(dir: &Path, id: &str) -> Vec<Message> {
    Session::open(dir, id)
        .await
        .unwrap()
        .load_records()
        .await
        .unwrap()
        .into_iter()
        .filter_map(|record| match record {
            Record::Message { message, .. } => Some(message),
            _ => None,
        })
        .collect()
}

fn user_texts<M: Borrow<Message>>(messages: &[M]) -> Vec<String> {
    messages
        .iter()
        .map(Borrow::borrow)
        .filter(|m| m.role == Role::User)
        .filter_map(|m| match &m.content[0] {
            ContentBlock::Text { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

async fn wait_rewound(sub: &mut mpsc::UnboundedReceiver<Arc<AppEvent>>) -> HistoryChangeReason {
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            match sub.recv().await {
                Some(ev) => {
                    if let Some(reason) = history_change_reason(&ev) {
                        return reason;
                    }
                }
                None => panic!("channel closed before rewind"),
            }
        }
    })
    .await
    .expect("timeout waiting for HistoryChanged")
}

#[tokio::test]
async fn rewind_while_idle_emits_rewound_and_drops_last_exchange() {
    let tmp = tempdir::TempDir::new("app-runtime-rewind").unwrap();
    let app = AppBuilder::new(tmp.path());
    let mock = MockProvider::new(vec![
        text_response("one"),
        text_response("two"),
        text_response("three"),
    ]);
    let handle = spawn_app(&app, Box::new(mock)).await;

    assert_eq!(handle.prompt("first").await.unwrap(), "one");
    assert_eq!(handle.prompt("second").await.unwrap(), "two");

    let mut sub = handle.subscribe();
    handle.rewind().await.unwrap();
    assert_eq!(wait_rewound(&mut sub).await, HistoryChangeReason::Rewound);
    assert_eq!(user_texts(&history(&handle)), vec!["first"]);

    assert_eq!(handle.prompt("third").await.unwrap(), "three");
    handle.rewind().await.unwrap();
    assert_eq!(wait_rewound(&mut sub).await, HistoryChangeReason::Rewound);
    assert_eq!(user_texts(&history(&handle)), vec!["first"]);

    handle.shutdown().await;
}

#[tokio::test]
async fn overflowing_edit_preserves_the_saved_suffix() {
    let provider = WindowedProvider::new(
        12_000,
        vec![text_response("first"), text_response("second")],
    );
    let (_tmp, handle, dir) = open_compact_session(Box::new(provider)).await;
    handle.prompt(&"x".repeat(18_000)).await.unwrap();
    handle.prompt("keep").await.unwrap();
    let before = compact_snap(&handle, &dir).await;
    let snapshot = handle.state();
    let mut events = handle.subscribe();
    handle
        .submit(Input::Edit {
            index: 2,
            timestamp: snapshot.history[2].timestamp,
            history_len: snapshot.history.len(),
            text: "y".repeat(18_000),
            images: None,
            question: None,
        })
        .await
        .unwrap();
    wait_settled(&mut events).await;
    handle.wait_until_idle().await;
    let after = compact_snap(&handle, &dir).await;
    assert_eq!(before.history, after.history);
    assert_eq!(before.session_bytes, after.session_bytes);
    handle.shutdown().await;
}

#[tokio::test]
async fn rejected_edit_keeps_the_entire_conversation_and_saved_file() {
    let tmp = tempfile::tempdir().unwrap();
    let session = Session::open(tmp.path(), "original").await.unwrap();
    let mock = MockProvider::new(vec![text_response("first"), text_response("second")]);
    let app = spawn_app_session(
        &AppBuilder::new(tmp.path()),
        Box::new(mock),
        session.clone(),
    )
    .await;
    app.prompt("original prompt").await.unwrap();
    app.prompt("follow-up").await.unwrap();
    let original = app.state();
    let bytes = std::fs::read(session.path()).unwrap();
    let mut events = app.subscribe();
    app.submit(Input::Edit {
        index: 0,
        timestamp: original.history[0].timestamp,
        history_len: original.history.len(),
        text: "replacement".into(),
        images: None,
        question: None,
    })
    .await
    .unwrap();
    wait_rewound(&mut events).await;
    wait_rewound(&mut events).await;
    app.wait_until_idle().await;
    assert_eq!(
        user_texts(&history(&app)),
        vec!["original prompt", "follow-up"]
    );
    assert_eq!(std::fs::read(session.path()).unwrap(), bytes);
    app.shutdown().await;
}

#[tokio::test]
async fn failed_grep_can_retry_inside_workspace_and_finish_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().parent().unwrap().join("Reader.zig");
    std::fs::write(tmp.path().join("local.zig"), "needle").unwrap();
    let mock = MockProvider::new(vec![
        tool_response(
            "outside",
            "grep",
            serde_json::json!({"path":outside,"pattern":"needle"}),
        ),
        tool_response(
            "inside",
            "grep",
            serde_json::json!({"path":"local.zig","pattern":"needle"}),
        ),
        text_response("found locally"),
    ]);
    let app = spawn_app(&AppBuilder::legacy_fixture(tmp.path()), Box::new(mock)).await;
    assert_eq!(app.prompt("find needle").await.unwrap(), "found locally");
    assert!(has_text(&app, |s| s
        .starts_with("Tool grep failed: path escapes root")
        && s.contains("relative path")));
    assert!(has_text(&app, |s| s.contains("local.zig:1:needle")));
    assert_replayable(&history(&app));
    app.shutdown().await;
}

#[tokio::test]
async fn committed_tool_steps_survive_a_later_provider_failure() {
    for editing in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("note.txt"), "kept").unwrap();
        let dir = tmp.path().join("sessions");
        let session = Session::open(&dir, "original").await.unwrap();
        let mock = MockProvider::new(vec![
            text_response("first"),
            tool_response("read", "file_read", serde_json::json!({"path":"note.txt"})),
        ]);
        let builder = AppBuilder::new(tmp.path());
        let app = spawn_app_session(&builder, Box::new(mock), session.clone()).await;
        app.prompt("original prompt").await.unwrap();
        if editing {
            let original = app.state();
            let mut events = app.subscribe();
            app.submit(Input::Edit {
                index: 0,
                timestamp: original.history[0].timestamp,
                history_len: original.history.len(),
                text: "read the note".into(),
                images: None,
                question: None,
            })
            .await
            .unwrap();
            wait_rewound(&mut events).await;
        } else {
            app.prompt("read the note").await.unwrap_err();
        }
        app.wait_until_idle().await;
        let live = history(&app);
        assert_eq!(live.len(), if editing { 3 } else { 5 });
        assert_eq!(live.last().unwrap().role, Role::Tool);
        app.shutdown().await;
        let saved = session.load_records().await.unwrap();
        assert_eq!(
            saved
                .iter()
                .filter(|r| matches!(r, Record::SessionMeta(_)))
                .count(),
            1
        );
        assert_replayable(&saved_messages(&saved));
        let (reopened, _) = resume_view(&builder, &dir, "original").await;
        assert_eq!(reopened, replay_shape(&live));
    }
}

#[tokio::test]
async fn edit_replaces_a_saved_suffix_in_place() {
    let tmp = tempdir::TempDir::new("edit").unwrap();
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let session = Session::open(&dir, "original").await.unwrap();
    let mock = MockProvider::new(vec![
        text_response("one"),
        text_response("two"),
        text_response("three"),
        text_response("revised"),
    ]);
    let app = spawn_app_session(&AppBuilder::new(tmp.path()), Box::new(mock), session).await;
    for prompt in ["keep", "change", "later"] {
        app.prompt(prompt).await.unwrap();
    }
    let snapshot = app.state();
    let mut sub = app.subscribe();
    app.apply(Command::Submit {
        input: Input::Edit {
            index: 2,
            timestamp: snapshot.history[2].timestamp,
            history_len: snapshot.history.len(),
            text: "replacement".into(),
            images: None,
            question: None,
        },
    })
    .await
    .unwrap();
    wait_rewound(&mut sub).await;
    wait_state(&app, |s| s.levels.phase.is_idle() && s.history.len() == 4).await;
    assert_eq!(app.session_id().as_deref(), Some("original"));
    assert_eq!(user_texts(&history(&app)), vec!["keep", "replacement"]);
    app.shutdown().await;
    let records = Session::open(&dir, "original")
        .await
        .unwrap()
        .load_records()
        .await
        .unwrap();
    assert_eq!(
        user_texts(&saved_messages(&records)),
        vec!["keep", "replacement"]
    );
}

#[tokio::test]
async fn rewind_with_nothing_to_remove_emits_none() {
    let tmp = tempdir::TempDir::new("app-runtime-rewind-empty").unwrap();
    let app = AppBuilder::new(tmp.path());
    let mock = MockProvider::new(vec![]);
    let handle = spawn_app(&app, Box::new(mock)).await;

    let mut sub = handle.subscribe();
    handle.rewind().await.unwrap();
    wait_rewound(&mut sub).await;
    assert!(history(&handle).is_empty());
    assert_eq!(handle.last_turn_usage(), Usage::default());

    handle.shutdown().await;
}

#[tokio::test]
async fn rewind_truncates_persisted_session_file() {
    let tmp = tempdir::TempDir::new("app-runtime-rewind-session").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();

    let mock = MockProvider::new(vec![text_response("one"), text_response("two")]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock), session).await;
    assert_eq!(handle.prompt("first").await.unwrap(), "one");
    assert_eq!(handle.prompt("second").await.unwrap(), "two");

    let mut sub = handle.subscribe();
    handle.rewind().await.unwrap();
    wait_rewound(&mut sub).await;
    assert_eq!(
        handle.session_id().as_deref(),
        Some("s1"),
        "a rewind that leaves content keeps the session id"
    );
    handle.shutdown().await;

    let loaded = loaded_messages(&dir, "s1").await;
    assert_eq!(user_texts(&loaded), vec!["first"]);
}

#[tokio::test]
async fn rewind_all_turns_clears_session_content() {
    let tmp = tempdir::TempDir::new("app-runtime-rewind-empty").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();

    let mock = MockProvider::new(vec![text_response("one")]);
    let session = Session::open(&dir, "s1")
        .await
        .unwrap()
        .lock_writer()
        .await
        .unwrap();
    let handle = spawn_app_session(&app, Box::new(mock), session).await;
    assert_eq!(handle.prompt("first").await.unwrap(), "one");
    assert_eq!(handle.session_id().as_deref(), Some("s1"));
    handle
        .rename_session("s1", Some("First".into()))
        .await
        .unwrap();
    assert_eq!(
        handle.state().levels.session.title.as_deref(),
        Some("First")
    );

    let mut sub = handle.subscribe();
    handle.rewind().await.unwrap();
    wait_rewound(&mut sub).await;
    assert!(
        handle.session_id().is_none(),
        "rewinding everything leaves nothing to resume"
    );
    assert!(handle.state().levels.session.title.is_none());
    handle.shutdown().await;
}

#[tokio::test]
async fn rewind_during_turn_is_queued_until_turn_ends() {
    // Rewind sent while a turn is in flight must be applied after the
    // turn completes (the TUI never does this, but a stale sender or
    // boundary race must stay safe).
    let (tx, provider) = block_once("rewind-block", "done");

    let tmp = tempdir::TempDir::new("app-runtime-rewind-queue").unwrap();
    let app = AppBuilder::new(tmp.path());
    let handle = spawn_app(&app, Box::new(provider)).await;
    let mut sub = handle.subscribe();

    handle.submit(handle.classify("block")).await.unwrap();
    tokio::task::yield_now().await;
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    handle.rewind().await.unwrap();
    drop(tx);

    let mut saw_completed = false;
    let mut rewound = false;
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(2), sub.recv()).await {
            Ok(Some(ev)) if is_turn_completed(&ev) => saw_completed = true,
            Ok(Some(ev)) if is_history_changed(&ev) => {
                rewound = true;
                break;
            }
            Ok(Some(_)) => {}
            Ok(None) => break,
            Err(_) => panic!("timeout waiting for rewind after turn"),
        }
    }
    assert!(
        saw_completed,
        "TurnCompleted must arrive before the queued Rewind runs"
    );
    assert!(rewound, "HistoryChanged must be emitted");
    assert!(
        history(&handle).is_empty(),
        "the whole exchange is rolled back"
    );
    assert_eq!(handle.last_turn_usage(), Usage::default());
    handle.shutdown().await;
}

const MODEL_SWITCHED_NOTICE: &str = "model switched to mock/gpt-4o-turbo (effort: low)";

#[tokio::test]
async fn model_slash_switches_immediately_during_turn() {
    use tokio::sync::oneshot;

    struct AwaitProvider {
        calls: mpsc::UnboundedSender<oven_agent::ModelSelection>,
        entered: Mutex<Option<oneshot::Sender<()>>>,
        release: Mutex<Option<oneshot::Receiver<()>>>,
    }

    #[async_trait]
    impl Provider for AwaitProvider {
        async fn complete(
            &self,
            _req: &Request,
            options: &CallOptions,
        ) -> Result<Response, ProviderError> {
            self.calls
                .send((options.model.clone(), options.reasoning_effort))
                .unwrap();
            if let Some(tx) = self.entered.lock().unwrap().take() {
                let _ = tx.send(());
            }
            let rx = self.release.lock().unwrap().take();
            if let Some(rx) = rx {
                let _ = rx.await;
                return Ok(tool_response(
                    "call_1",
                    "unknown_tool",
                    serde_json::json!({}),
                ));
            }
            Ok(text_response("done"))
        }

        async fn stream(
            &self,
            _req: &Request,
            _options: &CallOptions,
        ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
            Err(ProviderError::Api {
                status: 500,
                body: "no stream".into(),
            })
        }

        fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
            ModelInfo::non_streaming(&self.provider_name(), id)
        }

        fn provider_name(&self) -> ProviderName {
            ProviderName::Custom("mock".into())
        }
    }

    // Hold the first provider request open until the runtime acknowledges the switch.
    let (calls, mut received) = mpsc::unbounded_channel();
    let (entered_tx, entered_rx) = oneshot::channel();
    let (release_tx, release_rx) = oneshot::channel();
    let provider = AwaitProvider {
        calls,
        entered: Mutex::new(Some(entered_tx)),
        release: Mutex::new(Some(release_rx)),
    };

    let mut agents = agent_from(Box::new(provider));
    agents.main.set_model("gpt-4o");
    let handle = spawn_runtime(
        AppId::next(),
        agents,
        None,
        PathBuf::from("/tmp"),
        AppConfig::default(),
        None,
    );
    let mut sub = handle.subscribe();
    handle.submit(handle.classify("block")).await.unwrap();
    entered_rx.await.expect("turn entered complete");

    assert_eq!(received.try_recv().unwrap(), (ModelId::new("gpt-4o"), None));
    tokio::time::timeout(
        Duration::from_secs(2),
        handle.submit(handle.classify("/model gpt-4o-turbo low")),
    )
    .await
    .expect("model switch stalled while the provider was busy")
    .unwrap();

    let mut saw_switch_notice = false;
    let mut completed_before_switch = false;
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(2), sub.recv()).await {
            Ok(Some(ev)) if is_turn_completed(&ev) => {
                if !saw_switch_notice {
                    completed_before_switch = true;
                }
            }
            Ok(Some(ev)) if matches!(&ev.kind, AppEventKind::Notification { text } if *text == MODEL_SWITCHED_NOTICE) =>
            {
                saw_switch_notice = true;
                break;
            }
            Ok(Some(_)) => {}
            Ok(None) => break,
            Err(_) => panic!("timeout waiting for immediate /model switch"),
        }
    }

    assert!(
        saw_switch_notice,
        "expected /model to validate and switch immediately during the in-flight turn"
    );
    assert!(
        !completed_before_switch,
        "the switch must apply before the in-flight turn completes"
    );
    assert_eq!(handle.state().levels.model, "mock/gpt-4o-turbo");

    drop(release_tx);
    let next = tokio::time::timeout(Duration::from_secs(2), received.recv())
        .await
        .expect("a tool result should start another request in this turn");
    assert_eq!(
        next,
        Some((
            ModelId::new("mock/gpt-4o-turbo"),
            Some(ReasoningEffort::Low)
        ))
    );
    handle.shutdown().await;
}

const WINDOW_PROVIDER: &str = "window-mock";
const MODEL_WITH_SMALL_WINDOW: &str = "gpt-4o";
const MODEL_WITH_LARGE_WINDOW: &str = "gpt-4o-mini";
const SMALL_WINDOW: u32 = 128_000;
const LARGE_WINDOW: u32 = 200_000;

fn windowed_model(model: &str, window: u32) -> ModelInfo {
    ModelInfo {
        context_window: window,
        ..ModelInfo::minimal(model, ProviderName::Custom(WINDOW_PROVIDER.into()))
    }
}

/// Provider that answers a tool call first and then blocks inside the second
/// response, so a test can switch models while the turn is in flight.
struct GatedWindowProvider {
    calls: AtomicUsize,
    models: Vec<ModelInfo>,
    entered: Mutex<Option<oneshot::Sender<()>>>,
    gate: tokio::sync::Mutex<Option<oneshot::Receiver<()>>>,
}

impl GatedWindowProvider {
    fn new(
        models: Vec<ModelInfo>,
        entered: oneshot::Sender<()>,
        release: oneshot::Receiver<()>,
    ) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            models,
            entered: Mutex::new(Some(entered)),
            gate: tokio::sync::Mutex::new(Some(release)),
        }
    }
}

#[async_trait]
impl Provider for GatedWindowProvider {
    async fn complete(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> Result<Response, ProviderError> {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            return Ok(tool_response(
                "call_1",
                "unknown_tool",
                serde_json::json!({}),
            ));
        }
        if let Some(tx) = self.entered.lock().unwrap().take() {
            let _ = tx.send(());
        }
        let mut gate = self.gate.lock().await;
        if let Some(release) = gate.take() {
            let _ = release.await;
        }
        Ok(text_response("done"))
    }

    async fn stream(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
        Err(ProviderError::Api {
            status: 500,
            body: "stream disabled in mock".into(),
        })
    }

    fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        self.models.iter().find(|model| model.id == id.wire_id())
    }

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom(WINDOW_PROVIDER.into())
    }
}

#[test]
fn live_model_and_turn_progress_while_disk_writes_are_blocked() {
    // Hold Tokio's only blocking thread so neither the config nor the
    // session can finish writing until the test explicitly releases it.
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()
        .unwrap()
        .block_on(async {
            let tmp = tempdir::TempDir::new("app-blocked-writes").unwrap();
            let path = tmp.path().join("config.toml");
            let session = Session::open(&tmp.path().join("sessions"), "test")
                .await
                .unwrap();
            let (entered, ready) = oneshot::channel();
            let (finish, gate) = oneshot::channel();
            let mut agents = agent_from(Box::new(GatedWindowProvider::new(
                vec![
                    windowed_model(MODEL_WITH_SMALL_WINDOW, SMALL_WINDOW),
                    windowed_model(MODEL_WITH_LARGE_WINDOW, LARGE_WINDOW),
                ],
                entered,
                gate,
            )));
            agents.main.set_model(MODEL_WITH_SMALL_WINDOW);
            let handle = spawn_runtime(
                AppId::next(),
                agents,
                Some(session),
                tmp.path().to_owned(),
                AppConfig::default(),
                Some(path.clone()),
            );
            let mut events = handle.subscribe();
            handle.submit(handle.classify("work")).await.unwrap();
            ready.await.unwrap();
            let turn_id = handle.state().levels.phase.turn_id().unwrap();
            let (release, wait) = oneshot::channel::<()>();
            let (started, blocked) = oneshot::channel();
            let blocker = tokio::task::spawn_blocking(move || {
                let _ = started.send(());
                let _ = wait.blocking_recv();
            });
            blocked.await.unwrap();
            tokio::time::timeout(Duration::from_secs(2), async {
                let switch = handle.classify("/model gpt-4o-mini low");
                handle.submit(switch.clone()).await.unwrap();
                let mut state = handle.watch_state();
                state.borrow_and_update();
                handle.submit(switch).await.unwrap();
                assert!(!state.has_changed().unwrap());
                finish.send(()).unwrap();
                while !is_turn_completed(&events.recv().await.unwrap()) {}
                handle.apply(Command::Cancel { turn_id }).await.unwrap();
                assert_eq!(handle.state().levels.phase, AppPhase::Finishing);
                handle
                    .submit(handle.classify("/model gpt-4o high"))
                    .await
                    .unwrap();
                handle.set_mode(AgentMode::Plan).await.unwrap();
                assert_eq!(handle.state().levels.context_window, Some(SMALL_WINDOW));
                assert!(!path.exists());
            })
            .await
            .expect("the driver waited for disk I/O");
            release.send(()).unwrap();
            blocker.await.unwrap();
            handle.wait_until_idle().await;
            assert!(handle.state().levels.planning);
            assert_eq!(handle.state().levels.context_window, Some(SMALL_WINDOW));
            handle.shutdown().await;
            let saved = std::fs::read_to_string(path).unwrap();
            assert!(saved.contains("model = \"gpt-4o\""));
            assert!(saved.contains("reasoning_effort = \"high\""));
        });
}

#[tokio::test]
async fn mid_turn_model_switch_publishes_the_new_context_window() {
    let (entered_tx, entered_rx) = oneshot::channel();
    let (release_tx, release_rx) = oneshot::channel();
    let models = vec![
        windowed_model(MODEL_WITH_SMALL_WINDOW, SMALL_WINDOW),
        windowed_model(MODEL_WITH_LARGE_WINDOW, LARGE_WINDOW),
    ];
    let mut agents = agent_from(Box::new(GatedWindowProvider::new(
        models, entered_tx, release_rx,
    )));
    agents.main.set_model(MODEL_WITH_SMALL_WINDOW);
    let handle = spawn_runtime(
        AppId::next(),
        agents,
        None,
        PathBuf::from("/tmp"),
        AppConfig::default(),
        None,
    );
    let mut rx = handle.subscribe();

    handle.submit(handle.classify("work")).await.unwrap();
    entered_rx.await.expect("second provider response started");

    handle
        .submit(handle.classify(&format!("/model {MODEL_WITH_LARGE_WINDOW} low")))
        .await
        .unwrap();
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv()).await {
            Ok(Some(ev)) if is_turn_completed(&ev) => {
                panic!("turn completed before the mid-turn model switch")
            }
            Ok(Some(ev))
                if matches!(
                    &ev.kind,
                    AppEventKind::Notification { text } if text.contains("model switched")
                ) =>
            {
                break;
            }
            Ok(Some(_)) => {}
            Ok(None) => panic!("channel closed before the mid-turn model switch"),
            Err(_) => panic!("timeout waiting for the mid-turn model switch"),
        }
    }
    let state = handle.state();
    assert!(state.levels.phase.is_active(), "the turn is still running");
    assert_eq!(
        state.levels.context_window,
        Some(LARGE_WINDOW),
        "the switch must publish the new model's window while the turn runs"
    );

    let _ = release_tx.send(());

    while let Some(ev) = rx.recv().await {
        if is_turn_completed(&ev) {
            break;
        }
    }
    assert_eq!(
        handle.state().levels.context_window,
        Some(LARGE_WINDOW),
        "the switched model's window holds for the rest of the turn"
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn set_mode_applies_during_in_flight_turn() {
    use tokio::sync::oneshot;

    struct AwaitProvider {
        entered: Mutex<Option<oneshot::Sender<()>>>,
        release: Mutex<Option<oneshot::Receiver<()>>>,
    }

    #[async_trait]
    impl Provider for AwaitProvider {
        async fn complete(
            &self,
            _req: &Request,
            _options: &CallOptions,
        ) -> Result<Response, ProviderError> {
            if let Some(tx) = self.entered.lock().unwrap().take() {
                let _ = tx.send(());
            }
            let rx = self.release.lock().unwrap().take();
            if let Some(rx) = rx {
                let _ = rx.await;
                return Ok(tool_response(
                    "write_1",
                    "file_write",
                    serde_json::json!({"path":"forbidden.txt","content":"unexpected"}),
                ));
            }
            Ok(text_response("late"))
        }

        async fn stream(
            &self,
            _req: &Request,
            _options: &CallOptions,
        ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
            Err(ProviderError::Api {
                status: 500,
                body: "no stream".into(),
            })
        }

        fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
            ModelInfo::non_streaming(&self.provider_name(), id)
        }

        fn provider_name(&self) -> ProviderName {
            ProviderName::Custom("await-mode".into())
        }
    }

    let (entered_tx, entered_rx) = oneshot::channel();
    let (release_tx, release_rx) = oneshot::channel();
    let provider = AwaitProvider {
        entered: Mutex::new(Some(entered_tx)),
        release: Mutex::new(Some(release_rx)),
    };

    let tmp = tempdir::TempDir::new("mode-switch").unwrap();
    let handle = spawn_app(&AppBuilder::legacy_fixture(tmp.path()), Box::new(provider)).await;
    assert_eq!(handle.state().levels.mode, AgentMode::Agent);
    let mut events = handle.subscribe();
    handle.submit(handle.classify("block")).await.unwrap();
    entered_rx.await.expect("turn entered complete");
    tokio::time::timeout(settle_timeout(), handle.set_mode(AgentMode::Plan))
        .await
        .expect("mode change stalled behind provider")
        .unwrap();

    let state = handle.state();
    assert!(
        state.levels.phase.is_active(),
        "set_mode did not wait for the turn"
    );
    assert!(state.levels.planning);
    handle.set_mode(AgentMode::Ask).await.unwrap();
    drop(release_tx);
    wait_state(&handle, |state| state.levels.phase.is_idle()).await;
    let mut rejection = None;
    while let Ok(event) = events.try_recv() {
        if let AppEventKind::Agent(env) = &event.kind
            && let AgentEvent::Tool(ToolEvent::Finished {
                result: oven_proto::ToolResult::Rejected { reason },
                ..
            }) = &env.event
        {
            rejection = Some(reason.clone());
        }
    }
    assert!(rejection.unwrap().contains("unavailable in Ask mode"));
    assert!(!tmp.path().join("forbidden.txt").exists());
    assert!(handle.state().levels.ask_restricted);
    handle.shutdown().await;
}

const APPROVED_FILE: &str = "approved.txt";
const APPROVED_CONTENT: &str = "approved";

fn write_approved_command() -> &'static str {
    #[cfg(windows)]
    {
        "Set-Content -Path approved.txt -Value approved -Encoding ascii -NoNewline"
    }
    #[cfg(not(windows))]
    {
        "printf approved > approved.txt"
    }
}

fn tool_response(id: &str, name: &str, input: serde_json::Value) -> Response {
    Response {
        id: "resp".into(),
        model: "mock".into(),
        role: Role::Assistant,
        content: vec![ContentBlock::ToolUse(ToolUse::new(id, name, input))],
        stop_reason: Some(StopReason::ToolUse),
        usage: Some(Usage {
            input_tokens: 10,
            output_tokens: 5,
            cache_read_tokens: None,
            reasoning_tokens: 0,
        }),
    }
}

async fn review_host(
    app: &App,
    old: oven_proto::UserRequestId,
) -> (oven_proto::UserRequestId, oven_proto::ToolView) {
    assert!(
        !app.respond(
            old,
            UserResponse::Approval(ApprovalDecision::ConfirmHostOnce)
        )
        .await
    );
    assert!(
        app.respond(old, UserResponse::Approval(ApprovalDecision::ReviewHost))
            .await
    );
    let Some((
        _,
        AgentEvent::Tool(ToolEvent::ApprovalRequested {
            request_id,
            view,
            spec: Some(spec),
            ..
        }),
    )) = app.state().pending_request
    else {
        panic!()
    };
    assert_ne!(old, request_id);
    assert_eq!(spec.scope, oven_proto::ApprovalScope::HostOnce);
    (request_id, view)
}

#[tokio::test]
async fn repro_ask_mode_bash_requests_approval() {
    let tmp = tempdir::TempDir::new("app-runtime-approval").unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let mock = MockProvider::new(vec![
        tool_response(
            "c1",
            "bash",
            serde_json::json!({"command": write_approved_command()}),
        ),
        text_response("done"),
    ]);
    let handle = spawn_app(&app, Box::new(mock)).await;
    let mut rx = handle.subscribe();
    handle.set_mode(AgentMode::Ask).await.unwrap();
    handle.submit(handle.classify("run it")).await.unwrap();

    let mut request_id = None;
    while let Some(ev) = rx.recv().await {
        if let AppEventKind::Agent(env) = &ev.kind {
            if let AgentEvent::Tool(ToolEvent::ApprovalRequested { request_id: id, .. }) =
                &env.event
            {
                request_id = Some(*id);
                break;
            }
            if let AgentEvent::Turn(TurnEvent::Completed { .. }) = &env.event {
                panic!("turn completed without requesting approval");
            }
        }
    }
    let request_id = request_id.expect("approval requested");
    assert!(
        matches!(handle.state().levels.phase, AppPhase::Awaiting { .. }),
        "phase: {:?}",
        handle.state().levels.phase
    );
    assert!(
        matches!(handle.state().pending_request, Some((_, AgentEvent::Tool(ToolEvent::ApprovalRequested { request_id: id, .. }))) if id == request_id)
    );
    let (request_id, _) = review_host(&handle, request_id).await;
    handle
        .respond(
            request_id,
            UserResponse::Approval(ApprovalDecision::ConfirmHostOnce),
        )
        .await;
    assert!(handle.state().pending_request.is_none());

    while let Some(ev) = rx.recv().await {
        if let AppEventKind::Agent(env) = &ev.kind
            && matches!(env.event, AgentEvent::Turn(TurnEvent::Completed { .. }))
        {
            break;
        }
    }
    assert_eq!(
        std::fs::read_to_string(tmp.path().join(APPROVED_FILE)).unwrap(),
        APPROVED_CONTENT
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn cancel_while_awaiting_approval_refuses_a_late_reply() {
    let tmp = tempdir::TempDir::new("cancel-approval").unwrap();
    let mock = MockProvider::new(vec![tool_response(
        "c1",
        "bash",
        serde_json::json!({"command": write_approved_command()}),
    )]);
    let handle = spawn_app(&AppBuilder::legacy_fixture(tmp.path()), Box::new(mock)).await;
    handle.set_mode(AgentMode::Ask).await.unwrap();
    handle.submit(handle.classify("run")).await.unwrap();
    wait_state(&handle, |state| {
        matches!(state.levels.phase, AppPhase::Awaiting { .. })
    })
    .await;
    let Some((turn, AgentEvent::Tool(ToolEvent::ApprovalRequested { request_id, .. }))) =
        handle.state().pending_request
    else {
        panic!("missing approval")
    };
    handle.cancel(turn);
    let accepted = tokio::time::timeout(
        settle_timeout(),
        handle.respond(
            request_id,
            UserResponse::Approval(ApprovalDecision::ConfirmHostOnce),
        ),
    )
    .await
    .expect("reply was queued behind the cancelled turn");
    assert!(!accepted);
    wait_state(&handle, |state| state.levels.phase.is_idle()).await;
    assert!(handle.state().pending_request.is_none());
    assert!(!tmp.path().join(APPROVED_FILE).exists());
    handle.shutdown().await;
}

#[tokio::test]
async fn answering_a_closed_request_is_refused() {
    let tmp = tempdir::TempDir::new("app-runtime-respond-refused").unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let mock = MockProvider::new(vec![
        tool_response(
            "c1",
            "bash",
            serde_json::json!({"command": write_approved_command()}),
        ),
        text_response("done"),
    ]);
    let handle = spawn_app(&app, Box::new(mock)).await;
    let mut rx = handle.subscribe();
    handle.set_mode(AgentMode::Ask).await.unwrap();
    handle.submit(handle.classify("run it")).await.unwrap();

    let mut request_id = None;
    while let Some(ev) = rx.recv().await {
        if let AppEventKind::Agent(env) = &ev.kind
            && let AgentEvent::Tool(ToolEvent::ApprovalRequested { request_id: id, .. }) =
                &env.event
        {
            request_id = Some(*id);
            break;
        }
    }
    let request_id = request_id.expect("approval requested");
    let (request_id, _) = review_host(&handle, request_id).await;
    let approval = || Command::Respond {
        request_id,
        response: UserResponse::Approval(ApprovalDecision::ConfirmHostOnce),
    };

    let applied = handle.apply(approval()).await.unwrap();
    assert_eq!(applied, CommandResult::Applied);

    let refused = handle.apply(approval()).await.unwrap();
    assert_eq!(
        refused,
        CommandResult::Refused,
        "the request was closed by the first answer"
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn answer_tool_asks_the_user_and_hands_back_their_reply() {
    const QUESTION: &str = "which database?";
    const ANSWER: &str = "postgres";
    let tmp = tempdir::TempDir::new("app-runtime-question").unwrap();
    let app = AppBuilder::new(tmp.path());
    let mock = MockProvider::new(vec![
        tool_response(
            "c1",
            "answer",
            serde_json::json!({
                "question": QUESTION,
                "options": [{ "label": ANSWER }, { "label": "sqlite" }]
            }),
        ),
        text_response("done"),
    ]);
    let handle = spawn_app(&app, Box::new(mock)).await;
    let mut rx = handle.subscribe();
    handle
        .submit(handle.classify("set up the database"))
        .await
        .unwrap();

    let mut request_id = None;
    while let Some(ev) = rx.recv().await {
        if let AppEventKind::Agent(env) = &ev.kind {
            if let AgentEvent::Tool(ToolEvent::QuestionAsked {
                request_id: id,
                question,
            }) = &env.event
            {
                assert_eq!(question.question, QUESTION);
                assert_eq!(question.options.len(), 2);
                request_id = Some(*id);
                break;
            }
            if let AgentEvent::Turn(TurnEvent::Completed { .. }) = &env.event {
                panic!("turn completed without asking the user");
            }
        }
    }
    let request_id = request_id.expect("question asked");
    assert!(
        matches!(handle.state().levels.phase, AppPhase::Awaiting { .. }),
        "phase: {:?}",
        handle.state().levels.phase
    );

    assert!(
        matches!(handle.state().pending_request, Some((_, AgentEvent::Tool(ToolEvent::QuestionAsked { request_id: id, .. }))) if id == request_id)
    );
    handle
        .respond(
            request_id,
            UserResponse::Answer(AnswerResponse::Answered {
                answer: ANSWER.into(),
            }),
        )
        .await;
    assert!(handle.state().pending_request.is_none());

    while let Some(ev) = rx.recv().await {
        if let AppEventKind::Agent(env) = &ev.kind
            && matches!(env.event, AgentEvent::Turn(TurnEvent::Completed { .. }))
        {
            break;
        }
    }
    let answered = history(&handle).iter().any(|message| {
        message.content.iter().any(|block| match block {
            ContentBlock::ToolResult { content, .. } => content
                .iter()
                .any(|block| matches!(block, ContentBlock::Text { text } if text.contains(ANSWER))),
            _ => false,
        })
    });
    assert!(answered, "the user's answer must reach the model");
    handle.shutdown().await;
}

async fn spawn_loop_limit_app(tmp: &tempdir::TempDir) -> App {
    std::fs::write(tmp.path().join("note.txt"), "hello").unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let mock = MockProvider::new(vec![
        tool_response("c1", "file_read", serde_json::json!({"path": "note.txt"})),
        tool_response("c2", "file_read", serde_json::json!({"path": "note.txt"})),
        tool_response("c3", "file_read", serde_json::json!({"path": "note.txt"})),
        text_response("done"),
    ]);
    let agents = app.build_agent_with_provider(Box::new(mock)).await.unwrap();
    spawn_runtime(
        AppId::next(),
        agents,
        None,
        tmp.path().to_path_buf(),
        AppConfig {
            max_iters: 2,
            ..AppConfig::default()
        },
        None,
    )
}

#[tokio::test]
async fn loop_limit_continue_completes_turn() {
    let tmp = tempdir::TempDir::new("app-runtime-loop-limit-continue").unwrap();
    let handle = spawn_loop_limit_app(&tmp).await;
    let mut rx = handle.subscribe();
    handle.submit(handle.classify("read it")).await.unwrap();

    let mut request_id = None;
    while let Some(ev) = rx.recv().await {
        if let AppEventKind::Agent(env) = &ev.kind {
            match &env.event {
                AgentEvent::Turn(TurnEvent::LoopLimitReached { request_id: id, .. }) => {
                    request_id = Some(*id);
                    break;
                }
                AgentEvent::Turn(TurnEvent::Completed { .. } | TurnEvent::Failed { .. }) => {
                    panic!("turn ended without loop limit prompt");
                }
                _ => {}
            }
        }
    }
    let request_id = request_id.expect("loop limit requested");
    assert!(
        matches!(handle.state().levels.phase, AppPhase::Awaiting { .. }),
        "phase: {:?}",
        handle.state().levels.phase
    );
    assert!(
        matches!(handle.state().pending_request, Some((_, AgentEvent::Turn(TurnEvent::LoopLimitReached { request_id: id, .. }))) if id == request_id)
    );
    handle
        .respond(
            request_id,
            UserResponse::LoopLimit(LoopLimitDecision::Continue),
        )
        .await;
    assert!(handle.state().pending_request.is_none());

    while let Some(ev) = rx.recv().await {
        if let AppEventKind::Agent(env) = &ev.kind
            && matches!(env.event, AgentEvent::Turn(TurnEvent::Completed { .. }))
        {
            break;
        }
    }
    assert!(handle.state().levels.phase.is_idle());
    handle.shutdown().await;
}

#[tokio::test]
async fn prompt_exits_loop_limit_without_hanging() {
    let tmp = tempdir::TempDir::new("app-runtime-loop-limit-prompt").unwrap();
    let handle = spawn_loop_limit_app(&tmp).await;
    let err = handle.prompt("read it").await.unwrap_err();
    assert_eq!(err.to_string(), MAX_ITERS_EXCEEDED);
    assert!(handle.state().levels.phase.is_idle());
    handle.shutdown().await;
}

fn last_jsonl_line(path: &Path) -> String {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn never_todo_write_session_has_no_todo_list_line() {
    let tmp = tempdir::TempDir::new("app-runtime-no-todo").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let mock = MockProvider::new(vec![text_response("one"), text_response("two")]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock), session).await;
    assert_eq!(handle.prompt("first").await.unwrap(), "one");
    assert_eq!(handle.prompt("second").await.unwrap(), "two");
    handle.shutdown().await;

    let records = Session::open(&dir, "s1")
        .await
        .unwrap()
        .load_records()
        .await
        .unwrap();
    assert!(
        !records.iter().any(|r| matches!(r, Record::TodoList { .. })),
        "never-write sessions must not grow a todo_list line"
    );
}

#[tokio::test]
async fn todo_write_appends_snapshot_without_advancing_prefix() {
    let tmp = tempdir::TempDir::new("app-runtime-todo-snap").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let mock = MockProvider::new(vec![
        tool_response("c1", "todo_write", serde_json::json!({"todos": []})),
        text_response("cleared"),
        text_response("next"),
    ]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let path = session.path().to_path_buf();
    let handle = spawn_app_session(&app, Box::new(mock), session).await;
    handle.set_mode(AgentMode::Plan).await.unwrap();
    assert_eq!(handle.prompt("clear list").await.unwrap(), "cleared");
    let last = last_jsonl_line(&path);
    assert!(
        last.contains("\"type\":\"todo_list\""),
        "last line after write must be snapshot: {last}"
    );
    assert!(last.contains("\"items\":[]"), "{last}");

    assert_eq!(handle.prompt("second").await.unwrap(), "next");
    handle.shutdown().await;

    let loaded = loaded_messages(&dir, "s1").await;
    assert_eq!(user_texts(&loaded), vec!["clear list", "second"]);
}

#[tokio::test]
async fn cancel_does_not_roll_back_todos() {
    use tokio::sync::oneshot;

    struct WriteThenBlock {
        release: Mutex<Option<oneshot::Receiver<()>>>,
        step: Mutex<u8>,
    }

    #[async_trait]
    impl Provider for WriteThenBlock {
        async fn complete(
            &self,
            _req: &Request,
            _options: &CallOptions,
        ) -> Result<Response, ProviderError> {
            let n = {
                let mut step = self.step.lock().unwrap();
                let n = *step;
                *step += 1;
                n
            };
            if n == 0 {
                return Ok(tool_response(
                    "c1",
                    "todo_write",
                    serde_json::json!({
                        "todos":[{"id":"a","content":"one","status":"in_progress"}]
                    }),
                ));
            }
            let rx = self.release.lock().unwrap().take();
            if let Some(rx) = rx {
                let _ = rx.await;
            }
            Ok(text_response("late"))
        }

        async fn stream(
            &self,
            _req: &Request,
            _options: &CallOptions,
        ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
            Err(ProviderError::Api {
                status: 500,
                body: "no stream".into(),
            })
        }

        fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
            ModelInfo::non_streaming(&self.provider_name(), id)
        }

        fn provider_name(&self) -> ProviderName {
            ProviderName::Custom("todo-cancel".into())
        }
    }

    let (tx, rx) = oneshot::channel();
    let provider = WriteThenBlock {
        release: Mutex::new(Some(rx)),
        step: Mutex::new(0),
    };
    let tmp = tempdir::TempDir::new("app-runtime-todo-cancel").unwrap();
    let app = AppBuilder::new(tmp.path());
    let agents = app
        .build_agent_with_provider(Box::new(provider))
        .await
        .unwrap();
    let handle = spawn_runtime(
        AppId::next(),
        agents,
        None,
        tmp.path().to_path_buf(),
        AppConfig::default(),
        None,
    );
    handle.set_mode(AgentMode::Plan).await.unwrap();
    let mut sub = handle.subscribe();
    handle.submit(handle.classify("plan")).await.unwrap();

    let mut turn_id = None;
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(2), sub.recv()).await {
            Ok(Some(ev)) if wrote_todos(&ev) => break,
            Ok(Some(ev)) => {
                if turn_id.is_none() {
                    turn_id = turn_id_of(&ev);
                }
            }
            Ok(None) => panic!("channel closed before the checklist"),
            Err(_) => panic!("timeout waiting for the checklist"),
        }
    }
    let turn_id = turn_id.unwrap_or_else(|| match handle.state().levels.phase {
        AppPhase::Running { turn_id } | AppPhase::Cancelling { turn_id } => turn_id,
        _ => panic!("expected a running turn"),
    });
    handle.cancel(turn_id);
    drop(tx);
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(2), sub.recv()).await {
            Ok(Some(ev)) if is_turn_cancelled(&ev) => break,
            Ok(Some(_)) => {}
            Ok(None) => panic!("channel closed before TurnCancelled"),
            Err(_) => panic!("timeout waiting for cancel"),
        }
    }
    assert_eq!(handle.todos().items[0].id, "a");
    handle.shutdown().await;
}

#[tokio::test]
async fn rewind_restores_previous_todo_list() {
    let tmp = tempdir::TempDir::new("app-runtime-todo-rewind").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let mock = MockProvider::new(vec![
        tool_response(
            "c1",
            "todo_write",
            serde_json::json!({
                "todos":[{"id":"a","content":"one","status":"pending"}]
            }),
        ),
        text_response("first"),
        tool_response(
            "c2",
            "todo_write",
            serde_json::json!({
                "todos":[{"id":"b","content":"two","status":"in_progress"}]
            }),
        ),
        text_response("second"),
    ]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let agents = app.build_agent_with_provider(Box::new(mock)).await.unwrap();
    let handle = spawn_runtime(
        AppId::next(),
        agents,
        Some(session),
        tmp.path().to_path_buf(),
        AppConfig::default(),
        None,
    );
    handle.set_mode(AgentMode::Plan).await.unwrap();
    assert_eq!(handle.prompt("t1").await.unwrap(), "first");
    assert_eq!(handle.prompt("t2").await.unwrap(), "second");
    assert_eq!(handle.todos().items[0].id, "b");

    let mut sub = handle.subscribe();
    handle.rewind().await.unwrap();
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(2), sub.recv()).await {
            Ok(Some(ev)) if is_history_changed(&ev) => {
                assert_eq!(handle.todos().items[0].id, "a");
                break;
            }
            Ok(Some(_)) => {}
            Ok(None) => panic!("channel closed before HistoryChanged"),
            Err(_) => panic!("timeout waiting for rewind"),
        }
    }
    assert_eq!(handle.todos().items[0].id, "a");
    handle.shutdown().await;

    let records = Session::open(&dir, "s1")
        .await
        .unwrap()
        .load_records()
        .await
        .unwrap();
    let last_list = records.iter().rev().find_map(|r| match r {
        Record::TodoList { items, .. } => Some(items.as_slice()),
        _ => None,
    });
    assert_eq!(last_list.unwrap()[0].id, "a");
}

#[tokio::test]
async fn next_prompt_clears_finished_todos() {
    let tmp = tempdir::TempDir::new("app-runtime-todo-dismiss").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let mock = MockProvider::new(vec![
        tool_response(
            "c1",
            "todo_write",
            serde_json::json!({
                "todos":[{"id":"a","content":"one","status":"completed"}]
            }),
        ),
        text_response("done"),
        text_response("next"),
    ]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock), session).await;
    handle.set_mode(AgentMode::Plan).await.unwrap();
    assert_eq!(handle.prompt("t1").await.unwrap(), "done");
    assert_eq!(handle.todos().items[0].id, "a");
    assert_eq!(handle.prompt("t2").await.unwrap(), "next");
    assert!(handle.todos().is_empty());
    handle.shutdown().await;

    let records = Session::open(&dir, "s1")
        .await
        .unwrap()
        .load_records()
        .await
        .unwrap();
    let last_list = records.iter().rev().find_map(|r| match r {
        Record::TodoList { items, .. } => Some(items.as_slice()),
        _ => None,
    });
    assert!(last_list.unwrap().is_empty());
}

#[tokio::test]
async fn resume_hydrates_todos_from_snapshot() {
    let tmp = tempdir::TempDir::new("app-runtime-todo-hydrate").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let mock1 = MockProvider::new(vec![
        tool_response(
            "c1",
            "todo_write",
            serde_json::json!({
                "todos":[{"id":"keep","content":"stay","status":"pending"}]
            }),
        ),
        text_response("one"),
    ]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock1), session).await;
    assert_eq!(handle.prompt("first").await.unwrap(), "one");
    handle.shutdown().await;

    let mock2 = MockProvider::new(vec![text_response("two")]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock2), session).await;
    assert_eq!(handle.todos().items.len(), 1);
    assert_eq!(handle.todos().items[0].id, "keep");
    handle.shutdown().await;
}

#[tokio::test]
async fn slash_clear_does_not_copy_todos_to_new_session() {
    let tmp = tempdir::TempDir::new("app-runtime-clear-todos").unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let mock = MockProvider::new(vec![
        tool_response(
            "c1",
            "todo_write",
            serde_json::json!({
                "todos":[{"id":"old","content":"gone","status":"pending"}]
            }),
        ),
        text_response("one"),
        text_response("fresh"),
    ]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let agents = app.build_agent_with_provider(Box::new(mock)).await.unwrap();
    let handle = spawn_runtime(
        AppId::next(),
        agents,
        Some(session),
        tmp.path().to_path_buf(),
        AppConfig::default(),
        None,
    );
    handle.set_mode(AgentMode::Plan).await.unwrap();
    assert_eq!(handle.prompt("first").await.unwrap(), "one");
    assert!(!handle.todos().is_empty());

    handle.prompt("/clear").await.unwrap();
    assert!(handle.todos().is_empty());
    assert_eq!(handle.prompt("hello").await.unwrap(), "fresh");
    let sid = handle.session_id().expect("new session");
    handle.shutdown().await;

    let fresh = Session::open(&dir, &sid)
        .await
        .unwrap()
        .load_records()
        .await
        .unwrap();
    assert!(
        !fresh.iter().any(|r| matches!(r, Record::TodoList { .. })),
        "new session must not inherit the old todo_list"
    );
}

fn agent_envelopes(events: &[Arc<AppEvent>]) -> Vec<&AgentEventEnvelope> {
    events
        .iter()
        .filter_map(|e| match &e.kind {
            AppEventKind::Agent(env) => Some(env),
            _ => None,
        })
        .collect()
}

fn assert_one_started_one_terminal(envs: &[&AgentEventEnvelope]) {
    assert!(
        matches!(
            envs.first().map(|e| &e.event),
            Some(AgentEvent::Turn(TurnEvent::Started))
        ),
        "first agent event must be TurnStarted: {envs:?}"
    );
    let started = envs
        .iter()
        .filter(|e| matches!(e.event, AgentEvent::Turn(TurnEvent::Started)))
        .count();
    let terminal = envs
        .iter()
        .filter(|e| {
            matches!(
                e.event,
                AgentEvent::Turn(
                    TurnEvent::Completed { .. }
                        | TurnEvent::Cancelled { .. }
                        | TurnEvent::Failed { .. }
                )
            )
        })
        .count();
    assert_eq!(started, 1, "exactly one Started");
    assert_eq!(terminal, 1, "exactly one terminal");
    assert!(
        matches!(
            envs.last().map(|e| &e.event),
            Some(AgentEvent::Turn(
                TurnEvent::Completed { .. }
                    | TurnEvent::Cancelled { .. }
                    | TurnEvent::Failed { .. }
            ))
        ),
        "last agent event must be terminal"
    );
    let turn_id = envs[0].turn_id;
    assert!(
        envs.iter().all(|e| e.turn_id == turn_id),
        "all agent events must belong to the active turn"
    );
}

#[tokio::test]
async fn successful_turn_lifecycle_matches_invariants() {
    let tmp = tempdir::TempDir::new("app-runtime-lifecycle").unwrap();
    let app = AppBuilder::new(tmp.path());
    let mock = MockProvider::new(vec![text_response("hello")]);
    let handle = spawn_app(&app, Box::new(mock)).await;
    assert!(handle.state().levels.phase.is_idle());

    let mut rx = handle.subscribe();
    assert_eq!(handle.prompt("hi").await.unwrap(), "hello");
    assert!(handle.state().levels.phase.is_idle());

    let mut events = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        events.push(ev);
    }
    let envs = agent_envelopes(&events);
    assert_one_started_one_terminal(&envs);
    assert!(matches!(
        envs.last().map(|e| &e.event),
        Some(AgentEvent::Turn(TurnEvent::Completed { .. }))
    ));
    handle.shutdown().await;
}

#[tokio::test]
async fn cancelled_turn_lifecycle_matches_invariants() {
    let (tx, provider) = block_once("block-lifecycle", "late");
    let tmp = tempdir::TempDir::new("app-runtime-cancel-lifecycle").unwrap();
    let app = AppBuilder::new(tmp.path());
    let handle = spawn_app(&app, Box::new(provider)).await;
    let mut sub = handle.subscribe();
    handle.submit(handle.classify("block")).await.unwrap();

    let mut events = Vec::new();
    let mut cancelled = false;
    loop {
        match tokio::time::timeout(std::time::Duration::from_secs(2), sub.recv()).await {
            Ok(Some(ev)) => {
                if !cancelled
                    && let AppEventKind::Agent(env) = &ev.kind
                    && matches!(env.event, AgentEvent::Turn(TurnEvent::Started))
                {
                    assert!(matches!(
                        handle.state().levels.phase,
                        AppPhase::Running { turn_id } if turn_id == env.turn_id
                    ));
                    handle.cancel(env.turn_id);
                    cancelled = true;
                }
                let done = is_turn_cancelled(&ev);
                events.push(ev);
                if done {
                    break;
                }
            }
            Ok(None) => panic!("channel closed before TurnCancelled"),
            Err(_) => panic!("timeout waiting for TurnCancelled"),
        }
    }
    drop(tx);
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            if handle.state().levels.phase.is_idle() {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("timeout waiting for Idle phase");
    let envs = agent_envelopes(&events);
    assert_one_started_one_terminal(&envs);
    assert!(matches!(
        envs.last().map(|e| &e.event),
        Some(AgentEvent::Turn(TurnEvent::Cancelled { .. }))
    ));
    handle.shutdown().await;
}

#[tokio::test]
async fn bang_shell_does_not_call_provider() {
    let tmp = tempdir::TempDir::new("app-runtime-shell").unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let mock = MockProvider::new(vec![]);
    let handle = spawn_app(&app, Box::new(mock)).await;

    let out = handle.prompt("!echo hi").await.unwrap();
    assert!(out.contains("hi"), "{out}");
    assert!(
        handle.state().levels.phase.is_idle(),
        "shell should return to idle"
    );

    let history = history(&handle);
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].role, Role::User);
    let parsed = LocalShell::try_parse(&user_texts(&history)[0]).expect("envelope");
    assert_eq!(parsed.command, "echo hi");
    assert_eq!(parsed.exit_code, Some(0));
    assert!(parsed.output.contains("hi"), "{}", parsed.output);
    handle.shutdown().await;
}

#[tokio::test]
async fn ask_mode_bang_shell_runs_without_approval() {
    let tmp = tempdir::TempDir::new("app-runtime-shell-ask").unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let handle = spawn_app(&app, Box::new(MockProvider::new(vec![]))).await;
    handle.set_mode(AgentMode::Ask).await.unwrap();

    let out = handle.prompt("!echo hi").await.unwrap();
    assert!(out.contains("hi"), "{out}");
    assert!(handle.state().levels.phase.is_idle());
    assert!(handle.state().levels.ask_restricted);
    let parsed = LocalShell::try_parse(&user_texts(&history(&handle))[0]).expect("envelope");
    assert_eq!(parsed.command, "echo hi");
    assert_eq!(parsed.exit_code, Some(0));
    handle.shutdown().await;
}

#[tokio::test]
async fn empty_bang_does_not_push_history() {
    let tmp = tempdir::TempDir::new("app-runtime-shell-empty").unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let handle = spawn_app(&app, Box::new(MockProvider::new(vec![]))).await;
    let out = handle.prompt("!").await.unwrap();
    assert!(out.contains("empty shell command"), "{out}");
    assert!(history(&handle).is_empty());
    handle.shutdown().await;
}

#[tokio::test]
async fn bang_shell_nonzero_exit_is_finished_not_agent_turn() {
    let tmp = tempdir::TempDir::new("app-runtime-shell-exit").unwrap();
    let app = AppBuilder::new(tmp.path());
    let handle = spawn_app(&app, Box::new(MockProvider::new(vec![]))).await;
    let mut rx = handle.subscribe();
    handle.submit(handle.classify("!exit 7")).await.unwrap();
    wait_settled(&mut rx).await;
    let parsed = LocalShell::try_parse(&user_texts(&history(&handle))[0]).unwrap();
    assert_eq!(parsed.exit_code, Some(7));
    assert!(
        parsed.output.contains("[exit code: 7]"),
        "{}",
        parsed.output
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn bang_shell_cancel_commits_cancelled_envelope() {
    let tmp = tempdir::TempDir::new("app-runtime-shell-cancel").unwrap();
    let app = AppBuilder::new(tmp.path());
    let handle = spawn_app(&app, Box::new(MockProvider::new(vec![]))).await;
    let mut rx = handle.subscribe();
    handle.submit(handle.classify("!sleep 60")).await.unwrap();

    let turn_id = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            let ev = rx
                .recv()
                .await
                .expect("channel closed before shell started");
            if let AppEventKind::Shell(ShellEvent::Started { .. }) = ev.kind {
                return handle.state().levels.phase.turn_id().expect("running");
            }
        }
    })
    .await
    .expect("timeout waiting for shell start");

    handle.cancel(turn_id);
    wait_settled(&mut rx).await;

    let parsed = LocalShell::try_parse(&user_texts(&history(&handle))[0]).unwrap();
    assert_eq!(parsed.command, "sleep 60");
    assert_eq!(parsed.error.as_deref(), Some("cancelled"));
    assert!(handle.state().levels.phase.is_idle());
    handle.shutdown().await;
}

#[tokio::test]
async fn bang_shell_persists_and_rewinds() {
    let tmp = tempdir::TempDir::new("app-runtime-shell-sess").unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();

    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(MockProvider::new(vec![])), session).await;
    let _ = handle.prompt("!echo persisted").await.unwrap();
    handle.shutdown().await;

    let loaded = loaded_messages(&dir, "s1").await;
    let text = loaded
        .iter()
        .find(|m| m.role == Role::User)
        .and_then(|m| {
            m.content.iter().find_map(|b| match b {
                ContentBlock::Text { text } => Some(text.as_str()),
                _ => None,
            })
        })
        .expect("user envelope");
    let parsed = LocalShell::try_parse(text).expect("envelope");
    assert_eq!(parsed.command, "echo persisted");

    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(MockProvider::new(vec![])), session).await;
    assert_eq!(history(&handle).len(), 1);
    let mut sub = handle.subscribe();
    handle.rewind().await.unwrap();
    wait_rewound(&mut sub).await;
    assert!(history(&handle).is_empty());
    handle.shutdown().await;
}

#[tokio::test]
async fn bang_shell_queues_behind_agent_turn() {
    use tokio::sync::oneshot;
    struct BlockProvider {
        release: Mutex<Option<oneshot::Receiver<()>>>,
    }
    #[async_trait]
    impl Provider for BlockProvider {
        async fn complete(
            &self,
            _req: &Request,
            _options: &CallOptions,
        ) -> Result<Response, ProviderError> {
            let rx = self.release.lock().unwrap().take().unwrap();
            let _ = rx.await;
            Ok(text_response("done"))
        }
        async fn stream(
            &self,
            _req: &Request,
            _options: &CallOptions,
        ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
            Err(ProviderError::Api {
                status: 500,
                body: "unused".into(),
            })
        }
        fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
            ModelInfo::non_streaming(&self.provider_name(), id)
        }
        fn provider_name(&self) -> ProviderName {
            ProviderName::Custom("block-shell-queue".into())
        }
    }

    let (tx, rx) = oneshot::channel();
    let tmp = tempdir::TempDir::new("app-runtime-shell-queue").unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let handle = spawn_app(
        &app,
        Box::new(BlockProvider {
            release: Mutex::new(Some(rx)),
        }),
    )
    .await;
    let mut sub = handle.subscribe();
    handle.submit(handle.classify("block")).await.unwrap();
    let _ = wait_turn_id(&mut sub).await;
    handle
        .submit(handle.classify("!echo queued"))
        .await
        .unwrap();
    let _ = tx.send(());
    wait_settled(&mut sub).await;
    wait_settled(&mut sub).await;

    let texts = user_texts(&history(&handle));
    assert_eq!(texts.len(), 2, "{texts:?}");
    assert_eq!(texts[0], "block");
    let parsed = LocalShell::try_parse(&texts[1]).unwrap();
    assert_eq!(parsed.command, "echo queued");
    handle.shutdown().await;
}

/// A response that reports its own token usage, so a test can tell whose
/// usage reached published state.
fn text_response_using(text: &str, usage: Usage) -> Response {
    Response {
        usage: Some(usage),
        ..text_response(text)
    }
}

const CHILD_USAGE: Usage = Usage {
    input_tokens: 900,
    output_tokens: 100,
    cache_read_tokens: None,
    reasoning_tokens: 0,
};

#[tokio::test]
async fn task_runs_a_subagent_and_returns_its_report() {
    let tmp = tempdir::TempDir::new("app-runtime-subagent").unwrap();
    std::fs::write(tmp.path().join("note.txt"), "hello").unwrap();
    let mock = MockProvider::new(vec![
        tool_response(
            "c1",
            "task",
            serde_json::json!({
                "description": "read note.txt",
                "prompt": "read note.txt and report what it says",
                "role": "explore",
            }),
        ),
        text_response_using("the file says hello", CHILD_USAGE),
        text_response("done"),
    ]);
    let app = AppBuilder::new(tmp.path());
    let agents = app.build_agent_with_provider(Box::new(mock)).await.unwrap();
    let main_id = agents.main.id();
    let handle = spawn_runtime(
        AppId::next(),
        agents,
        None,
        tmp.path().to_path_buf(),
        AppConfig::default(),
        None,
    );
    let mut rx = handle.subscribe();

    assert_eq!(handle.prompt("delegate it").await.unwrap(), "done");

    let subagents = handle.subagents();
    assert_eq!(subagents.len(), 1, "{subagents:?}");
    assert_eq!(subagents[0].name, "explore#1");
    assert_eq!(subagents[0].role, "explore");
    assert_eq!(subagents[0].label, "read note.txt");
    let message = history(&handle)
        .iter()
        .position(|row| {
            row.content
                .iter()
                .any(|block| matches!(block, ContentBlock::ToolUse(tool) if tool.id() == "c1"))
        })
        .unwrap();
    assert_eq!(subagents[0].dialog.spawn_position, Some((message, 0)));
    assert_eq!(subagents[0].steps, 1, "the subagent ran one step");
    assert!(matches!(subagents[0].status, NodeStatus::Completed));

    let report_reached_the_model = history(&handle).iter().any(|message| {
        message.content.iter().any(|block| match block {
            ContentBlock::ToolResult { content, .. } => content
                .iter()
                .any(|block| matches!(block, ContentBlock::Text { text } if text.contains("the file says hello"))),
            _ => false,
        })
    });
    assert!(
        report_reached_the_model,
        "the subagent's report is the tool result"
    );

    let mut child_events = 0;
    let mut child_ids = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        if let AppEventKind::Agent(env) = &ev.kind
            && env.agent_id != main_id
        {
            child_events += 1;
            if !child_ids.contains(&env.agent_id) {
                child_ids.push(env.agent_id);
            }
        }
    }
    assert_eq!(child_ids.len(), 1, "one subagent reported");
    assert!(child_events > 0, "its events reached subscribers");
    let status = handle.prompt("/trace").await.unwrap();
    assert!(status.contains("oven trace show"), "{status}");
    handle.shutdown().await;
    let runs = crate::trace::list_traces(&tmp.path().join("traces/runs"))
        .await
        .unwrap();
    let trace = crate::trace::read_trace(&tmp.path().join("traces/runs"), &runs[0].id, None)
        .await
        .unwrap();
    let call = trace
        .events
        .iter()
        .find_map(|e| match &e.event {
            AgentEvent::Tool(ToolEvent::Started { call_id, name, .. }) if name == "task" => {
                Some(*call_id)
            }
            _ => None,
        })
        .unwrap();
    assert_eq!(subagents[0].dialog.spawn_call, Some(call));
    assert!(trace.events.iter().any(|e| e.agent_id == child_ids[0] &&
        matches!(e.event, AgentEvent::Turn(TurnEvent::Context {parent:Some(pair), ..}) if pair == (main_id,call))));
    let stored = std::fs::read_to_string(crate::trace::trace_path(
        &tmp.path().join("traces/runs"),
        &runs[0].id,
    ))
    .unwrap();
    assert!(!stored.contains("note.txt") && !stored.contains("the file says hello"));
}

/// The task a subagent was given is its first user message. The loop is
/// handed the prompt and never reports it, so the runtime raises it: a
/// frontend that shows the subagent's transcript has to be told what it was
/// asked.
#[tokio::test]
async fn a_subagent_says_what_it_was_asked() {
    let tmp = tempdir::TempDir::new("app-runtime-subagent-prompt").unwrap();
    let mock = MockProvider::new(vec![
        tool_response(
            "c1",
            "task",
            serde_json::json!({
                "description": "read note.txt",
                "prompt": "read note.txt and report what it says",
                "role": "explore",
            }),
        ),
        text_response("the file says hello"),
        text_response("done"),
    ]);
    let app = AppBuilder::new(tmp.path());
    let agents = app.build_agent_with_provider(Box::new(mock)).await.unwrap();
    let handle = spawn_runtime(
        AppId::next(),
        agents,
        None,
        tmp.path().to_path_buf(),
        AppConfig::default(),
        None,
    );
    let mut rx = handle.subscribe();

    assert_eq!(handle.prompt("delegate it").await.unwrap(), "done");

    let subagent = handle.subagents()[0].id;
    let mut prompts = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        if let AppEventKind::Agent(env) = &ev.kind
            && env.agent_id == subagent
            && let AgentEvent::Turn(TurnEvent::Prompt { text }) = &env.event
        {
            prompts.push(text.clone());
        }
    }
    assert_eq!(
        prompts,
        vec!["read note.txt and report what it says".to_string()],
        "the task is the subagent's first user message, raised once"
    );
    handle.shutdown().await;
}

/// With subagents disabled the delegation tools are not mounted at all, so a
/// call to one fails the way any unknown tool does.
#[tokio::test]
async fn subagents_can_be_turned_off() {
    let tmp = tempdir::TempDir::new("app-runtime-subagent-off").unwrap();
    let mock = MockProvider::new(vec![
        tool_response(
            "c1",
            "task",
            serde_json::json!({ "description": "x", "prompt": "y" }),
        ),
        text_response("no subagent for me"),
    ]);
    let app = AppBuilder::new(tmp.path())
        .with_config(AppConfig {
            subagents: crate::core::config::SubagentConfig {
                enabled: false,
                ..Default::default()
            },
            ..AppConfig::default()
        })
        .await;
    let agents = app.build_agent_with_provider(Box::new(mock)).await.unwrap();
    let handle = spawn_runtime(
        AppId::next(),
        agents,
        None,
        tmp.path().to_path_buf(),
        app.config().clone(),
        None,
    );

    assert_eq!(
        handle.prompt("delegate it").await.unwrap(),
        "no subagent for me"
    );
    assert!(handle.subagents().is_empty());
    let refused = history(&handle).iter().any(|message| {
        message.content.iter().any(|block| match block {
            ContentBlock::ToolResult { content, .. } => content
                .iter()
                .any(|block| matches!(block, ContentBlock::Text { text } if text.contains("unknown tool: task"))),
            _ => false,
        })
    });
    assert!(refused, "the unmounted tool is reported as unknown");
    handle.shutdown().await;
}

/// A response carrying several tool calls, which the model emits whenever it
/// wants work done in parallel.
fn parallel_tool_response(calls: &[(&str, &str, serde_json::Value)]) -> Response {
    Response {
        content: calls
            .iter()
            .map(|(id, name, input)| ContentBlock::ToolUse(ToolUse::new(*id, *name, input.clone())))
            .collect(),
        ..tool_response(calls[0].0, calls[0].1, calls[0].2.clone())
    }
}

enum SubagentWait {
    Both(tokio::sync::Barrier),
    Delay(Duration),
}

struct SubagentProvider {
    driver: MockProvider,
    wait: SubagentWait,
}

impl SubagentProvider {
    fn rendezvous(responses: Vec<Response>) -> Self {
        Self {
            driver: MockProvider::new(responses),
            wait: SubagentWait::Both(tokio::sync::Barrier::new(2)),
        }
    }
    fn slow(responses: Vec<Response>, delay: Duration) -> Self {
        Self {
            driver: MockProvider::new(responses),
            wait: SubagentWait::Delay(delay),
        }
    }
}

#[async_trait]
impl Provider for SubagentProvider {
    async fn complete(
        &self,
        req: &Request,
        options: &CallOptions,
    ) -> Result<Response, ProviderError> {
        if !is_subagent(req) {
            return self.driver.complete(req, options).await;
        }
        match &self.wait {
            SubagentWait::Both(barrier) => {
                barrier.wait().await;
            }
            SubagentWait::Delay(delay) => tokio::time::sleep(*delay).await,
        }
        Ok(text_response("the subagent's report"))
    }

    async fn stream(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
        Err(ProviderError::Api {
            status: 500,
            body: "stream disabled in mock".into(),
        })
    }

    fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        ModelInfo::non_streaming(&self.provider_name(), id)
    }

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom(
            match self.wait {
                SubagentWait::Both(_) => "rendezvous",
                SubagentWait::Delay(_) => "slow-subagent",
            }
            .into(),
        )
    }
}

/// Two subagents asked for in one response have to run at the same time: each
/// waits for the other to arrive before answering.
#[tokio::test]
async fn tool_calls_in_one_step_run_concurrently() {
    let tmp = tempdir::TempDir::new("app-runtime-parallel-tasks").unwrap();
    let delegate = |id: &'static str, label: &str| {
        (
            id as &'static str,
            "task",
            serde_json::json!({
                "description": label,
                "prompt": format!("look into {label}"),
                "role": "explore",
            }),
        )
    };
    let mock = SubagentProvider::rendezvous(vec![
        parallel_tool_response(&[delegate("c1", "one"), delegate("c2", "two")]),
        text_response("both done"),
    ]);
    let app = AppBuilder::new(tmp.path());
    let agents = app.build_agent_with_provider(Box::new(mock)).await.unwrap();
    let handle = spawn_runtime(
        AppId::next(),
        agents,
        None,
        tmp.path().to_path_buf(),
        AppConfig::default(),
        None,
    );

    let out = tokio::time::timeout(Duration::from_secs(5), handle.prompt("delegate both"))
        .await
        .expect("both subagents must be able to run at once")
        .unwrap();
    assert_eq!(out, "both done");
    assert_eq!(handle.subagents().len(), 2);
    handle.shutdown().await;
}

/// Answers the driver's first request only once the test lets it, so the test
/// can reach into the running turn before it asks for anything.
struct GatedProvider {
    gate: Arc<Notify>,
    first: AtomicBool,
    responses: Mutex<std::collections::VecDeque<Response>>,
}

impl GatedProvider {
    fn new(gate: Arc<Notify>, responses: Vec<Response>) -> Self {
        Self {
            gate,
            first: AtomicBool::new(true),
            responses: Mutex::new(responses.into()),
        }
    }
}

#[async_trait]
impl Provider for GatedProvider {
    async fn complete(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> Result<Response, ProviderError> {
        if self.first.swap(false, Ordering::SeqCst) {
            self.gate.notified().await;
        }
        self.responses
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| ProviderError::Api {
                status: 500,
                body: "no more mock responses".into(),
            })
    }

    async fn stream(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
        Err(ProviderError::Api {
            status: 500,
            body: "stream disabled in mock".into(),
        })
    }

    fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        ModelInfo::non_streaming(&self.provider_name(), id)
    }

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom("gated".into())
    }
}

/// A subagent that finishes while the driver works reaches the driver's next
/// request as a notice, so it does not have to keep asking `task_output`.
#[tokio::test]
async fn a_finished_subagent_notifies_the_driver() {
    const NOTICE: &str = "explore#1: done · 3 steps, 6 tool calls · 1040 tokens · 32.4s";
    let tmp = tempdir::TempDir::new("app-runtime-subagent-notice").unwrap();
    std::fs::write(tmp.path().join("note.txt"), "hello").unwrap();
    let gate = Arc::new(Notify::new());
    let mock = GatedProvider::new(
        Arc::clone(&gate),
        vec![
            tool_response("c1", "file_read", serde_json::json!({"path": "note.txt"})),
            text_response("done"),
        ],
    );
    let app = AppBuilder::new(tmp.path());
    let agents = app.build_agent_with_provider(Box::new(mock)).await.unwrap();
    let inbox = Arc::clone(&agents.inbox);
    let app = Arc::new(spawn_runtime(
        AppId::next(),
        agents,
        None,
        tmp.path().to_path_buf(),
        AppConfig::default(),
        None,
    ));
    let mut phase = app.watch_state();
    let replying = {
        let app = Arc::clone(&app);
        tokio::spawn(async move { app.prompt("read it").await })
    };

    // The driver holds its first request at the gate, so the notice is in its
    // inbox before it has asked the provider anything.
    while !matches!(phase.borrow().levels.phase, AppPhase::Running { .. }) {
        phase.changed().await.unwrap();
    }
    inbox.push_notice(NOTICE.into(), true);
    gate.notify_one();

    assert_eq!(replying.await.unwrap().unwrap(), "done");
    let uploaded = history(&app).iter().any(|message| {
        message.content.iter().any(|block| match block {
            ContentBlock::Text { text } => text.contains(NOTICE) && text.contains(NOTICE_MARK),
            _ => false,
        })
    });
    assert!(uploaded, "the notice rides the tool-result upload");
    wait_state(&app, |state| state.levels.phase.is_idle()).await;
    assert!(
        !inbox.wants_wake(),
        "a notice the turn already read wakes no second turn"
    );
    Arc::into_inner(app)
        .expect("the reply task is done")
        .shutdown()
        .await;
}

const GATED_NOTICE: &str = "explore#1: done · 1 steps, 2 tool calls · 40 tokens · 1.0s";

/// A driver whose first request waits at the gate, with a waking notice
/// parked before that request is answered.
async fn gated_with_notice(
    tmp: &Path,
    responses: Vec<Response>,
) -> (App, Arc<Scheduler>, Arc<Notify>) {
    let gate = Arc::new(Notify::new());
    let mock = GatedProvider::new(Arc::clone(&gate), responses);
    let agents = AppBuilder::legacy_fixture(tmp)
        .build_agent_with_provider(Box::new(mock))
        .await
        .unwrap();
    let inbox = Arc::clone(&agents.inbox);
    let app = spawn_runtime(
        AppId::next(),
        agents,
        None,
        tmp.to_path_buf(),
        AppConfig::default(),
        None,
    );
    (app, inbox, gate)
}

async fn park_notice_while_running(app: &App, inbox: &Scheduler, gate: &Notify) {
    wait_state(app, |state| {
        matches!(state.levels.phase, AppPhase::Running { .. })
    })
    .await;
    inbox.push_notice(GATED_NOTICE.into(), true);
    gate.notify_one();
}

/// A notice that arrives during the step that answers without tools is not
/// read by that turn; a woken turn answers it.
#[tokio::test]
async fn a_notice_missed_by_a_final_answer_wakes_a_turn() {
    let tmp = tempdir::TempDir::new("app-runtime-notice-final").unwrap();
    let (app, inbox, gate) = gated_with_notice(
        tmp.path(),
        vec![text_response("first"), text_response("woken")],
    )
    .await;
    let mut sub = app.subscribe();
    let replying = {
        let app = app.clone();
        tokio::spawn(async move { app.prompt("hi").await })
    };

    park_notice_while_running(&app, &inbox, &gate).await;
    assert_eq!(replying.await.unwrap().unwrap(), "first");
    wait_woken_turn(&mut sub, app.agent_id()).await;

    assert!(has_text(&app, |text| text.contains(GATED_NOTICE)));
    assert!(has_text(&app, |text| text == "woken"));
    app.shutdown().await;
}

/// A turn that fails leaves the notices that waited through it for the next
/// turn the user starts, instead of starting one nobody asked for.
#[tokio::test]
async fn a_failed_turn_wakes_no_turn_for_its_notices() {
    let tmp = tempdir::TempDir::new("app-runtime-notice-failed").unwrap();
    let (app, inbox, gate) = gated_with_notice(tmp.path(), Vec::new()).await;
    let replying = {
        let app = app.clone();
        tokio::spawn(async move { app.prompt("hi").await })
    };

    park_notice_while_running(&app, &inbox, &gate).await;
    assert!(
        replying.await.unwrap().is_err(),
        "the provider has no reply"
    );
    wait_state(&app, |state| state.levels.phase.is_idle()).await;

    assert!(!inbox.wants_wake());
    assert!(
        matches!(inbox.take().as_slice(), [PendingInput::Notice { text }] if text == GATED_NOTICE),
        "the notice waits for the next turn"
    );
    app.shutdown().await;
}

type ChildRequest = (Vec<String>, ModelId, Option<ReasoningEffort>);

/// Answers the driver and the subagent from their own queues. A gated
/// subagent answers only once the test lets it, so the test decides when it
/// finishes relative to the driver.
struct SplitProvider {
    driver: Mutex<std::collections::VecDeque<Response>>,
    child: Mutex<std::collections::VecDeque<Response>>,
    child_gate: Option<Arc<Notify>>,
    captured: Option<mpsc::UnboundedSender<ChildRequest>>,
}

impl SplitProvider {
    fn new(driver: Vec<Response>, child: Vec<Response>, child_gate: Option<Arc<Notify>>) -> Self {
        Self {
            driver: Mutex::new(driver.into()),
            child: Mutex::new(child.into()),
            child_gate,
            captured: None,
        }
    }
}

#[async_trait]
impl Provider for SplitProvider {
    async fn complete(
        &self,
        req: &Request,
        options: &CallOptions,
    ) -> Result<Response, ProviderError> {
        let queue = if is_subagent(req) {
            if let Some(tx) = &self.captured {
                let messages = req
                    .messages
                    .iter()
                    .map(|m| m.text())
                    .filter(|text| !text.starts_with("<env>"))
                    .collect();
                tx.send((messages, options.model.clone(), options.reasoning_effort))
                    .unwrap();
            }
            if let Some(gate) = &self.child_gate {
                gate.notified().await;
            }
            &self.child
        } else {
            &self.driver
        };
        queue
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| ProviderError::Api {
                status: 500,
                body: "no more mock responses".into(),
            })
    }

    async fn stream(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
        Err(ProviderError::Api {
            status: 500,
            body: "stream disabled in mock".into(),
        })
    }

    fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        ModelInfo::non_streaming(&self.provider_name(), id)
    }

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom("split".into())
    }
}

const CHILD_REPORT: &str = "the file says hello";

fn delegate(background: bool) -> Response {
    tool_response(
        "t1",
        TaskTool::NAME,
        serde_json::json!({
            "description": "read the note",
            "prompt": "read note.txt",
            "role": "explore",
            "background": background,
        }),
    )
}

async fn spawn_split(tmp: &Path, provider: SplitProvider, config: AppConfig) -> App {
    let agents = AppBuilder::legacy_fixture(tmp)
        .build_agent_with_provider(Box::new(provider))
        .await
        .unwrap();
    spawn_runtime(AppId::next(), agents, None, tmp.to_path_buf(), config, None)
}

fn has_text(handle: &App, wanted: impl Fn(&str) -> bool) -> bool {
    history(handle).iter().any(|message| {
        message.content.iter().any(|block| match block {
            ContentBlock::Text { text } => wanted(text),
            ContentBlock::ToolResult { content, .. } => content
                .iter()
                .any(|block| matches!(block, ContentBlock::Text { text } if wanted(text))),
            _ => false,
        })
    })
}

#[tokio::test]
async fn task_model_default_keeps_the_child_model_after_a_driver_switch() {
    use serde_json::json;
    let tmp = tempfile::tempdir().unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let follow = |id: &str, model: Option<&str>| {
        let mut args = json!({"name":"explore#1", "prompt":id});
        if let Some(model) = model {
            args["model"] = model.into();
        }
        tool_response(id, "task", args)
    };
    let mut provider = SplitProvider::new(
        vec![
            tool_response(
                "start",
                "task",
                json!({
                    "role":"explore", "description":"Read a note", "prompt":"first",
                    "model":"split/child-b", "reasoning_effort":"low"
                }),
            ),
            text_response("started"),
            follow("omitted", None),
            follow("blank", Some("  ")),
            follow("bare", Some(" default ")),
            follow("invalid", Some("unknown/model")),
            follow("qualified", Some("split/default")),
            text_response("finished"),
        ],
        (0..5).map(|_| text_response("report")).collect(),
        None,
    );
    provider.captured = Some(tx);
    let app = spawn_split(tmp.path(), provider, AppConfig::default()).await;
    app.prompt("/model split/driver-a").await.unwrap();
    assert_eq!(app.state().levels.model, "split/driver-a");
    assert_eq!(app.prompt("start").await.unwrap(), "started");
    app.prompt("/model split/driver-c").await.unwrap();
    assert_eq!(app.state().levels.model, "split/driver-c");
    assert_eq!(app.prompt("follow up").await.unwrap(), "finished");
    assert!(has_text(&app, |s| s.contains("unknown model 'unknown/model'")));
    for prompt in ["first", "omitted", "blank", "bare", "qualified"] {
        let (messages, model, effort) = rx.try_recv().unwrap();
        assert_eq!(messages.last().unwrap(), prompt);
        assert_eq!(
            model.as_str(),
            if prompt == "qualified" {
                "split/default"
            } else {
                "split/child-b"
            }
        );
        assert_eq!(effort, Some(ReasoningEffort::Low));
    }
    assert!(rx.try_recv().is_err());
    app.shutdown().await;
}

#[tokio::test]
async fn subagent_follow_ups_keep_context_and_use_the_requested_model_and_effort() {
    let tmp = tempdir::TempDir::new("oven-follow-up").unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut provider = SplitProvider::new(
        vec![
            tool_response(
                "first",
                "task",
                serde_json::json!({
                    "description":"read note", "role":"explore", "prompt":"read it",
                    "model":"split/small", "reasoning_effort":"low"
                }),
            ),
            tool_response(
                "second",
                "task",
                serde_json::json!({
                    "name":"explore#1","prompt":"why?", "model":"split/large","reasoning_effort":"high"
                }),
            ),
            text_response("driver done"),
        ],
        vec![
            text_response("first report"),
            text_response("second report"),
            text_response("direct reply"),
        ],
        None,
    );
    provider.captured = Some(tx);
    let app = spawn_split(tmp.path(), provider, AppConfig::default()).await;
    assert_eq!(app.prompt("ask twice").await.unwrap(), "driver done");
    assert!(has_text(&app, |s| s.contains("second report")));
    let (messages, model, effort) = rx.try_recv().unwrap();
    assert_eq!(messages, ["read it"]);
    assert_eq!(model.as_str(), "split/small");
    assert_eq!(effort, Some(ReasoningEffort::Low));
    let (messages, model, effort) = rx.try_recv().unwrap();
    assert_eq!(messages, ["read it", "first report", "why?"]);
    assert_eq!(model.as_str(), "split/large");
    assert_eq!(effort, Some(ReasoningEffort::High));
    let id = app.subagents()[0].id;
    let before = history(&app);
    app.follow_up_subagent(id, "direct question".into(), false)
        .await
        .unwrap();
    wait_state(&app, |s| {
        s.levels.subagents[0].dialog.exchanges.len() == 3
            && !s.levels.subagents[0].status.is_active()
    })
    .await;
    let (messages, model, effort) = rx.try_recv().unwrap();
    assert_eq!(
        messages,
        [
            "read it",
            "first report",
            "why?",
            "second report",
            "direct question"
        ]
    );
    assert_eq!(model.as_str(), "split/large");
    assert_eq!(effort, Some(ReasoningEffort::High));
    let agents = app.subagents();
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0].id, id);
    assert_eq!(agents[0].steps, 1);
    let last = agents[0].dialog.exchanges.last().unwrap();
    assert!(last.from_user);
    assert_eq!(&*last.answer, "direct reply");
    let after = history(&app);
    assert_eq!(after.len(), before.len());
    assert!(after.iter().zip(&before).all(|(a, b)| Arc::ptr_eq(a, b)));
    app.shutdown().await;
}

#[tokio::test]
async fn subagent_driver_can_redirect_and_stop_a_background_turn() {
    let tmp = tempdir::TempDir::new("oven-interrupt").unwrap();
    let gate = Arc::new(Notify::new());
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut provider = SplitProvider::new(
        vec![
            delegate(true),
            text_response("started"),
            tool_response(
                "redirect",
                "task",
                serde_json::json!({"name":"explore#1","interrupt":true,"prompt":"new task","background":true}),
            ),
            text_response("redirected"),
            tool_response(
                "stop",
                "task",
                serde_json::json!({"name":"explore#1","interrupt":true,"model":" default "}),
            ),
            text_response("stopped"),
        ],
        vec![],
        Some(gate),
    );
    provider.captured = Some(tx);
    let app = spawn_split(tmp.path(), provider, AppConfig::default()).await;
    assert_eq!(app.prompt("start").await.unwrap(), "started");
    let first = tokio::time::timeout(settle_timeout(), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.0, ["read note.txt"]);
    let id = app.subagents()[0].id;
    app.apply(Command::FollowUpSubagent {
        id,
        prompt: "obsolete".into(),
        interrupt: false,
    })
    .await
    .unwrap();
    assert_eq!(app.subagents()[0].dialog.queued, 1);
    assert_eq!(app.prompt("redirect").await.unwrap(), "redirected");
    let second = tokio::time::timeout(settle_timeout(), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second.0, ["read note.txt", "new task"]);
    assert_eq!(app.prompt("stop").await.unwrap(), "stopped");
    wait_state(&app, |s| {
        s.levels.subagents[0].status == NodeStatus::Cancelled
    })
    .await;
    let nodes = app.subagents();
    assert_eq!(nodes[0].id, id);
    assert_eq!(nodes[0].dialog.queued, 0);
    assert_eq!(nodes[0].dialog.exchanges.len(), 2);
    assert!(has_text(&app, |s| s.contains("Stopping explore#1")));
    app.shutdown().await;
}

#[tokio::test]
async fn subagent_user_question_queues_behind_foreground_work_and_obeys_mode() {
    let tmp = tempdir::TempDir::new("oven-queued-follow-up").unwrap();
    let gate = Arc::new(Notify::new());
    let provider = SplitProvider::new(
        vec![
            tool_response(
                "go",
                "task",
                serde_json::json!({"description":"review","prompt":"go","role":"general"}),
            ),
            text_response("driver done"),
        ],
        vec![text_response("initial"), text_response("next")],
        Some(gate.clone()),
    );
    let app = spawn_split(tmp.path(), provider, AppConfig::default()).await;
    let driver = {
        let app = app.clone();
        tokio::spawn(async move { app.prompt("go").await })
    };
    wait_for_active_subagent(&app).await;
    let id = app.subagents()[0].id;
    let command = Command::FollowUpSubagent {
        id,
        prompt: "more".into(),
        interrupt: false,
    };
    app.set_mode(AgentMode::Plan).await.unwrap();
    assert!(app.apply(command.clone()).await.is_err());
    app.set_mode(AgentMode::Agent).await.unwrap();
    assert!(app.apply(command.clone()).await.is_err());
    app.submit(app.classify("/plan off")).await.unwrap();
    app.apply(command).await.unwrap();
    assert_eq!(app.subagents()[0].dialog.queued, 1);
    gate.notify_one();
    assert_eq!(driver.await.unwrap().unwrap(), "driver done");
    gate.notify_one();
    wait_state(&app, |s| {
        s.levels.subagents[0].status == NodeStatus::Completed
    })
    .await;
    let nodes = app.subagents();
    assert_eq!(&*nodes[0].dialog.exchanges[1].answer, "next");
    assert!(has_text(&app, |s| s.contains("initial")));
    assert!(!has_text(&app, |s| s.contains("next")));
    app.shutdown().await;
}

/// Waits for the driver to finish a turn that opened with a notice.
async fn wait_woken_turn(sub: &mut mpsc::UnboundedReceiver<Arc<AppEvent>>, main: AgentId) {
    tokio::time::timeout(settle_timeout(), async {
        let mut woken = false;
        loop {
            let ev = sub.recv().await.expect("the runtime went away");
            let AppEventKind::Agent(env) = &ev.kind else {
                continue;
            };
            if env.agent_id != main {
                continue;
            }
            match env.event {
                AgentEvent::Turn(TurnEvent::NoticeAppended { .. }) => woken = true,
                AgentEvent::Turn(TurnEvent::Completed { .. }) if woken => return,
                _ => {}
            }
        }
    })
    .await
    .expect("timed out waiting for the driver to be woken");
}

/// A background subagent that finishes while nobody is talking to the
/// driver starts a turn of its own, which answers its report.
#[tokio::test]
async fn a_background_subagent_wakes_the_idle_driver() {
    let tmp = tempdir::TempDir::new("app-runtime-background-wake").unwrap();
    let gate = Arc::new(Notify::new());
    let provider = SplitProvider::new(
        vec![
            delegate(true),
            text_response("delegated"),
            text_response("it says hello"),
        ],
        vec![text_response(CHILD_REPORT)],
        Some(Arc::clone(&gate)),
    );
    let handle = spawn_split(tmp.path(), provider, AppConfig::default()).await;
    let mut sub = handle.subscribe();

    assert_eq!(handle.prompt("delegate it").await.unwrap(), "delegated");
    gate.notify_one();
    wait_woken_turn(&mut sub, handle.agent_id()).await;

    assert!(
        has_text(&handle, |text| text.contains(NOTICE_MARK)
            && text.contains(CHILD_REPORT)),
        "the notice carries the report"
    );
    assert!(has_text(&handle, |text| text == "it says hello"));
    handle.shutdown().await;
}

/// With waking off, the notice a background subagent leaves waits in the
/// inbox until a later turn uploads it.
#[tokio::test]
async fn a_background_subagent_notice_waits_for_a_later_turn_when_waking_is_off() {
    let tmp = tempdir::TempDir::new("app-runtime-background-notice").unwrap();
    std::fs::write(tmp.path().join("note.txt"), "hello").unwrap();
    let provider = SplitProvider::new(
        vec![
            delegate(true),
            text_response("delegated"),
            tool_response("f1", "file_read", serde_json::json!({"path": "note.txt"})),
            text_response("noted"),
        ],
        vec![text_response(CHILD_REPORT)],
        None,
    );
    let mut config = AppConfig::default();
    config.subagents.wake_on_finish = false;
    let handle = spawn_split(tmp.path(), provider, config).await;

    assert_eq!(handle.prompt("delegate it").await.unwrap(), "delegated");
    wait_state(&handle, |state| {
        !state.levels.subagents.is_empty()
            && state
                .levels
                .subagents
                .iter()
                .all(|node| !node.status.is_active())
    })
    .await;

    assert_eq!(handle.prompt("what did it find?").await.unwrap(), "noted");
    assert!(
        has_text(&handle, |text| text.contains(NOTICE_MARK)
            && text.contains("explore#1")
            && text.contains("done")),
        "a notice that outlived its turn still reaches the driver"
    );
    handle.shutdown().await;
}

/// The user writing to a driver that waits on a subagent frees the driver:
/// it answers them while the subagent works on in the background, and is
/// woken with the report once the subagent finishes.
#[tokio::test]
async fn the_user_writing_frees_a_driver_waiting_on_a_subagent() {
    const FOLLOW_UP: &str = "also check the docs";
    let tmp = tempdir::TempDir::new("app-runtime-detach").unwrap();
    let gate = Arc::new(Notify::new());
    let provider = SplitProvider::new(
        vec![
            delegate(false),
            text_response("on it"),
            text_response("it says hello"),
        ],
        vec![text_response(CHILD_REPORT)],
        Some(Arc::clone(&gate)),
    );
    let handle = spawn_split(tmp.path(), provider, AppConfig::default()).await;
    let mut sub = handle.subscribe();
    let replying = {
        let handle = handle.clone();
        tokio::spawn(async move { handle.prompt("delegate it").await })
    };

    wait_for_active_subagent(&handle).await;
    assert!(matches!(
        handle
            .apply(Command::Schedule {
                input: handle.classify(FOLLOW_UP),
                delivery: oven_proto::Delivery::CurrentTurn
            })
            .await
            .unwrap(),
        CommandResult::Accepted(_)
    ));
    assert_eq!(replying.await.unwrap().unwrap(), "on it");
    assert!(
        handle
            .subagents()
            .iter()
            .all(|node| node.status.is_active() && node.background),
        "the subagent works on in the background"
    );
    assert!(has_text(&handle, |text| text.contains(MOVED_TO_BACKGROUND)));
    assert!(has_text(&handle, |text| text == FOLLOW_UP));

    gate.notify_one();
    wait_woken_turn(&mut sub, handle.agent_id()).await;
    assert!(has_text(&handle, |text| text.contains(NOTICE_MARK)
        && text.contains(CHILD_REPORT)));
    assert!(has_text(&handle, |text| text == "it says hello"));
    handle.shutdown().await;
}

/// A subagent's usage is its own: the driver's context readout must not move
/// when a subagent finishes.
#[tokio::test]
async fn a_subagent_usage_does_not_become_the_drivers_context() {
    let tmp = tempdir::TempDir::new("app-runtime-subagent-usage").unwrap();
    std::fs::write(tmp.path().join("note.txt"), "hello").unwrap();
    let mock = MockProvider::new(vec![
        tool_response(
            "c1",
            "task",
            serde_json::json!({
                "description": "read note.txt",
                "prompt": "read note.txt",
                "role": "explore",
            }),
        ),
        text_response_using("report", CHILD_USAGE),
        text_response("done"),
    ]);
    let app = AppBuilder::new(tmp.path());
    let agents = app.build_agent_with_provider(Box::new(mock)).await.unwrap();
    let handle = spawn_runtime(
        AppId::next(),
        agents,
        None,
        tmp.path().to_path_buf(),
        AppConfig::default(),
        None,
    );

    assert_eq!(handle.prompt("delegate it").await.unwrap(), "done");

    let state = handle.state();
    assert_eq!(
        state.levels.last_turn_usage.input_tokens, 10,
        "published usage is the driver's last response"
    );
    assert_eq!(
        state.levels.subagents[0].usage, CHILD_USAGE,
        "the subagent keeps its own"
    );
    handle.shutdown().await;
}

/// A subagent runs with its own system prompt, which is what tells its
/// requests apart from the driver's.
fn is_subagent(req: &Request) -> bool {
    req.system
        .as_deref()
        .is_some_and(|system| system.contains("You are a subagent"))
}

/// A view command has to work while the turn that spawned the subagent is
/// still running: deferring `/agents` until the reply lands would mean you can
/// never watch a subagent work. Commands that need the driver still wait.
#[tokio::test]
async fn agents_applies_mid_turn_while_clear_waits() {
    let tmp = tempdir::TempDir::new("app-runtime-agents-mid-turn").unwrap();
    std::fs::write(tmp.path().join("note.txt"), "hello").unwrap();
    let mock = SubagentProvider::slow(
        vec![tool_response(
            "c1",
            "task",
            serde_json::json!({
                "description": "read note.txt",
                "prompt": "read note.txt",
                "role": "explore",
            }),
        )],
        Duration::from_secs(30),
    );
    let app = AppBuilder::new(tmp.path());
    let agents = app.build_agent_with_provider(Box::new(mock)).await.unwrap();
    let handle = spawn_runtime(
        AppId::next(),
        agents,
        None,
        tmp.path().to_path_buf(),
        AppConfig::default(),
        None,
    );
    let mut rx = handle.subscribe();
    handle.submit(handle.classify("delegate it")).await.unwrap();

    wait_for_active_subagent(&handle).await;
    assert!(
        handle.state().levels.phase.is_active(),
        "the turn is still running"
    );
    handle.submit(handle.classify("/agents")).await.unwrap();
    handle.submit(handle.classify("/clear")).await.unwrap();

    let mut listed = false;
    let mut cleared_queued = false;
    while let Some(ev) = rx.recv().await {
        match &ev.kind {
            AppEventKind::Notification { text } if text.contains("queued:") => {
                assert!(
                    text.contains("/clear"),
                    "only the command that needs the driver may wait: {text}"
                );
                cleared_queued = true;
            }
            AppEventKind::Notification { text } if text.contains("explore#1") => {
                listed = true;
            }
            _ => {}
        }
        if listed && cleared_queued {
            break;
        }
    }
    assert!(listed, "the listing arrived while the turn ran");
    assert!(cleared_queued, "the history-clearing command waited");
    handle.shutdown().await;
}

/// The text of the last thing the user said, which is what tells one turn of
/// a scripted conversation from the next.
fn user_prompt(req: &Request) -> String {
    req.messages
        .iter()
        .rev()
        .find(|message| message.role == Role::User)
        .map(|message| {
            message
                .content
                .iter()
                .filter_map(|block| match block {
                    ContentBlock::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<String>()
        })
        .unwrap_or_default()
}

fn already_ran_a_tool(req: &Request) -> bool {
    req.messages.iter().any(|message| {
        message
            .content
            .iter()
            .any(|block| matches!(block, ContentBlock::ToolResult { .. }))
    })
}

/// A first turn that delegates to a subagent the test releases by hand, and a
/// second that never finishes — enough to hold a message in the queue for as
/// long as the assertion needs.
struct UnsentProvider {
    release: Arc<tokio::sync::Notify>,
}

impl UnsentProvider {
    fn new() -> (Self, Arc<tokio::sync::Notify>) {
        let release = Arc::new(tokio::sync::Notify::new());
        (
            Self {
                release: Arc::clone(&release),
            },
            release,
        )
    }
}

#[async_trait]
impl Provider for UnsentProvider {
    async fn complete(
        &self,
        req: &Request,
        _options: &CallOptions,
    ) -> Result<Response, ProviderError> {
        if is_subagent(req) {
            self.release.notified().await;
            return Ok(text_response("the subagent's report"));
        }
        if user_prompt(req).contains("two") {
            std::future::pending::<()>().await;
        }
        if already_ran_a_tool(req) {
            return Ok(text_response("the first turn is done"));
        }
        Ok(tool_response(
            "c1",
            "task",
            serde_json::json!({
                "description": "read note.txt",
                "prompt": "read note.txt",
                "role": "explore",
            }),
        ))
    }

    async fn stream(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
        Err(ProviderError::Api {
            status: 500,
            body: "stream disabled in mock".into(),
        })
    }

    fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        ModelInfo::non_streaming(&self.provider_name(), id)
    }

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom("unsent".into())
    }
}

/// A message handed over while a turn runs never gets its turn if the app
/// quits first, so the runtime counts it and hands the number back.
#[tokio::test]
async fn shutdown_reports_prompts_that_never_ran() {
    let tmp = tempdir::TempDir::new("app-runtime-unsent").unwrap();
    std::fs::write(tmp.path().join("note.txt"), "hello").unwrap();
    let (mock, release) = UnsentProvider::new();
    let app = AppBuilder::new(tmp.path());
    let agents = app.build_agent_with_provider(Box::new(mock)).await.unwrap();
    let handle = spawn_runtime(
        AppId::next(),
        agents,
        None,
        tmp.path().to_path_buf(),
        AppConfig::default(),
        None,
    );
    let main = handle.agent_id();
    let mut rx = handle.subscribe();
    handle.submit(handle.classify("one")).await.unwrap();

    // Both arrive while the first turn is still waiting on its subagent, so
    // neither can start a turn yet.
    wait_for_active_subagent(&handle).await;
    handle.submit(handle.classify("two")).await.unwrap();
    handle.submit(handle.classify("three")).await.unwrap();

    // Let the subagent go: the runtime takes the first of the two messages
    // and starts a turn for it, which stays open. The second waits behind it.
    release.notify_one();
    let mut started = 0;
    while let Some(ev) = rx.recv().await {
        started += usize::from(turn_started(&ev, main));
        if started == 2 {
            break;
        }
    }

    assert_eq!(
        handle.shutdown().await,
        1,
        "only the message still waiting went unsent"
    );
}

/// Cancelling a turn cancels the subagent it spawned, rather than leaving it
/// running behind an abandoned tool call.
#[tokio::test]
async fn cancelling_a_turn_cancels_its_subagent() {
    let tmp = tempdir::TempDir::new("app-runtime-subagent-cancel").unwrap();
    std::fs::write(tmp.path().join("note.txt"), "hello").unwrap();
    let mock = SubagentProvider::slow(
        vec![tool_response(
            "c1",
            "task",
            serde_json::json!({
                "description": "read note.txt",
                "prompt": "read note.txt",
                "role": "explore",
            }),
        )],
        Duration::from_secs(30),
    );
    let app = AppBuilder::new(tmp.path());
    let agents = app.build_agent_with_provider(Box::new(mock)).await.unwrap();
    let handle = spawn_runtime(
        AppId::next(),
        agents,
        None,
        tmp.path().to_path_buf(),
        AppConfig::default(),
        None,
    );
    handle.submit(handle.classify("delegate it")).await.unwrap();

    wait_for_active_subagent(&handle).await;
    let turn_id = handle
        .state()
        .levels
        .phase
        .turn_id()
        .expect("turn is running");
    handle.cancel(turn_id);
    wait_state(&handle, |state| state.levels.phase.is_idle()).await;

    let subagents = handle.subagents();
    assert!(
        matches!(subagents[0].status, NodeStatus::Cancelled),
        "{subagents:?}"
    );
    handle.shutdown().await;
}

async fn memory_store(workspace: &Path, user: &Path) -> Arc<oven_mem::MemoryStore> {
    Arc::new(
        oven_mem::MemoryStore::load(oven_mem::MemoryRoots {
            workspace: workspace.to_path_buf(),
            user: Some(user.to_path_buf()),
        })
        .await,
    )
}

fn write_memory_file(dir: &Path, id: &str, kind: &str, description: &str, body: &str, secs: u64) {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join(format!("{id}.md"));
    std::fs::write(
        &path,
        format!("---\nkind: {kind}\ndescription: {description}\nsource: session-1\n---\n\n{body}"),
    )
    .unwrap();
    // SetFileTime needs FILE_WRITE_ATTRIBUTES; a read-only handle is denied on Windows.
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs))
        .unwrap();
}

async fn spawn_memory_app(tmp: &tempdir::TempDir, store: Arc<oven_mem::MemoryStore>) -> App {
    let mut app = AppBuilder::legacy_fixture(tmp.path());
    app.set_memory(store);
    spawn_app(&app, Box::new(MockProvider::new(vec![]))).await
}

#[tokio::test]
async fn slash_memory_lists_shows_and_removes() {
    let tmp = tempdir::TempDir::new("app-runtime-memory").unwrap();
    let workspace = tmp.path().join("workspace");
    let user = tmp.path().join("user");
    let empty = spawn_memory_app(&tmp, memory_store(&workspace, &user).await).await;
    assert_eq!(empty.prompt("/memory").await.unwrap(), NO_MEMORIES);
    empty.shutdown().await;

    write_memory_file(&workspace, "older", "fact", "old fact", "old body\n", 10);
    write_memory_file(&user, "newer", "preference", "new pref", "new body\n", 20);
    let handle = spawn_memory_app(&tmp, memory_store(&workspace, &user).await).await;
    assert_eq!(
        handle.prompt("/memory").await.unwrap(),
        "workspace:\n- older (fact) old fact\n\nuser:\n- newer (preference) new pref\n\ncatalog: 2 of 2 memories in the model's catalog"
    );
    assert_eq!(
        handle.prompt("/memory show workspace/older").await.unwrap(),
        format!(
            "{KIND_LABEL}: fact\n{DESCRIPTION_LABEL}: old fact\n{SOURCE_LABEL}: session-1\n\nold body\n",
        )
    );
    assert_eq!(
        handle.prompt("/memory rm user/newer").await.unwrap(),
        format!("{REMOVED_MEMORY}: user/newer")
    );
    assert!(!user.join("newer.md").exists());
    assert_eq!(
        handle.prompt("/memory").await.unwrap(),
        "workspace:\n- older (fact) old fact\n\ncatalog: 2 of 2 memories in the model's catalog at startup, with subsequent changes sent separately"
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn slash_memory_ambiguous_bare_id_and_unknown_rm_are_replies() {
    let tmp = tempdir::TempDir::new("app-runtime-memory-ref").unwrap();
    let workspace = tmp.path().join("workspace");
    let user = tmp.path().join("user");
    write_memory_file(&workspace, "shared", "fact", "from workspace", "ws\n", 1);
    write_memory_file(&user, "shared", "fact", "from user", "user\n", 2);
    let handle = spawn_memory_app(&tmp, memory_store(&workspace, &user).await).await;
    assert_eq!(
        handle.prompt("/memory show shared").await.unwrap(),
        format!(
            "{AMBIGUOUS_MEMORY}: {}/shared or {}/shared",
            oven_mem::MemoryScope::Workspace,
            oven_mem::MemoryScope::User
        )
    );
    let missing = handle.prompt("/memory rm missing").await.unwrap();
    assert_eq!(missing, format!("{NOT_FOUND}: missing"));
    assert!(user.join("shared.md").is_file());
    handle.shutdown().await;
}

#[tokio::test]
async fn slash_memory_disabled_replies() {
    let tmp = tempdir::TempDir::new("app-runtime-memory-off").unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let handle = spawn_app(&app, Box::new(MockProvider::new(vec![]))).await;
    assert_eq!(handle.prompt("/memory").await.unwrap(), MEMORY_DISABLED);
    handle.shutdown().await;
}

#[tokio::test]
async fn memory_source_follows_the_session_after_clear() {
    let tmp = tempdir::TempDir::new("app-runtime-memory-source").unwrap();
    let sessions = tmp.path().join("sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    let workspace = tmp.path().join(".oven").join("memory");
    let mut app = AppBuilder::legacy_fixture(tmp.path());
    app.set_memory(memory_store(&workspace, &tmp.path().join("unused-user")).await);
    let write = |id: &str| {
        tool_response(
            "c1",
            "memory_write",
            serde_json::json!({
                "scope": "workspace",
                "id": id,
                "kind": "fact",
                "description": id,
                "body": "body\n",
            }),
        )
    };
    let session = Session::open(&sessions, "session-one").await.unwrap();
    let handle = spawn_app_session(
        &app,
        Box::new(MockProvider::new(vec![
            write("first-fact"),
            text_response("saved"),
            write("second-fact"),
            text_response("saved again"),
        ])),
        session,
    )
    .await;
    assert_eq!(handle.prompt("remember one").await.unwrap(), "saved");
    handle.prompt("/clear").await.unwrap();
    assert_eq!(handle.prompt("remember two").await.unwrap(), "saved again");
    let new_id = handle
        .session_id()
        .expect("the second write's session has content");
    assert_ne!(new_id, "session-one");

    let store = memory_store(&workspace, &tmp.path().join("unused-user")).await;
    let first = store
        .read(
            oven_mem::MemoryScope::Workspace,
            &oven_mem::MemoryId::new("first-fact").unwrap(),
        )
        .await
        .unwrap();
    let second = store
        .read(
            oven_mem::MemoryScope::Workspace,
            &oven_mem::MemoryId::new("second-fact").unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(first.source.as_deref(), Some("session-one"));
    assert_eq!(second.source.as_deref(), Some(new_id.as_str()));
    handle.shutdown().await;
}

const CANCEL_PARTIAL: &str = "half-written reply";
const KEPT_USAGE_INPUT: u32 = 21;
const DROPPED_USAGE_INPUT: u32 = 99;

fn tokens(input: u32) -> Usage {
    Usage {
        input_tokens: input,
        output_tokens: 4,
        cache_read_tokens: None,
        reasoning_tokens: 0,
    }
}

fn replay_shape<M: Borrow<Message>>(messages: &[M]) -> Vec<(Role, String)> {
    messages
        .iter()
        .map(Borrow::borrow)
        .map(|message| {
            let body = message
                .content
                .iter()
                .map(|block| match block {
                    ContentBlock::Text { text } => text.clone(),
                    ContentBlock::ToolUse(call) => {
                        format!("use {} {}", call.name(), call.id())
                    }
                    ContentBlock::ToolResult { tool_use_id, .. } => {
                        format!("result {tool_use_id}")
                    }
                    ContentBlock::Thinking { thinking } => format!("think {thinking}"),
                    _ => String::new(),
                })
                .collect::<Vec<_>>()
                .join(" ");
            (message.role, body)
        })
        .collect()
}

fn assert_replayable<M: Borrow<Message>>(messages: &[M]) {
    let mut pending = Vec::new();
    for message in messages.iter().map(Borrow::borrow) {
        match message.role {
            Role::Assistant => {
                assert!(
                    pending.is_empty(),
                    "tool call {pending:?} has no result before the next assistant message"
                );
                pending = message
                    .content
                    .iter()
                    .filter_map(|block| match block {
                        ContentBlock::ToolUse(call) => Some(call.id().to_string()),
                        _ => None,
                    })
                    .collect();
            }
            Role::Tool => {
                let id = message
                    .content
                    .iter()
                    .find_map(|block| match block {
                        ContentBlock::ToolResult { tool_use_id, .. } => Some(tool_use_id.as_str()),
                        _ => None,
                    })
                    .expect("tool message carries a result");
                assert_eq!(
                    pending.first().map(String::as_str),
                    Some(id),
                    "tool result {id} does not match the open call {pending:?}"
                );
                pending.remove(0);
            }
            Role::User | Role::System => assert!(
                pending.is_empty(),
                "tool call {pending:?} has no result before the next user message"
            ),
        }
    }
    assert!(
        pending.is_empty(),
        "tool call {pending:?} has no result at the end of the transcript"
    );
}

async fn wait_cancelled(sub: &mut mpsc::UnboundedReceiver<Arc<AppEvent>>, handle: &App) {
    tokio::time::timeout(settle_timeout(), async {
        loop {
            match sub.recv().await {
                Some(ev) if is_turn_cancelled(&ev) => return,
                Some(_) => {}
                None => panic!("channel closed before cancel"),
            }
        }
    })
    .await
    .expect("timeout waiting for cancel");
    wait_state(handle, |state| state.levels.phase.is_idle()).await;
}

async fn session_records(dir: &Path, id: &str) -> Vec<Record> {
    Session::open(dir, id)
        .await
        .unwrap()
        .load_records()
        .await
        .unwrap()
}

fn saved_messages(records: &[Record]) -> Vec<Message> {
    records
        .iter()
        .filter_map(|record| match record {
            Record::Message { message, .. } => Some(message.clone()),
            _ => None,
        })
        .collect()
}

fn saved_usage_inputs(records: &[Record]) -> Vec<u32> {
    records
        .iter()
        .filter_map(|record| match record {
            Record::TokenUsage { usage, .. } => Some(usage.input_tokens),
            _ => None,
        })
        .collect()
}

fn assert_session_meta(records: &[Record], root: &Path) {
    match records.first() {
        Some(Record::SessionMeta(meta)) => {
            assert_eq!(meta.root, canonical_root(root));
            assert!(meta.created_at > 0);
            assert_eq!(meta.format_version, SESSION_FORMAT_VERSION);
            assert_eq!(
                meta.working_dir.as_deref(),
                Some(canonical_root(root).as_str())
            );
        }
        other => panic!("expected session meta, got {other:?}"),
    }
}

/// Events of one provider round. `hang` waits forever after `events`, and
/// signals `started` once the caller has already consumed those events.
struct RoundStream {
    events: std::collections::VecDeque<Result<StreamEvent, ProviderError>>,
    started: Option<oneshot::Sender<()>>,
    hang: bool,
}

impl Stream for RoundStream {
    type Item = Result<StreamEvent, ProviderError>;

    fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if let Some(event) = this.events.pop_front() {
            return Poll::Ready(Some(event));
        }
        if this.hang {
            if let Some(started) = this.started.take() {
                let _ = started.send(());
            }
            return Poll::Pending;
        }
        Poll::Ready(None)
    }
}

struct RoundProvider {
    rounds: Mutex<std::collections::VecDeque<RoundStream>>,
}

#[async_trait]
impl Provider for RoundProvider {
    async fn complete(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> Result<Response, ProviderError> {
        Err(ProviderError::Api {
            status: 500,
            body: "complete disabled".into(),
        })
    }

    async fn stream(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
        let round = self
            .rounds
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| ProviderError::Api {
                status: 500,
                body: "no more rounds".into(),
            })?;
        Ok(Box::pin(round))
    }

    fn resolve_model(&self, _id: &ModelId) -> Option<&ModelInfo> {
        None
    }

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom("rounds".into())
    }
}

fn text_events(text: &str, usage: Option<Usage>) -> Vec<Result<StreamEvent, ProviderError>> {
    let mut events = vec![
        Ok(StreamEvent::MessageStart {
            id: "resp".into(),
            model: "mock".into(),
        }),
        Ok(StreamEvent::ContentBlockStart {
            index: 0,
            block: ContentBlock::text(""),
        }),
        Ok(StreamEvent::ContentBlockDelta {
            index: 0,
            delta: Delta::TextDelta { text: text.into() },
        }),
    ];
    if let Some(usage) = usage {
        events.push(Ok(StreamEvent::ContentBlockStop { index: 0 }));
        events.push(Ok(StreamEvent::MessageDelta {
            stop_reason: Some(StopReason::EndTurn),
            usage: Some(usage),
        }));
        events.push(Ok(StreamEvent::MessageStop));
    }
    events
}

fn hang_round(text: &str, started: oneshot::Sender<()>) -> RoundStream {
    RoundStream {
        events: text_events(text, None).into(),
        started: Some(started),
        hang: true,
    }
}

fn finish_round(text: &str, usage: Usage) -> RoundStream {
    RoundStream {
        events: text_events(text, Some(usage)).into(),
        started: None,
        hang: false,
    }
}

async fn steer_chat(handle: &App, turn_id: TurnId, text: &str) -> InputId {
    let CommandResult::Accepted(id) = handle
        .apply(Command::Schedule {
            input: handle.classify(text),
            delivery: Delivery::NextTurn,
        })
        .await
        .unwrap()
    else {
        panic!("expected queued chat")
    };
    assert_eq!(
        handle
            .apply(Command::DeliverNow { id, turn_id })
            .await
            .unwrap(),
        CommandResult::Applied
    );
    id
}

#[tokio::test]
async fn deliver_now_redirects_a_stalled_stream_and_persists_the_visible_prefix() {
    const SESSION: &str = "send-now";
    const PROMPT: &str = "design a server";
    const PARTIAL: &str = "I would use Python…";
    const CHANGE: &str = "改用 Rust";
    const ANSWER: &str = "Using Rust instead";
    let (tx, rx) = oneshot::channel();
    let mut stalled = hang_round(PARTIAL, tx);
    stalled.events.push_back(Ok(StreamEvent::ContentBlockDelta {
        index: 0,
        delta: Delta::TextDelta {
            text: "<tool_call>hidden".into(),
        },
    }));
    let provider = RoundProvider {
        rounds: Mutex::new([stalled, finish_round(ANSWER, tokens(42))].into()),
    };
    let tmp = tempdir::TempDir::new("app-send-now").unwrap();
    let app = AppBuilder::new(tmp.path());
    let session = Session::open(tmp.path(), SESSION).await.unwrap();
    let handle = spawn_app_session(&app, Box::new(provider), session).await;
    let mut sub = handle.subscribe();
    handle.submit(handle.classify(PROMPT)).await.unwrap();
    let turn_id = wait_turn_id(&mut sub).await;
    tokio::time::timeout(settle_timeout(), rx)
        .await
        .unwrap()
        .unwrap();
    let id = steer_chat(&handle, turn_id, CHANGE).await;
    // No token, EOF or tool result can ever arrive from the old request.
    let mut appended = Vec::new();
    tokio::time::timeout(settle_timeout(), async {
        while let Some(event) = sub.recv().await {
            let AppEventKind::Agent(env) = &event.kind else {
                continue;
            };
            assert_eq!(env.turn_id, turn_id);
            match &env.event {
                AgentEvent::Turn(TurnEvent::UserAppended { id, text }) => {
                    appended.push((*id, text.clone()))
                }
                AgentEvent::Turn(TurnEvent::Completed { .. }) => return,
                AgentEvent::Turn(TurnEvent::Failed { .. } | TurnEvent::Cancelled { .. }) => {
                    panic!("steering ended the turn")
                }
                _ => {}
            }
        }
        panic!("stream closed before completion");
    })
    .await
    .expect("send now waited on a stalled stream");
    assert_eq!(appended, [(Some(id), CHANGE.into())]);
    handle.wait_until_idle().await;
    assert!(handle.state().queued_inputs.is_empty());
    assert_eq!(handle.last_turn_usage(), tokens(42));
    let expected = [
        (Role::User, PROMPT.to_owned()),
        (Role::Assistant, PARTIAL.to_owned()),
        (Role::User, CHANGE.to_owned()),
        (Role::Assistant, ANSWER.to_owned()),
    ];
    assert_eq!(replay_shape(&history(&handle)), expected);
    handle.shutdown().await;
    let records = session_records(tmp.path(), SESSION).await;
    assert_eq!(replay_shape(&saved_messages(&records)), expected);
}

#[tokio::test]
async fn deliver_now_can_interrupt_a_buffered_burst() {
    // A proxy can deliver many events in one read, with no socket wait in between.
    const COUNT: usize = 4096;
    let mut burst = finish_round("x", tokens(1));
    let delta = burst.events[2].as_ref().unwrap().clone();
    for _ in 1..COUNT {
        burst.events.insert(2, Ok(delta.clone()));
    }
    let provider = RoundProvider {
        rounds: Mutex::new([burst, finish_round("updated", tokens(2))].into()),
    };
    let tmp = tempdir::TempDir::new("app-send-now-burst").unwrap();
    let handle = spawn_app(&AppBuilder::new(tmp.path()), Box::new(provider)).await;
    let mut sub = handle.subscribe();
    handle.submit(handle.classify("original")).await.unwrap();
    let turn_id = tokio::time::timeout(settle_timeout(), async {
        loop {
            let event = sub.recv().await.unwrap();
            if let AppEventKind::Agent(env) = &event.kind
                && matches!(env.event, AgentEvent::Stream(_))
            {
                return env.turn_id;
            }
        }
    })
    .await
    .unwrap();
    steer_chat(&handle, turn_id, "change").await;
    handle.wait_until_idle().await;
    let messages = replay_shape(&history(&handle));
    assert_eq!(messages.len(), 4);
    assert!((1..COUNT).contains(&messages[1].1.len()));
    assert_eq!(messages[2], (Role::User, "change".into()));
    assert_eq!(messages[3], (Role::Assistant, "updated".into()));
    handle.shutdown().await;
}

#[tokio::test]
async fn deliver_now_keeps_the_follow_up_if_the_next_request_fails() {
    const SESSION: &str = "steered-error";
    let (tx, rx) = oneshot::channel();
    let provider = RoundProvider {
        rounds: Mutex::new([hang_round("partial", tx), finish_round("", tokens(2))].into()),
    };
    let tmp = tempdir::TempDir::new("app-send-now-error").unwrap();
    let app = AppBuilder::new(tmp.path());
    let session = Session::open(tmp.path(), SESSION).await.unwrap();
    let handle = spawn_app_session(&app, Box::new(provider), session).await;
    let mut sub = handle.subscribe();
    handle.submit(handle.classify("original")).await.unwrap();
    let turn_id = wait_turn_id(&mut sub).await;
    tokio::time::timeout(settle_timeout(), rx)
        .await
        .unwrap()
        .unwrap();
    steer_chat(&handle, turn_id, "change").await;
    wait_state(&handle, |s| s.levels.phase.is_idle()).await;
    handle.shutdown().await;
    let (resumed, _) = resume_view(&app, tmp.path(), SESSION).await;
    assert_eq!(
        resumed,
        [
            (Role::User, "original".into()),
            (Role::Assistant, "partial".into()),
            (Role::User, "change".into()),
        ]
    );
}

#[tokio::test]
async fn deliver_now_can_replace_a_request_before_its_first_token() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (mut release, blocked) = oneshot::channel();
    let provider = SteerCapture {
        seen: seen.clone(),
        release: Mutex::new(Some(blocked)),
        responses: Mutex::new([text_response("done")].into()),
    };
    let tmp = tempdir::TempDir::new("app-send-now-first-token").unwrap();
    let app = AppBuilder::new(tmp.path());
    let handle = spawn_app(&app, Box::new(provider)).await;
    let mut sub = handle.subscribe();
    handle.submit(handle.classify("original")).await.unwrap();
    let turn_id = wait_turn_id(&mut sub).await;
    tokio::time::timeout(settle_timeout(), async {
        while seen.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    steer_chat(&handle, turn_id, "change").await;
    tokio::time::timeout(settle_timeout(), release.closed())
        .await
        .expect("old request still alive");
    wait_state(&handle, |s| s.levels.phase.is_idle()).await;
    let requests = seen.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    let messages = replay_shape(&requests[1].messages);
    assert!(
        messages.ends_with(&[
            (Role::User, "original".into()),
            (Role::User, "change".into())
        ]),
        "{messages:?}"
    );
    handle.shutdown().await;
}

struct HoldTool {
    entered: Mutex<Option<oneshot::Sender<()>>>,
}

#[async_trait]
impl Tool for HoldTool {
    fn name(&self) -> &str {
        "hold"
    }

    fn description(&self) -> &str {
        "block until the turn is cancelled"
    }

    fn schema(&self) -> std::sync::Arc<serde_json::Value> {
        std::sync::Arc::new(serde_json::json!({ "type": "object", "properties": {} }))
    }

    async fn run(
        &self,
        _args: &serde_json::Value,
        cx: &TurnContext,
    ) -> Result<ToolOutcome, AgentError> {
        if let Some(entered) = self.entered.lock().unwrap().take() {
            let _ = entered.send(());
        }
        cx.cancellation.cancelled().await;
        Err(AgentError::cancelled())
    }
}

fn tool_response_using(id: &str, name: &str, input: serde_json::Value, usage: Usage) -> Response {
    let mut response = tool_response(id, name, input);
    response.usage = Some(usage);
    response
}

async fn resume_view(app: &AppBuilder, dir: &Path, id: &str) -> (Vec<(Role, String)>, Usage) {
    let session = Session::open(dir, id).await.unwrap();
    let handle = spawn_app_session(app, Box::new(MockProvider::new(vec![])), session).await;
    let shape = replay_shape(&history(&handle));
    let usage = handle.last_turn_usage();
    handle.shutdown().await;
    (shape, usage)
}

#[tokio::test]
async fn cancel_on_the_first_turn_during_streaming_persists_the_prompt() {
    use crate::core::session::recent_session_id;

    const SESSION_ID: &str = "cancel-stream";
    const PROMPT: &str = "draft the notes";

    let (started_tx, started_rx) = oneshot::channel();
    let provider = RoundProvider {
        rounds: Mutex::new(std::collections::VecDeque::from([hang_round(
            CANCEL_PARTIAL,
            started_tx,
        )])),
    };

    let tmp = tempdir::TempDir::new("app-cancel-stream").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let session = Session::open(&dir, SESSION_ID).await.unwrap();
    let handle = spawn_app_session(&app, Box::new(provider), session).await;
    let mut sub = handle.subscribe();
    handle.submit(handle.classify(PROMPT)).await.unwrap();
    let turn_id = wait_turn_id(&mut sub).await;
    tokio::time::timeout(settle_timeout(), started_rx)
        .await
        .expect("stream did not reach the partial reply")
        .unwrap();
    handle.cancel(turn_id);
    wait_cancelled(&mut sub, &handle).await;

    assert_eq!(handle.session_id().as_deref(), Some(SESSION_ID));
    assert_eq!(handle.last_turn_usage(), Usage::default());
    let live = history(&handle);
    assert_replayable(&live);
    assert_eq!(replay_shape(&live), vec![(Role::User, PROMPT.to_string())]);
    assert!(
        !replay_shape(&live)
            .iter()
            .any(|(_, body)| body.contains(CANCEL_PARTIAL)),
        "a partial assistant message is not part of history"
    );
    handle.shutdown().await;

    assert!(dir.join(format!("{SESSION_ID}.jsonl")).exists());
    assert_eq!(
        recent_session_id(&dir, tmp.path())
            .await
            .unwrap()
            .as_deref(),
        Some(SESSION_ID)
    );
    let records = session_records(&dir, SESSION_ID).await;
    assert_session_meta(&records, tmp.path());
    let saved = saved_messages(&records);
    assert_replayable(&saved);
    assert_eq!(replay_shape(&saved), replay_shape(&live));
    assert!(
        saved_usage_inputs(&records).is_empty(),
        "a stream that never finished has no usage"
    );
    assert!(
        !records
            .iter()
            .any(|record| matches!(record, Record::TodoList { .. })),
        "no checklist was written"
    );

    let (resumed, usage) = resume_view(&app, &dir, SESSION_ID).await;
    assert_eq!(resumed, replay_shape(&saved));
    assert_eq!(usage, Usage::default());
}

#[tokio::test]
async fn cancel_during_a_tool_call_keeps_completed_calls_only() {
    use crate::core::session::recent_session_id;

    const SESSION_ID: &str = "cancel-tool";
    const PROMPT: &str = "track the work";
    const TODO_ID: &str = "keep";
    const FINISHED_CALL: &str = "c-done";
    const OPEN_CALL: &str = "c-open";

    let (entered_tx, entered_rx) = oneshot::channel();
    let hold = HoldTool {
        entered: Mutex::new(Some(entered_tx)),
    };
    let kept = tokens(KEPT_USAGE_INPUT);
    let provider = MockProvider::new(vec![
        tool_response_using(
            FINISHED_CALL,
            TodoWriteTool::NAME,
            serde_json::json!({
                "todos": [{ "id": TODO_ID, "content": "stay", "status": "in_progress" }]
            }),
            kept,
        ),
        tool_response_using(
            OPEN_CALL,
            "hold",
            serde_json::json!({}),
            tokens(DROPPED_USAGE_INPUT),
        ),
    ]);
    let tools: Vec<Arc<dyn Tool>> = vec![Arc::new(TodoWriteTool), Arc::new(hold)];
    let mut router = Router::new();
    router.register(Box::new(provider));
    let agent = Agent::new(router, tools);

    let tmp = tempdir::TempDir::new("app-cancel-tool").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let session = Session::open(&dir, SESSION_ID).await.unwrap();
    let handle = spawn_runtime(
        AppId::next(),
        agents_from(agent),
        Some(session),
        app.root().to_path_buf(),
        app.config().clone(),
        None,
    );
    handle.set_mode(AgentMode::Plan).await.unwrap();
    let mut sub = handle.subscribe();
    handle.submit(handle.classify(PROMPT)).await.unwrap();
    let turn_id = wait_turn_id(&mut sub).await;
    tokio::time::timeout(settle_timeout(), entered_rx)
        .await
        .expect("the open tool call did not start")
        .unwrap();
    handle.cancel(turn_id);
    wait_cancelled(&mut sub, &handle).await;

    assert_eq!(handle.session_id().as_deref(), Some(SESSION_ID));
    assert_eq!(handle.last_turn_usage(), kept);
    assert_eq!(handle.todos().items.len(), 1);
    assert_eq!(handle.todos().items[0].id, TODO_ID);
    let live = history(&handle);
    assert_replayable(&live);
    assert_eq!(
        replay_shape(&live),
        vec![
            (Role::User, PROMPT.to_string()),
            (
                Role::Assistant,
                format!("use {} {FINISHED_CALL}", TodoWriteTool::NAME)
            ),
            (Role::Tool, format!("result {FINISHED_CALL}")),
        ]
    );
    handle.shutdown().await;

    assert_eq!(
        recent_session_id(&dir, tmp.path())
            .await
            .unwrap()
            .as_deref(),
        Some(SESSION_ID)
    );
    let records = session_records(&dir, SESSION_ID).await;
    assert_session_meta(&records, tmp.path());
    let saved = saved_messages(&records);
    assert_replayable(&saved);
    assert_eq!(replay_shape(&saved), replay_shape(&live));
    assert_eq!(saved_usage_inputs(&records), vec![KEPT_USAGE_INPUT]);
    let todo_ids: Vec<&str> = records
        .iter()
        .filter_map(|record| match record {
            Record::TodoList { items, .. } => Some(items.as_slice()),
            _ => None,
        })
        .next_back()
        .unwrap()
        .iter()
        .map(|item| item.id.as_str())
        .collect();
    assert_eq!(todo_ids, vec![TODO_ID]);

    let session = Session::open(&dir, SESSION_ID).await.unwrap();
    let resumed = spawn_app_session(&app, Box::new(MockProvider::new(vec![])), session).await;
    assert_eq!(replay_shape(&history(&resumed)), replay_shape(&saved));
    assert_eq!(resumed.last_turn_usage(), kept);
    assert_eq!(resumed.todos().items[0].id, TODO_ID);
    resumed.shutdown().await;
}

#[tokio::test]
async fn cancel_on_a_later_turn_keeps_earlier_turns() {
    use crate::core::session::recent_session_id;

    const SESSION_ID: &str = "cancel-later";
    const FIRST_PROMPT: &str = "remember this";
    const KEPT_ANSWER: &str = "noted";
    const SECOND_PROMPT: &str = "keep going";

    let (started_tx, started_rx) = oneshot::channel();
    let kept = tokens(KEPT_USAGE_INPUT);
    let provider = RoundProvider {
        rounds: Mutex::new(std::collections::VecDeque::from([
            finish_round(KEPT_ANSWER, kept),
            hang_round(CANCEL_PARTIAL, started_tx),
        ])),
    };

    let tmp = tempdir::TempDir::new("app-cancel-later").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let session = Session::open(&dir, SESSION_ID).await.unwrap();
    let handle = spawn_app_session(&app, Box::new(provider), session).await;
    assert_eq!(handle.prompt(FIRST_PROMPT).await.unwrap(), KEPT_ANSWER);
    assert_eq!(handle.last_turn_usage(), kept);

    let mut sub = handle.subscribe();
    handle.submit(handle.classify(SECOND_PROMPT)).await.unwrap();
    let turn_id = wait_turn_id(&mut sub).await;
    tokio::time::timeout(settle_timeout(), started_rx)
        .await
        .expect("the later turn did not start streaming")
        .unwrap();
    handle.cancel(turn_id);
    wait_cancelled(&mut sub, &handle).await;

    assert_eq!(handle.session_id().as_deref(), Some(SESSION_ID));
    assert_eq!(
        handle.last_turn_usage(),
        Usage::default(),
        "the cancelled turn produced no usage of its own"
    );
    let live = history(&handle);
    assert_replayable(&live);
    assert_eq!(
        replay_shape(&live),
        vec![
            (Role::User, FIRST_PROMPT.to_string()),
            (Role::Assistant, KEPT_ANSWER.to_string()),
            (Role::User, SECOND_PROMPT.to_string()),
        ]
    );
    handle.shutdown().await;

    assert_eq!(
        recent_session_id(&dir, tmp.path())
            .await
            .unwrap()
            .as_deref(),
        Some(SESSION_ID)
    );
    let records = session_records(&dir, SESSION_ID).await;
    assert_session_meta(&records, tmp.path());
    let saved = saved_messages(&records);
    assert_replayable(&saved);
    assert_eq!(replay_shape(&saved), replay_shape(&live));
    assert_eq!(saved_usage_inputs(&records), vec![KEPT_USAGE_INPUT]);
    assert!(
        !replay_shape(&saved)
            .iter()
            .any(|(_, body)| body.contains(CANCEL_PARTIAL))
    );

    let (resumed, usage) = resume_view(&app, &dir, SESSION_ID).await;
    assert_eq!(resumed, replay_shape(&saved));
    assert_eq!(usage, Usage::default());
}

const COMPACT_SESSION: &str = "s1";
const COMPACT_KEPT: &str = "kept answer";
const COMPACT_PARTIAL: &str = "PARTIAL_SUMMARY";
const COMPACT_PROMPT_TEXT: &str = "hello";

#[derive(Clone, Copy)]
enum CompactKind {
    Manual,
    Auto,
}

#[derive(Clone, Copy)]
enum CompactPoint {
    Before,
    During,
}

struct CompactSnap {
    id: Option<String>,
    files: Vec<String>,
    recent: Option<String>,
    session_bytes: Vec<u8>,
    recent_map: std::collections::BTreeMap<String, String>,
    history: Vec<(Role, String)>,
}

fn jsonl_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".jsonl"))
        .collect();
    names.sort();
    names
}

fn read_bytes(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap_or_default()
}

async fn compact_snap(handle: &App, dir: &Path) -> CompactSnap {
    CompactSnap {
        id: handle.session_id(),
        files: jsonl_names(dir),
        recent: crate::core::session::recent_session_id(dir, handle.root())
            .await
            .unwrap(),
        session_bytes: read_bytes(&dir.join(format!("{COMPACT_SESSION}.jsonl"))),
        recent_map: crate::session::load_recent(dir).await.unwrap(),
        history: replay_shape(&history(handle)),
    }
}

fn kept_history() -> Vec<(Role, String)> {
    vec![
        (Role::User, COMPACT_PROMPT_TEXT.to_string()),
        (Role::Assistant, COMPACT_KEPT.to_string()),
    ]
}

struct CancelReport {
    cancel_count: usize,
    errors: Vec<String>,
    notes: Vec<String>,
    turn_completed: bool,
    turn_cancelled: bool,
    history_changed: bool,
}

impl CancelReport {
    fn note(&mut self, ev: &AppEvent) {
        if matches!(compaction_of(ev), Some(CompactionEvent::Cancelled)) {
            self.cancel_count += 1;
        }
        if let AppEventKind::Error(message) = &ev.kind {
            self.errors.push(message.to_string());
        }
        if let Some(text) = notification(ev) {
            self.notes.push(text.to_string());
        }
        self.turn_completed |= is_turn_completed(ev);
        self.turn_cancelled |= is_turn_cancelled(ev);
        self.history_changed |= is_history_changed(ev);
    }
}

async fn wait_compaction_cancelled(
    handle: &App,
    rx: &mut mpsc::UnboundedReceiver<Arc<AppEvent>>,
) -> CancelReport {
    let mut report = CancelReport {
        cancel_count: 0,
        errors: Vec::new(),
        notes: Vec::new(),
        turn_completed: false,
        turn_cancelled: false,
        history_changed: false,
    };
    let mut state = handle.watch_state();
    tokio::time::timeout(settle_timeout(), async {
        loop {
            if state.borrow().levels.phase.is_idle() && report.cancel_count > 0 {
                while let Ok(ev) = rx.try_recv() {
                    report.note(&ev);
                }
                return;
            }
            tokio::select! {
                changed = state.changed() => {
                    changed.expect("state closed while waiting for compaction to cancel");
                }
                ev = rx.recv() => match ev {
                    Some(ev) => report.note(&ev),
                    None => panic!("event stream closed"),
                },
            }
        }
    })
    .await
    .expect("timed out waiting for compaction to cancel");
    report
}

enum GateRound {
    Finish(Vec<Result<StreamEvent, ProviderError>>),
    Block {
        started: Mutex<Option<oneshot::Sender<()>>>,
        dropped: Arc<AtomicBool>,
    },
    Hang {
        events: Vec<Result<StreamEvent, ProviderError>>,
        started: Mutex<Option<oneshot::Sender<()>>>,
        dropped: Arc<AtomicBool>,
    },
}

struct SummaryGate {
    rounds: Mutex<std::collections::VecDeque<GateRound>>,
    info: ModelInfo,
    calls: Arc<AtomicUsize>,
}

struct ParkedSummary {
    events: std::collections::VecDeque<Result<StreamEvent, ProviderError>>,
    started: Option<oneshot::Sender<()>>,
    dropped: Arc<AtomicBool>,
}

impl Drop for ParkedSummary {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::SeqCst);
    }
}

impl Stream for ParkedSummary {
    type Item = Result<StreamEvent, ProviderError>;

    fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if let Some(event) = this.events.pop_front() {
            return Poll::Ready(Some(event));
        }
        if let Some(started) = this.started.take() {
            let _ = started.send(());
        }
        Poll::Pending
    }
}

struct HeldRequest {
    dropped: Arc<AtomicBool>,
}

impl Drop for HeldRequest {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::SeqCst);
    }
}

#[async_trait]
impl Provider for SummaryGate {
    async fn complete(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> Result<Response, ProviderError> {
        Err(ProviderError::Api {
            status: 500,
            body: "complete disabled".into(),
        })
    }

    async fn stream(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let round = self
            .rounds
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| ProviderError::Api {
                status: 500,
                body: "no more rounds".into(),
            })?;
        match round {
            GateRound::Finish(events) => Ok(Box::pin(futures::stream::iter(events))),
            GateRound::Hang {
                events,
                started,
                dropped,
            } => Ok(Box::pin(ParkedSummary {
                events: events.into(),
                started: started.lock().unwrap().take(),
                dropped,
            })),
            GateRound::Block { started, dropped } => {
                let _held = HeldRequest { dropped };
                if let Some(started) = started.lock().unwrap().take() {
                    let _ = started.send(());
                }
                std::future::pending().await
            }
        }
    }

    fn resolve_model(&self, _id: &ModelId) -> Option<&ModelInfo> {
        Some(&self.info)
    }

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom("gate".into())
    }
}

fn gate_info(window: u32) -> ModelInfo {
    let mut info = ModelInfo::declared("default", ProviderName::Custom("gate".into()));
    info.context_window = window;
    info
}

fn finish_turn(input_tokens: u32) -> GateRound {
    GateRound::Finish(text_events(
        COMPACT_KEPT,
        Some(Usage {
            input_tokens,
            output_tokens: 5,
            cache_read_tokens: None,
            reasoning_tokens: 0,
        }),
    ))
}

struct ArmedSummary {
    provider: SummaryGate,
    started: oneshot::Receiver<()>,
    dropped: Arc<AtomicBool>,
}

fn arm_summary(kind: CompactKind, point: CompactPoint) -> ArmedSummary {
    let (started_tx, started_rx) = oneshot::channel();
    let dropped = Arc::new(AtomicBool::new(false));
    let gate = match point {
        CompactPoint::Before => GateRound::Block {
            started: Mutex::new(Some(started_tx)),
            dropped: Arc::clone(&dropped),
        },
        CompactPoint::During => GateRound::Hang {
            events: text_events(COMPACT_PARTIAL, None),
            started: Mutex::new(Some(started_tx)),
            dropped: Arc::clone(&dropped),
        },
    };
    let window = match kind {
        CompactKind::Manual => 0,
        CompactKind::Auto => 10_000,
    };
    let input_tokens = match kind {
        CompactKind::Manual => 10,
        CompactKind::Auto => 9_000,
    };
    ArmedSummary {
        provider: SummaryGate {
            rounds: Mutex::new(std::collections::VecDeque::from([
                finish_turn(input_tokens),
                gate,
            ])),
            info: gate_info(window),
            calls: Arc::new(AtomicUsize::new(0)),
        },
        started: started_rx,
        dropped,
    }
}

async fn open_compact_session(provider: Box<dyn Provider>) -> (tempdir::TempDir, App, PathBuf) {
    let tmp = tempdir::TempDir::new("app-cancel-compact").unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let session = Session::open(&dir, COMPACT_SESSION).await.unwrap();
    let handle = spawn_app_session(&app, provider, session).await;
    (tmp, handle, dir)
}

async fn cancel_compaction_leaves_the_session(kind: CompactKind, point: CompactPoint, twice: bool) {
    let armed = arm_summary(kind, point);
    let calls = Arc::clone(&armed.provider.calls);
    let dropped = Arc::clone(&armed.dropped);
    let started = armed.started;
    let (_tmp, handle, dir) = open_compact_session(Box::new(armed.provider)).await;

    let mut rx = handle.subscribe();
    match kind {
        CompactKind::Manual => {
            assert_eq!(
                handle.prompt(COMPACT_PROMPT_TEXT).await.unwrap(),
                COMPACT_KEPT
            );
            handle.submit(handle.classify("/compact")).await.unwrap();
        }
        CompactKind::Auto => {
            handle
                .submit(handle.classify(COMPACT_PROMPT_TEXT))
                .await
                .unwrap();
        }
    }
    tokio::time::timeout(settle_timeout(), started)
        .await
        .expect("the summary request should start")
        .expect("summary gate dropped before it signaled");

    let before = compact_snap(&handle, &dir).await;
    handle.cancel_compaction();
    if twice {
        handle.cancel_compaction();
    }
    let report = wait_compaction_cancelled(&handle, &mut rx).await;
    let after = compact_snap(&handle, &dir).await;

    assert_eq!(report.cancel_count, 1, "one cancel is one cancellation");
    assert!(
        report.errors.is_empty(),
        "cancel is not a failure: {:?}",
        report.errors
    );
    assert!(
        report
            .notes
            .iter()
            .any(|note| note == crate::COMPACTION_CANCELLED),
        "notes: {:?}",
        report.notes
    );
    assert!(!report.history_changed, "cancel does not replace history");
    if matches!(kind, CompactKind::Auto) {
        assert!(report.turn_completed, "the finished turn stays completed");
        assert!(
            !report.turn_cancelled,
            "auto-compact cancel is not a turn cancel"
        );
    }
    assert_eq!(before.id.as_deref(), Some(COMPACT_SESSION));
    assert_eq!(after.id, before.id);
    assert_eq!(after.files, before.files);
    assert_eq!(after.files, vec![format!("{COMPACT_SESSION}.jsonl")]);
    assert_eq!(after.recent, before.recent);
    assert_eq!(after.recent.as_deref(), Some(COMPACT_SESSION));
    assert_eq!(after.session_bytes, before.session_bytes);
    assert_eq!(after.recent_map, before.recent_map);
    assert_eq!(after.history, kept_history());
    assert!(
        !after
            .history
            .iter()
            .any(|(_, body)| body.contains(COMPACT_PARTIAL))
    );
    assert!(
        dropped.load(Ordering::SeqCst),
        "the summary request should be dropped"
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "turn plus one summary request"
    );

    handle.cancel_compaction();
    assert!(handle.state().levels.phase.is_idle());
    assert_eq!(replay_shape(&history(&handle)), kept_history());
    handle.shutdown().await;
}

#[tokio::test]
async fn cancel_manual_compact_before_streaming_leaves_the_session() {
    cancel_compaction_leaves_the_session(CompactKind::Manual, CompactPoint::Before, true).await;
}

#[tokio::test]
async fn cancel_manual_compact_during_streaming_leaves_the_session() {
    cancel_compaction_leaves_the_session(CompactKind::Manual, CompactPoint::During, false).await;
}

#[tokio::test]
async fn cancel_auto_compact_before_streaming_leaves_the_session() {
    cancel_compaction_leaves_the_session(CompactKind::Auto, CompactPoint::Before, false).await;
}

#[tokio::test]
async fn cancel_auto_compact_during_streaming_leaves_the_session() {
    cancel_compaction_leaves_the_session(CompactKind::Auto, CompactPoint::During, false).await;
}

#[tokio::test]
async fn shutdown_during_compaction_leaves_the_session() {
    let armed = arm_summary(CompactKind::Manual, CompactPoint::Before);
    let dropped = Arc::clone(&armed.dropped);
    let (_tmp, handle, dir) = open_compact_session(Box::new(armed.provider)).await;
    assert_eq!(
        handle.prompt(COMPACT_PROMPT_TEXT).await.unwrap(),
        COMPACT_KEPT
    );
    handle.submit(handle.classify("/compact")).await.unwrap();
    tokio::time::timeout(settle_timeout(), armed.started)
        .await
        .expect("the summary request should start")
        .expect("summary gate dropped before it signaled");

    let session_bytes = read_bytes(&dir.join(format!("{COMPACT_SESSION}.jsonl")));
    let recent_map = crate::session::load_recent(&dir).await.unwrap();
    let files = jsonl_names(&dir);
    tokio::time::timeout(settle_timeout(), handle.shutdown())
        .await
        .expect("quitting during compaction should return");

    assert!(
        dropped.load(Ordering::SeqCst),
        "shutdown drops the summary request"
    );
    assert_eq!(jsonl_names(&dir), files);
    assert_eq!(
        read_bytes(&dir.join(format!("{COMPACT_SESSION}.jsonl"))),
        session_bytes
    );
    assert_eq!(crate::session::load_recent(&dir).await.unwrap(), recent_map);
    let saved = saved_messages(&session_records(&dir, COMPACT_SESSION).await);
    assert_eq!(replay_shape(&saved), kept_history());
    assert!(
        !replay_shape(&saved)
            .iter()
            .any(|(_, body)| body.contains(COMPACT_PARTIAL))
    );
}

/// A reply that carries nothing: no text, no tool call.
fn empty_response() -> Response {
    Response {
        id: "resp".into(),
        model: "mock".into(),
        role: Role::Assistant,
        content: Vec::new(),
        stop_reason: Some(StopReason::EndTurn),
        usage: Some(Usage {
            input_tokens: 10,
            output_tokens: 0,
            cache_read_tokens: None,
            reasoning_tokens: 0,
        }),
    }
}

#[tokio::test]
async fn a_turn_whose_reply_says_nothing_fails_instead_of_reporting_success() {
    let tmp = tempdir::TempDir::new("app-runtime-empty-reply").unwrap();
    let app = AppBuilder::new(tmp.path());
    let mock = MockProvider::new(vec![empty_response()]);
    let handle = spawn_app(&app, Box::new(mock)).await;

    let error = handle.prompt("hi").await.unwrap_err();

    assert!(
        error.to_string().contains(oven_agent::REPLY_EMPTY),
        "the turn must say the reply was empty: {error}"
    );
    assert!(handle.state().levels.phase.is_idle());
    handle.shutdown().await;
}

/// The traces of a workspace, by name.
fn trace_files(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.ends_with(".jsonl"))
        .collect();
    names.sort();
    names
}

/// The trace is written by a task of its own, so a test waits for the file
/// to catch up rather than assuming it has.
async fn wait_for_trace(dir: &Path) -> String {
    for _ in 0..200 {
        if let Some(name) = trace_files(dir).first()
            && let Ok(written) = std::fs::read_to_string(dir.join(name))
            && written.contains("completed")
        {
            return written;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the trace was not written: {dir:?}");
}

/// Waits for the traces of a workspace to settle at `count`: the writer
/// prunes them when a run ends, which is a task of its own.
async fn wait_for_trace_count(dir: &Path, count: usize) {
    for _ in 0..200 {
        if trace_files(dir).len() == count {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the traces did not settle at {count}: {dir:?}");
}

#[tokio::test]
async fn a_run_with_a_session_writes_its_trace() {
    let tmp = tempdir::TempDir::new("app-runtime-trace").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let mock = MockProvider::new(vec![text_response("hello")]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock), session).await;
    // The agent id is a counter every test in the binary shares, so the
    // trace is asked for the id it was given.
    let agent = handle.agent_id();

    assert_eq!(handle.prompt("hi").await.unwrap(), "hello");
    handle.shutdown().await;

    let traces = tmp.path().join("traces");
    let written = wait_for_trace(&traces).await;
    assert!(written.contains("\"kind\":\"completed\""), "{written}");
    assert!(
        written.contains(&format!("\"agent_id\":{},", agent.0)),
        "{written}"
    );
    assert!(
        written.contains("\"kind\":\"run\""),
        "the trace names the run that wrote it: {written}"
    );
}

#[tokio::test]
async fn resuming_appends_a_second_run_to_the_same_history() {
    let tmp = tempdir::TempDir::new("app-runtime-trace-runs").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();

    let mock = MockProvider::new(vec![text_response("hello")]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock), session).await;
    assert_eq!(handle.prompt("hi").await.unwrap(), "hello");
    handle.shutdown().await;

    let mock = MockProvider::new(vec![text_response("hello again")]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock), session).await;
    assert_eq!(handle.prompt("hi again").await.unwrap(), "hello again");
    handle.shutdown().await;

    let traces = tmp.path().join("traces");
    wait_for_trace(&traces).await;
    assert_eq!(trace_files(&traces).len(), 1,);
    assert_eq!(
        crate::trace::read_session(&traces, "s1", None)
            .await
            .unwrap()
            .len(),
        2
    );
    assert!(!tmp.path().join(".oven/trace").exists());
    crate::session::delete(&dir, "s1").await.unwrap();
    assert!(!traces.join("s1.jsonl").exists());
}

#[tokio::test]
async fn a_run_that_was_not_asked_to_trace_writes_one_anyway() {
    let tmp = tempdir::TempDir::new("app-runtime-no-trace").unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let mock = MockProvider::new(vec![text_response("hello")]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock), session).await;

    assert_eq!(handle.prompt("hi").await.unwrap(), "hello");
    handle.shutdown().await;

    let traces = tmp.path().join("traces");
    let written = wait_for_trace(&traces).await;
    assert!(
        written.contains("\"kind\":\"completed\""),
        "the run left a trace behind: {written}"
    );
}

#[tokio::test]
async fn a_run_without_a_session_writes_its_trace() {
    let tmp = tempdir::TempDir::new("app-runtime-trace-no-session").unwrap();
    let app = AppBuilder::new(tmp.path());
    let mock = MockProvider::new(vec![text_response("hello")]);
    let handle = spawn_app(&app, Box::new(mock)).await;

    assert_eq!(handle.prompt("hi").await.unwrap(), "hello");
    handle.shutdown().await;

    let traces = tmp.path().join("traces/runs");
    let written = wait_for_trace(&traces).await;
    assert!(written.contains("\"kind\":\"completed\""), "{written}");
    assert!(
        written.contains("\"session_id\":null"),
        "the run had no session, and the trace says so: {written}"
    );
}

#[tokio::test]
async fn a_run_asked_to_be_quiet_writes_no_trace() {
    let tmp = tempdir::TempDir::new("app-runtime-quiet-trace").unwrap();
    let app = AppBuilder::new(tmp.path()).with_trace_mode(TraceMode::Quiet);
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let mock = MockProvider::new(vec![text_response("hello")]);
    let session = Session::open(&dir, "s1").await.unwrap();
    let handle = spawn_app_session(&app, Box::new(mock), session).await;

    assert_eq!(handle.prompt("hi").await.unwrap(), "hello");
    handle.shutdown().await;

    let traces = tmp.path().join("traces");
    assert!(
        trace_files(&traces).is_empty(),
        "the run was asked to be quiet: {traces:?}"
    );
}

#[tokio::test]
async fn temporary_run_limits_do_not_prune_session_history() {
    let tmp = tempdir::TempDir::new("app-runtime-trace-keep").unwrap();
    let config = AppConfig {
        trace_keep: 1,
        ..AppConfig::default()
    };
    let app = AppBuilder::new(tmp.path()).with_config(config).await;
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();

    for _ in 0..2 {
        let mock = MockProvider::new(vec![text_response("hello")]);
        let session = Session::open(&dir, "s1").await.unwrap();
        let handle = spawn_app_session(&app, Box::new(mock), session).await;
        assert_eq!(handle.prompt("hi").await.unwrap(), "hello");
        handle.shutdown().await;
    }

    let traces = tmp.path().join("traces");
    wait_for_trace(&traces).await;
    wait_for_trace_count(&traces, 1).await;
    assert_eq!(trace_files(&traces).len(), 1, "one file per session");
    assert_eq!(
        crate::trace::read_session(&traces, "s1", None)
            .await
            .unwrap()
            .len(),
        2
    );
}

/// The trace of a run is whole when the app has left.
///
/// The writer of the trace is waited for at the end of the run, so the
/// tail of the run is on the disk and not in a task that was dropped with
/// the runtime.
#[tokio::test]
async fn the_trace_of_a_run_is_whole_when_the_app_leaves() {
    let tmp = tempdir::TempDir::new("app-runtime-trace-whole").unwrap();
    let app = AppBuilder::new(tmp.path());
    let mock = MockProvider::new(vec![text_response("hello")]);
    let app = spawn_app(&app, Box::new(mock)).await;

    assert_eq!(app.prompt("hi").await.unwrap(), "hello");
    app.shutdown().await;

    let traces = tmp.path().join("traces/runs");
    let names = trace_files(&traces);
    assert_eq!(names.len(), 1, "the run left one trace behind");
    let written = std::fs::read_to_string(traces.join(&names[0])).unwrap();
    assert!(
        written.contains("\"kind\":\"completed\""),
        "the trace holds the whole run: {written}"
    );
}

#[tokio::test]
async fn image_round_trip_reopens_without_the_source_and_resends_on_followup() {
    use oven_llm::ImageSource;
    let tmp = tempfile::tempdir().unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    let session = Session::open(&dir, "photos").await.unwrap();
    let source = tmp.path().join("shot.png");
    let pixels = crate::images::from_rgba(2, 1, vec![0, 0, 0, 255, 240, 20, 80, 255]).unwrap();
    std::fs::write(&source, pixels.read().unwrap()).unwrap();
    let image = crate::images::from_file(&source).unwrap();
    std::fs::remove_file(source).unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = || {
        let mut mock = WindowedProvider::new(128000, vec![text_response("seen")]);
        mock.info.capabilities.supports_vision = true;
        mock.image_requests = Some(requests.clone());
        Box::new(mock)
    };
    let handle = spawn_app_session(&app, provider(), session.clone()).await;
    handle
        .submit(Input::Images {
            text: String::new(),
            images: vec![image.clone(), image.clone()],
        })
        .await
        .unwrap();
    wait_state(&handle, |s| {
        s.levels.phase.is_idle() && s.levels.session.id.is_some()
    })
    .await;
    handle.shutdown().await;
    let lines = std::fs::read_to_string(session.path()).unwrap();
    assert!(!lines.contains("base64") && !lines.contains("iVBOR"));
    assert_eq!(lines.matches(&image.id).count(), 2);
    assert_eq!(
        std::fs::read_dir(dir.join("photos.assets"))
            .unwrap()
            .count(),
        1
    );
    let handle = spawn_app_session(&app, provider(), session.clone()).await;
    assert_eq!(handle.prompt("compare").await.unwrap(), "seen");
    assert!(history(&handle).iter().any(|m| matches!(
        m.content.first(),
        Some(ContentBlock::Image {
            source: ImageSource::Asset(_)
        })
    )));
    handle.shutdown().await;
    {
        let seen = requests.lock().unwrap();
        assert_eq!(seen.len(), 2);
        for req in seen.iter() {
            let count=req.messages.iter().flat_map(|m|&m.content).filter(|block|matches!(block,
                ContentBlock::Image{source:ImageSource::Base64{data,media_type}} if media_type=="image/png" && data.starts_with("iVBOR")
            )).count();
            assert_eq!(count, 2);
        }
    }
    crate::session::delete(&dir, "photos").await.unwrap();
    assert!(!dir.join("photos.assets").exists());
}

#[tokio::test]
async fn image_on_legacy_session_forks_before_writing_new_sources() {
    let tmp = tempfile::tempdir().unwrap();
    let app = AppBuilder::new(tmp.path());
    let dir = tmp.path().join("sessions");
    let session = Session::open(&dir, "legacy").await.unwrap();
    let original = r#"{"type":"session_meta","root":"/old","created_at":1,"format_version":2}
{"type":"message","role":"user","timestamp":2,"content":[{"type":"text","text":"before"}]}
"#;
    std::fs::write(session.path(), original).unwrap();
    let summary = oven_proto::TurnChanges {
        id: uuid::Uuid::now_v7().to_string(),
        files: 1,
        added: 1,
        ..Default::default()
    };
    crate::session::changes::save(
        session.path(),
        &summary.id,
        &[oven_proto::ChangedFile {
            undo_fingerprint: None,
            path: "note".into(),
            kind: oven_proto::ChangeKind::Added,
            lines: Some((1, 0)),
            preview: Some("+text".into()),
        }],
    )
    .unwrap();
    session
        .append_records(&[
            Record::Message {
                timestamp: 3,
                model: None,
                message: Message::assistant_text("done"),
            },
            Record::TurnChanges(Arc::new(summary.clone())),
        ])
        .await
        .unwrap();
    let original = std::fs::read_to_string(session.path()).unwrap();
    let mut provider = WindowedProvider::new(128000, vec![text_response("ok")]);
    provider.info.capabilities.supports_vision = true;
    let handle = spawn_app_session(&app, Box::new(provider), session.clone()).await;
    let image = crate::images::from_rgba(1, 1, vec![255; 4]).unwrap();
    handle
        .submit(Input::Images {
            text: "after".into(),
            images: vec![image],
        })
        .await
        .unwrap();
    wait_state(&handle, |s| {
        s.levels.phase.is_idle()
            && s.levels
                .session
                .id
                .as_deref()
                .is_some_and(|id| id != "legacy")
    })
    .await;
    let id = handle.session_id().unwrap();
    handle.shutdown().await;
    assert_eq!(std::fs::read_to_string(session.path()).unwrap(), original);
    let records = Session::open(&dir, &id)
        .await
        .unwrap()
        .load_records()
        .await
        .unwrap();
    assert_eq!(crate::session::session_format_version(&records), 3);
    assert!(matches!(&records[1],Record::Message{message,..} if message.text()=="before"));
    assert!(matches!(&records[4],Record::Message{message,..} if message.text()=="after"));
    let Record::TurnChanges(saved) = &records[3] else {
        panic!("missing turn summary")
    };
    assert_eq!(saved.id, summary.id);
    std::fs::remove_file(
        session
            .path()
            .with_extension("assets")
            .join("changes")
            .join(&summary.id),
    )
    .unwrap();
    let files = crate::session::changes::load(&dir, &id, saved).unwrap();
    assert_eq!(files[0].preview.as_deref(), Some("+text"));
}

#[tokio::test]
async fn compact_saves_workspace_fact_with_original_source_and_clean_summary() {
    let tmp = tempdir::TempDir::new("compact-memory").unwrap();
    let mut app = AppBuilder::legacy_fixture(tmp.path());
    let store = memory_store(&tmp.path().join("workspace"), &tmp.path().join("user")).await;
    app.set_memory(store.clone());
    let dir = tmp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let session = Session::open(&dir, "s1").await.unwrap();
    let response = r#"brief
OVEN_MEMORY_JSON=[{"id":"fact","description":"verified","body":"test output"},{"id":"invalid/../id","description":"bad","body":"bad"}]"#;
    let mock = MockProvider::new(vec![text_response("one"), text_response(response)]);
    let handle = spawn_app_session(&app, Box::new(mock), session).await;
    handle.prompt("hello").await.unwrap();
    assert!(
        handle
            .prompt("/compact")
            .await
            .unwrap()
            .contains("workspace/fact")
    );
    let text = user_texts(&history(&handle));
    assert!(text[0].ends_with("brief"), "{text:?}");
    assert_eq!(store.entries().len(), 1);
    let fact = store
        .read(
            oven_mem::MemoryScope::Workspace,
            &oven_mem::MemoryId::new("fact").unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(fact.source.as_deref(), Some("s1"));
    assert!(store.delta().unwrap().contains("workspace/fact"));
    handle.shutdown().await;
}

#[tokio::test]
async fn ask_compact_does_not_save_memory() {
    let tmp = tempdir::TempDir::new("ask-compact").unwrap();
    let mut app = AppBuilder::legacy_fixture(tmp.path());
    let store = memory_store(&tmp.path().join("workspace"), &tmp.path().join("user")).await;
    app.set_memory(store.clone());
    let response = r#"brief
OVEN_MEMORY_JSON=[{"id":"fact","description":"verified","body":"output"}]"#;
    let mock = MockProvider::new(vec![text_response("one"), text_response(response)]);
    let handle = spawn_app(&app, Box::new(mock)).await;
    handle.set_mode(AgentMode::Ask).await.unwrap();
    handle.prompt("hello").await.unwrap();
    assert!(
        handle
            .prompt("/compact")
            .await
            .unwrap()
            .contains("context compacted")
    );
    assert!(store.entries().is_empty());
    handle.shutdown().await;
}

#[tokio::test]
async fn js_review_requires_authorization_and_scopes_instructions_to_one_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("plugins");
    std::fs::create_dir(&dir).unwrap();
    let script = dir.join("review.js");
    let source = r#"// @plugin review
// @api 1
// @capabilities command, prompt
oven.registerPrompt({name:"verify", template:"Check $ARGUMENTS"})
oven.registerCommand({name:"review", description:"Review", run:async function(ctx,args) {
  return {user_input:args, instructions:["REVIEW_ONCE"]}
}})
"#;
    std::fs::write(&script, source).unwrap();
    let captured = Arc::new(Mutex::new(Vec::new()));
    let open = || {
        let mut provider = WindowedProvider::new(
            100000,
            vec![
                text_response("ok"),
                text_response("done"),
                text_response("verified"),
            ],
        );
        provider.image_requests = Some(captured.clone());
        spawn_runtime(
            AppId::next(),
            agent_from(Box::new(provider)),
            None,
            tmp.path().into(),
            AppConfig::default(),
            Some(tmp.path().join("config.toml")),
        )
    };
    let handle = open();
    wait_state(&handle, |s| s.plugins.len() == 1).await;
    assert!(handle.state().plugins[0].generation.is_none());
    let digest = handle.state().plugins[0].digest.clone();
    let mut events = handle.subscribe();
    assert!(handle.prompt("/plugins enable review wrong").await.is_err());
    handle
        .prompt(&format!("/plugins enable review {}", &digest[..12]))
        .await
        .unwrap();
    assert!(handle.state().plugins[0].generation.is_some());
    assert!(handle.prompt("/review").await.is_err());
    assert_eq!(handle.prompt("/review specific").await.unwrap(), "ok");
    assert_eq!(handle.prompt("next").await.unwrap(), "done");
    assert_eq!(handle.prompt("/verify tests").await.unwrap(), "verified");
    let mut started = vec![];
    while let Ok(event) = events.try_recv() {
        if let AppEventKind::InputStarted(queued) = &event.kind {
            started.push(queued.input.clone());
        }
    }
    assert_eq!(
        started,
        [
            handle.classify("/review specific"),
            handle.classify("/verify tests")
        ]
    );
    {
        let reqs = captured.lock().unwrap();
        assert_eq!(reqs.len(), 3);
        assert_eq!(reqs[2].messages.last().unwrap().text(), "Check tests");
        assert_eq!(reqs[0].system, reqs[1].system);
        let tail = reqs[0].messages.last().unwrap();
        assert_eq!(tail.role, Role::System);
        assert_eq!(tail.text(), "REVIEW_ONCE");
        assert!(
            reqs[0]
                .messages
                .iter()
                .any(|m| m.role == Role::User && m.text() == "specific")
        );
        assert!(!format!("{:?}", reqs[1]).contains("REVIEW_ONCE"));
    }
    handle.shutdown().await;
    let handle = open();
    wait_state(&handle, |s| {
        s.plugins.first().is_some_and(|p| p.generation.is_some())
    })
    .await;
    handle.shutdown().await;
    std::fs::write(script, format!("{source}\n-- changed")).unwrap();
    let handle = open();
    wait_state(&handle, |s| !s.plugins.is_empty()).await;
    assert!(handle.state().plugins[0].generation.is_none());
    handle.shutdown().await;
}

#[tokio::test]
async fn js_tool_and_continuation_share_turn_and_do_not_leak_context() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("plugins");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(
        dir.join("count.js"),
        r#"// @plugin count
// @api 1
// @capabilities tool, before_finish, build_context, before_tool_call
oven.registerTool({ name:"count", description:"Count UTF-8 characters",
    parameters:{type:"object", properties:{text:{type:"string"}}},
    execute:async function(args,ctx) { return "characters=" + [...args.text].length } })
oven.on("before_tool_call",async function(ctx) {
    if (ctx.args.text=="deny") { return {block:true,reason:"denied_by_plugin"} }
})
oven.on("build_context",async function(ctx) { return {instruction:"temporary_"+ctx.index} })
oven.on("before_finish",async function(ctx) {
    if (ctx.turn.state.checked) { return }
    ctx.turn.state.checked=true
    return {action:"continue",instruction:"review_candidate"}
})"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("second.js"),
        r#"// @plugin second
// @api 1
// @capabilities before_finish, after_step
oven.on("after_step",async function() { throw Error("non-fatal observation failure") })
oven.on("before_finish",async function(ctx) {
    if (ctx.text=="candidate") { return {action:"continue",instruction:"second_check",reason:"verify"} }
})"#,
    )
    .unwrap();
    let captured = Arc::new(Mutex::new(Vec::new()));
    let mut provider = WindowedProvider::new(
        100000,
        vec![
            parallel_tool_response(&[
                ("a", "count", serde_json::json!({"text":"中文"})),
                ("b", "count", serde_json::json!({"text":"deny"})),
                ("c", "count", serde_json::json!({"text":17})),
            ]),
            text_response("candidate"),
            text_response("accepted"),
        ],
    );
    provider.image_requests = Some(captured.clone());
    let app = spawn_runtime(
        AppId::next(),
        agent_from(Box::new(provider)),
        None,
        tmp.path().into(),
        AppConfig::default(),
        Some(tmp.path().join("config.toml")),
    );
    wait_state(&app, |s| s.plugins.len() == 2).await;
    for plugin in app.state().plugins.iter().rev() {
        app.prompt(&format!(
            "/plugins enable {} {}",
            plugin.id,
            &plugin.digest[..12]
        ))
        .await
        .unwrap();
    }
    let mut events = app.subscribe();
    assert_eq!(app.prompt("count").await.unwrap(), "accepted");
    let mut stops = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let AppEventKind::Agent(env) = &event.kind
            && let AgentEvent::Turn(TurnEvent::StepFinished { stop, sources, .. }) = &env.event
        {
            if *stop == StepStop::ContinuationRequested {
                assert_eq!(
                    sources
                        .iter()
                        .map(|s| s.plugin_id.as_str())
                        .collect::<Vec<_>>(),
                    ["count", "second"]
                );
                assert_eq!(sources[1].reason.as_deref(), Some("verify"));
            } else {
                assert!(sources.is_empty());
            }
            stops.push(*stop)
        }
    }
    use oven_proto::StepStop;
    assert_eq!(
        stops,
        [
            StepStop::ToolUse,
            StepStop::ContinuationRequested,
            StepStop::FinalAnswer
        ]
    );
    {
        let requests = captured.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert!(requests[0].tools.iter().any(|t| t.name == "count"));
        let second = format!("{:?}", requests[1].messages);
        assert!(second.contains("characters=2"), "{second}");
        assert!(second.contains("denied_by_plugin"));
        assert!(
            second.contains("Tool count failed: invalid type for text"),
            "{second}"
        );
        assert!(!second.contains("temporary_1"));
        let third = format!("{:?}", requests[2].messages);
        assert!(third.find("review_candidate").unwrap() < third.find("second_check").unwrap());
        assert!(third.contains("temporary_3"));
        assert!(!third.contains("temporary_2"));
    }
    let history = format!("{:?}", app.state().history);
    assert!(!history.contains("temporary_") && !history.contains("review_candidate"));
    app.prompt("/plugins disable count").await.unwrap();
    assert!(app.state().plugins[0].generation.is_none());
    app.shutdown().await;
}

#[tokio::test]
async fn a_plugin_is_not_published_when_approval_cannot_be_saved() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dir = root.join("plugins");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("helper.md"), "Read $ARGUMENTS").unwrap();
    let app = spawn_runtime(
        AppId::next(),
        agent_from(Box::new(MockProvider::new(vec![]))),
        None,
        root.into(),
        AppConfig::default(),
        Some(root.join("config.toml")),
    )
    .ready()
    .await
    .unwrap();
    let digest = app.state().plugins[0].digest.clone();
    let enable = format!("/plugins enable helper {}", &digest[..12]);
    let grants = root.join("plugin-grants");
    std::fs::write(&grants, "blocked").unwrap();
    assert!(app.prompt(&enable).await.is_err());
    std::fs::remove_file(&grants).unwrap();
    std::fs::create_dir_all(grants.join(&digest)).unwrap();
    assert!(app.prompt(&enable).await.is_err());
    assert!(app.state().plugins[0].generation.is_none());
    assert!(matches!(app.classify("/helper"), Input::Chat(_)));
    app.shutdown().await;
}

#[tokio::test]
async fn duplicate_plugin_ids_cannot_be_enabled_even_with_the_reviewed_digest() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for dir in ["plugins", ".oven/plugins"] {
        let dir = root.join(dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("helper.md"), "Read $ARGUMENTS").unwrap();
    }
    let app = spawn_runtime(
        AppId::next(),
        agent_from(Box::new(MockProvider::new(vec![]))),
        None,
        root.into(),
        AppConfig::default(),
        Some(root.join("config.toml")),
    )
    .ready()
    .await
    .unwrap();
    let state = app.state();
    let plugin = state.plugins.iter().find(|p| p.id == "helper").unwrap();
    let err = app
        .prompt(format!("/plugins enable helper {}", &plugin.digest[..12]))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("duplicate plugin ID"), "{err}");
    assert!(matches!(app.classify("/helper"), Input::Chat(_)));
    app.shutdown().await;
}

#[tokio::test]
async fn reload_honors_revocation_from_another_client_even_with_discovery_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dir = root.join("plugins");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("review.md"), "Review $ARGUMENTS").unwrap();
    let open = || plugin_app(root, root, agent_from(Box::new(MockProvider::new(vec![]))));
    let first = open().await;
    let second = open().await;
    for broken in [false, true] {
        assert!(matches!(second.classify("/review"), Input::Slash { .. }));
        first.prompt("/plugins disable review").await.unwrap();
        if broken {
            std::fs::write(dir.join("broken.js"), "invalid").unwrap();
        }
        assert_eq!(second.prompt("/plugins reload").await.is_err(), broken);
        assert!(second.state().plugins[0].generation.is_none());
        assert!(matches!(second.classify("/review"), Input::Chat(_)));
        if !broken {
            for app in [&first, &second] {
                let digest = app.state().plugins[0].digest.clone();
                app.prompt(format!("/plugins enable review {}", &digest[..12]))
                    .await
                    .unwrap();
            }
        }
    }
    first.shutdown().await;
    second.shutdown().await;
}

#[tokio::test]
async fn stopped_plugin_releases_commands_and_can_be_enabled_again() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    std::fs::create_dir(root.join("plugins")).unwrap();
    std::fs::write(
        root.join("plugins/check.js"),
        r#"// @plugin check
// @api 1
// @capabilities command
oven.registerCommand({ name: "check", run(_, arg) {
    if (arg === "hang") while (true) {}
    return {user_input: arg};
}});"#,
    )
    .unwrap();
    let provider = MockProvider::new(vec![
        text_response("still running"),
        text_response("recovered"),
    ]);
    let app = plugin_app(root, root, agent_from(Box::new(provider))).await;
    let original = app.state().plugins[0].generation;
    let error = app.prompt("/check hang").await.unwrap_err();
    assert!(error.to_string().contains("timed out"), "{error}");
    assert!(app.state().plugins[0].generation.is_none());
    assert!(matches!(app.classify("/check hello"), Input::Chat(_)));
    assert_eq!(app.prompt("hello").await.unwrap(), "still running");
    app.prompt("/plugins inspect check").await.unwrap();
    let review = app.state().plugin_review.unwrap();
    assert!(review.text.contains("worker stopped"));
    app.prompt(format!("/plugins {}", review.action.as_ref().unwrap()))
        .await
        .unwrap();
    assert_ne!(app.state().plugins[0].generation, original);
    assert_eq!(app.prompt("/check again").await.unwrap(), "recovered");
    app.shutdown().await;
}

#[tokio::test]
async fn js_reload_keeps_last_approved_instance_on_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("plugins");
    std::fs::create_dir(&dir).unwrap();
    let script = dir.join("help.md");
    std::fs::write(&script, "Check $ARGUMENTS").unwrap();
    let app = spawn_runtime(
        AppId::next(),
        agent_from(Box::new(MockProvider::new(vec![text_response("ok")]))),
        None,
        tmp.path().into(),
        AppConfig::default(),
        Some(tmp.path().join("config.toml")),
    )
    .ready()
    .await
    .unwrap();
    let digest = app.state().plugins[0].digest.clone();
    app.prompt(&format!("/plugins enable help {}", &digest[..12]))
        .await
        .unwrap();
    let generation = app.state().plugins[0].generation;
    let broken = dir.join("invalid.js");
    std::fs::write(&broken, "not a plugin").unwrap();
    assert!(app.prompt("/plugins reload").await.is_err());
    assert_eq!(app.state().plugins[0].generation, generation);
    std::fs::remove_file(broken).unwrap();
    std::fs::remove_file(script).unwrap();
    let path = dir.join("help.js");
    std::fs::write(
        &path,
        "// @plugin help\n// @api 1\n// @capabilities command\nthrow Error('broken')",
    )
    .unwrap();
    let notice = app.prompt("/plugins reload").await.unwrap();
    assert_eq!(notice, "Plugin updates pending (1)\n/plugins inspect help");
    app.prompt("/plugins inspect help").await.unwrap();
    let review = app.state().plugin_review.unwrap();
    assert!(review.text.contains("broken"));
    app.prompt("/plugins close").await.unwrap();
    assert!(app.state().plugin_review.is_none());
    assert!(
        app.prompt(&format!("/plugins {}", review.action.as_ref().unwrap()))
            .await
            .is_err()
    );
    assert_eq!(app.state().plugins[0].generation, generation);
    assert_eq!(app.prompt("/help hello").await.unwrap(), "ok");
    std::fs::write(path,"// @plugin help\n// @api 1\n// @capabilities prompt\noven.registerPrompt({name:'verify',template:'Verify'})").unwrap();
    app.prompt("/plugins reload").await.unwrap();
    app.prompt("/plugins inspect help").await.unwrap();
    let review = app.state().plugin_review.unwrap();
    app.prompt(&format!("/plugins {}", review.action.as_ref().unwrap()))
        .await
        .unwrap();
    assert_ne!(app.state().plugins[0].generation, generation);
    assert!(matches!(app.classify("/verify"), Input::Slash { .. }));
    assert!(matches!(app.classify("/help"), Input::Chat(_)));
    app.shutdown().await;
}

#[tokio::test]
async fn js_plan_execute_example_restricts_planning_and_restores_tools() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("plugins");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(
        dir.join("plan.js"),
        include_str!("../../../../examples/plugins/plan-execute.js"),
    )
    .unwrap();
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/plugins/review");
    for file in [
        "plugin.toml",
        "init.js",
        "js/count.js",
        "skills/review/SKILL.md",
        "prompts/explain.md",
    ] {
        let dest = dir.join("review").join(file);
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::copy(example.join(file), dest).unwrap();
    }
    let captured = Arc::new(Mutex::new(Vec::new()));
    let mut provider = WindowedProvider::new(
        100000,
        vec![
            tool_response("a", "count_characters", serde_json::json!({"text":"test"})),
            text_response("plan"),
            text_response("done"),
        ],
    );
    provider.image_requests = Some(captured.clone());
    let app = spawn_runtime(
        AppId::next(),
        agent_from(Box::new(provider)),
        None,
        tmp.path().into(),
        AppConfig::default(),
        Some(tmp.path().join("config.toml")),
    )
    .ready()
    .await
    .unwrap();
    let plugins = app.state().plugins;
    assert_eq!(plugins.len(), 2);
    for p in plugins.iter() {
        app.prompt(&format!("/plugins enable {} {}", p.id, &p.digest[..12]))
            .await
            .unwrap();
    }
    assert_eq!(app.prompt("/review check").await.unwrap(), "done");
    {
        let reqs = captured.lock().unwrap();
        assert_eq!(reqs.len(), 3);
        assert!(reqs[0].tools.is_empty());
        assert!(format!("{:?}", reqs[1].messages).contains("unknown tool"));
        assert!(reqs[2].tools.iter().any(|t| t.name == "count_characters"));
        assert!(reqs.iter().all(|r| {
            r.messages
                .iter()
                .any(|m| m.role == Role::System && m.text().contains("severity order"))
        }));
    }
    app.shutdown().await;
}

#[tokio::test]
async fn js_abort_discards_candidate_and_preserves_committed_prefix_on_disk() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("plugins");
    std::fs::create_dir(&path).unwrap();
    for (id, action) in [("first", "continue"), ("second", "abort")] {
        std::fs::write(path.join(format!("{id}.js")),format!(r#"// @plugin {id}
// @api 1
// @capabilities before_finish
oven.on("before_finish", async function() {{ return {{action:"{action}", reason:"stop here", instruction:"retry"}} }})"#)).unwrap();
    }
    let session = Session::open(&tmp.path().join("sessions"), "abort")
        .await
        .unwrap();
    let open = |agents| {
        spawn_runtime(
            AppId::next(),
            agents,
            Some(session.clone()),
            tmp.path().into(),
            AppConfig::default(),
            Some(tmp.path().join("config.toml")),
        )
    };
    let app = open(agent_from(Box::new(WindowedProvider::new(
        100000,
        vec![response_with_usage("rejected_candidate", 123, 45)],
    ))));
    wait_state(&app, |s| s.plugins.len() == 2).await;
    for p in app.state().plugins.iter() {
        app.prompt(&format!("/plugins enable {} {}", p.id, &p.digest[..12]))
            .await
            .unwrap();
    }
    let mut events = app.subscribe();
    assert!(
        app.prompt("keep_prompt")
            .await
            .unwrap_err()
            .to_string()
            .contains("stop here")
    );
    app.shutdown().await;
    let mut stats = crate::trace::TraceStats::default();
    while let Ok(e) = events.try_recv() {
        if let AppEventKind::Agent(env) = &e.kind {
            stats.count(&env.event);
        }
    }
    assert_eq!(
        (stats.input, stats.output, stats.failed_turns),
        (123, 45, 1)
    );
    assert_eq!(app.last_turn_usage(), Usage::default());
    let saved = session.load_records().await.unwrap();
    let text = format!("{saved:?}");
    assert!(
        text.contains("keep_prompt") && !text.contains("rejected_candidate"),
        "{text}"
    );
    std::fs::remove_file(path.join("first.js")).unwrap();
    let mut agents = agent_from(Box::new(WindowedProvider::new(100000, vec![])));
    agents.main.restore_history(saved);
    let reopened = open(agents).ready().await.unwrap();
    assert_eq!(reopened.last_turn_usage(), Usage::default());
    assert!(
        reopened
            .state()
            .plugin_notice
            .as_deref()
            .is_some_and(|n| n.contains("first"))
    );
    reopened.shutdown().await;
}

#[tokio::test]
async fn js_queued_commands_run_once_unless_disabled_while_waiting() {
    for disable in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("plugins");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(
            dir.join("queued.js"),
            r#"// @plugin queued
// @api 1
// @capabilities command, notify
let calls = 0
oven.registerCommand({name:"queued",run:async function() {
    calls = calls + 1
    oven.notify(String(calls))
    return "from_plugin"
}})"#,
        )
        .unwrap();
        let (release, provider) = block_once("blocked", "done");
        let app = spawn_runtime(
            AppId::next(),
            agent_from(Box::new(provider)),
            None,
            tmp.path().into(),
            AppConfig::default(),
            Some(tmp.path().join("config.toml")),
        )
        .ready()
        .await
        .unwrap();
        let digest = app.state().plugins[0].digest.clone();
        app.prompt(&format!("/plugins enable queued {}", &digest[..12]))
            .await
            .unwrap();
        app.submit(app.classify("busy")).await.unwrap();
        wait_state(&app, |s| !s.levels.phase.is_idle()).await;
        let mut events = app.subscribe();
        let input = app.classify("/queued");
        let CommandResult::Submitted(queued) = app
            .apply(Command::Submit {
                input: input.clone(),
            })
            .await
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(
            app.apply(Command::Withdraw { id: queued.id })
                .await
                .unwrap(),
            CommandResult::Withdrawn(input.clone())
        );
        app.submit(input).await.unwrap();
        if disable {
            let CommandResult::Submitted(action) = app
                .apply(Command::Submit {
                    input: app.classify("/plugins disable queued"),
                })
                .await
                .unwrap()
            else {
                panic!()
            };
            assert_eq!(
                app.apply(Command::Withdraw { id: action.id })
                    .await
                    .unwrap(),
                CommandResult::Refused
            );
        }
        assert!(app.state().plugin_notice.is_none());
        drop(release);
        wait_state(&app, |s| {
            s.levels.phase.is_idle()
                && if disable {
                    s.plugins[0].generation.is_none()
                } else {
                    format!("{:?}", s.history).contains("from_plugin")
                }
        })
        .await;
        let mut starts = 0;
        while let Ok(event) = events.try_recv() {
            if let AppEventKind::InputStarted(queued) = &event.kind {
                assert!(matches!(&queued.input, Input::Slash { name, .. } if name == "queued"));
                starts += 1;
            }
        }
        assert_eq!(starts, usize::from(!disable));
        let state = app.state();
        assert_eq!(
            state.plugin_notice.as_deref().map(String::as_str),
            (!disable).then_some("1")
        );
        assert!(!format!("{:?}", state.history).contains("/queued"));
        app.shutdown().await;
    }
}

#[tokio::test]
async fn js_diagnostics_and_registration_failure_are_visible_after_startup() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("plugins");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("bad.js"), "// @api 42\nerror('unreachable')").unwrap();
    std::fs::write(
        dir.join("duplicate.js"),
        r#"// @plugin duplicate
// @api 1
// @capabilities command, prompt
oven.registerCommand({name:"partial", run:async function() { return "partial" }})
oven.registerPrompt({name:"clear", template:"cannot replace a builtin"})"#,
    )
    .unwrap();
    let app = spawn_runtime(
        AppId::next(),
        agent_from(Box::new(MockProvider::new(vec![]))),
        None,
        tmp.path().into(),
        AppConfig::default(),
        Some(tmp.path().join("config.toml")),
    )
    .ready()
    .await
    .unwrap();
    assert!(app.state().plugin_notice.is_some());
    assert!(app.prompt("/plugins").await.unwrap().contains("bad.js"));
    let digest = app.state().plugins[0].digest.clone();
    assert!(
        app.prompt(&format!("/plugins enable duplicate {}", &digest[..12]))
            .await
            .is_err()
    );
    assert!(
        app.state().plugins[0]
            .error
            .as_deref()
            .unwrap()
            .contains("/clear")
    );
    assert!(
        !app.slash_commands()
            .iter()
            .any(|(name, _)| name == "partial")
    );
    assert!(!tmp.path().join("plugin-grants").join(digest).exists());
    app.shutdown().await;
}

#[tokio::test]
async fn js_state_survives_compaction_and_resets_on_clear_and_new_session() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("plugins");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(
        dir.join("state.js"),
        r#"// @plugin state
// @api 1
// @capabilities command, notify
oven.registerCommand({name:"counter",run:async function(ctx) {
    let state=ctx.session.state
    state.n=(state.n || 0)+1
    oven.notify(String(state.n))
    return "counted"
}})"#,
    )
    .unwrap();
    let open = |id| {
        spawn_runtime(
            AppId::next(),
            agent_from(Box::new(MockProvider::new(vec![
                text_response("one"),
                text_response("summary"),
                text_response("two"),
                text_response("fresh"),
            ]))),
            Some(id),
            tmp.path().into(),
            AppConfig::default(),
            Some(tmp.path().join("config.toml")),
        )
    };
    let sessions = tmp.path().join("sessions");
    let app = open(Session::open(&sessions, "first").await.unwrap())
        .ready()
        .await
        .unwrap();
    let digest = app.state().plugins[0].digest.clone();
    app.prompt(&format!("/plugins enable state {}", &digest[..12]))
        .await
        .unwrap();
    let generation = app.state().plugins[0].generation;
    app.prompt("/counter").await.unwrap();
    assert_eq!(app.state().plugin_notice.as_deref().unwrap(), "1");
    app.prompt("/compact").await.unwrap();
    assert_eq!(app.session_id().as_deref(), Some("first"));
    assert_eq!(app.state().plugins[0].generation, generation);
    app.prompt("/counter").await.unwrap();
    assert_eq!(app.state().plugin_notice.as_deref().unwrap(), "2");
    let other = open(Session::open(&sessions, "other").await.unwrap())
        .ready()
        .await
        .unwrap();
    other.prompt("/counter").await.unwrap();
    assert_eq!(other.state().plugin_notice.as_deref().unwrap(), "1");
    other.shutdown().await;
    app.prompt("/clear").await.unwrap();
    assert_ne!(app.state().plugins[0].generation, generation);
    app.prompt("/counter").await.unwrap();
    assert_eq!(app.state().plugin_notice.as_deref().unwrap(), "1");
    app.shutdown().await;
}

#[tokio::test]
async fn js_headless_budget_keeps_intermediate_reply_without_starting_next_step() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("plugins");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(
        dir.join("review.js"),
        r#"// @plugin review
// @api 1
// @capabilities before_finish
oven.on("before_finish",async function() { return {action:"continue",instruction:"again"} })"#,
    )
    .unwrap();
    let session = Session::open(&tmp.path().join("sessions"), "budget")
        .await
        .unwrap();
    let app = spawn_runtime(
        AppId::next(),
        agent_from(Box::new(MockProvider::new(vec![text_response(
            "committed_review",
        )]))),
        Some(session.clone()),
        tmp.path().into(),
        AppConfig {
            max_iters: 1,
            ..Default::default()
        },
        Some(tmp.path().join("config.toml")),
    )
    .ready()
    .await
    .unwrap();
    let digest = app.state().plugins[0].digest.clone();
    app.prompt(&format!("/plugins enable review {}", &digest[..12]))
        .await
        .unwrap();
    let error = app.prompt("start").await.unwrap_err();
    assert!(error.to_string().contains(oven_proto::MAX_ITERS_EXCEEDED));
    app.shutdown().await;
    let saved = std::fs::read_to_string(session.path()).unwrap();
    assert_eq!(saved.matches("committed_review").count(), 1);
    assert!(!saved.contains("again"));
}

#[tokio::test]
async fn failed_step_filters_stop_loop_before_the_next_model_request() {
    for hook in ["before_step", "build_context"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::create_dir(root.join("plugins")).unwrap();
        std::fs::write(
            root.join("plugins/check.js"),
            format!(
                r#"// @plugin check
// @api 1
// @capabilities {hook}
oven.on("{hook}", async function(ctx) {{
    if (ctx.index == 2) {{ throw Error("filter failed") }}
}})"#
            ),
        )
        .unwrap();
        let provider =
            MockProvider::new(vec![text_response("implemented"), text_response("unused")]);
        let app = plugin_app(root, root, agent_from(Box::new(provider))).await;
        let error = app.prompt("/loop verify").await.unwrap_err();
        assert!(error.to_string().contains("filter failed"), "{error}");
        assert_eq!(app.prompt("next").await.unwrap(), "unused");
        app.shutdown().await;
    }
}

#[tokio::test]
async fn bundled_loop_without_plugins() {
    let tmp = tempfile::tempdir().unwrap();
    let provider = MockProvider::new(vec![
        text_response("implemented"),
        text_response("All checks passed."),
        text_response("ordinary"),
    ]);
    let app = spawn_app(&AppBuilder::legacy_fixture(tmp.path()), Box::new(provider)).await;
    assert!(app.state().plugins.is_empty());
    assert_eq!(
        app.prompt("/loop verify").await.unwrap(),
        "All checks passed."
    );
    assert_eq!(app.prompt("next").await.unwrap(), "ordinary");
    app.shutdown().await;
}

#[tokio::test]
async fn js_loop_can_reach_a_fourth_cycle_with_review_only_retry_tools() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("plugins");
    std::fs::create_dir(&dir).unwrap();
    let legacy = oven_js::command_source("loop").unwrap();
    std::fs::write(dir.join("loop.js"), legacy).unwrap();
    std::fs::write(
        dir.join("probe.js"),
        r#"// @plugin probe
// @api 1
// @capabilities tool
oven.registerTool({name:"probe",description:"probe",parameters:{type:"object"},
    execute:async function() { return "probe evidence" }})"#,
    )
    .unwrap();
    let probe = |id| tool_response(id, "probe", serde_json::json!({}));
    let retry =
        |id, action: &str| tool_response(id, "loop_retry", serde_json::json!({"action": action}));
    let captured = Arc::new(Mutex::new(Vec::new()));
    let mut provider = WindowedProvider::new(
        100000,
        vec![
            probe("p1"),
            text_response("implementation"),
            retry("r1", "补充中文回归测试"),
            probe("p2"),
            text_response("tested"),
            retry("r2", "Fix repeated input"),
            probe("p3"),
            text_response("fixed"),
            retry("r3", "Check punctuation"),
            probe("p4"),
            text_response("checked"),
            text_response("All checks passed."),
            text_response("ordinary"),
        ],
    );
    provider.image_requests = Some(captured.clone());
    let app = spawn_runtime(
        AppId::next(),
        agent_from(Box::new(provider)),
        None,
        tmp.path().into(),
        AppConfig::default(),
        Some(tmp.path().join("config.toml")),
    )
    .ready()
    .await
    .unwrap();
    assert_eq!(app.state().plugins.len(), 1);
    app.prompt("/plugins reload").await.unwrap();
    assert_eq!(app.state().plugins.len(), 1);
    assert_eq!(
        std::fs::read_to_string(dir.join("loop.js")).unwrap(),
        legacy
    );
    for p in app.state().plugins.iter() {
        app.prompt(&format!("/plugins enable {} {}", p.id, &p.digest[..12]))
            .await
            .unwrap();
    }
    assert!(
        app.prompt("/loop")
            .await
            .unwrap_err()
            .to_string()
            .contains("Usage: /loop")
    );
    assert_eq!(
        app.prompt("/loop 修复中文输入").await.unwrap(),
        "All checks passed."
    );
    assert_eq!(app.prompt("normal").await.unwrap(), "ordinary");
    {
        let reqs = captured.lock().unwrap();
        assert_eq!(reqs.len(), 13);
        for (i, req) in reqs[..12].iter().enumerate() {
            let messages = format!("{:?}", req.messages);
            assert!(messages.contains(&format!("Change cycle {}.", i / 3 + 1)));
            assert_eq!(messages.matches("修复中文输入").count(), 1);
            assert!(
                !req.system
                    .as_deref()
                    .unwrap_or_default()
                    .contains("修复中文输入")
            );
            let review = i % 3 == 2;
            assert_eq!(req.tools.iter().any(|t| t.name == "probe"), !review);
            assert_eq!(req.tools.iter().any(|t| t.name == "loop_retry"), review);
        }
        assert!(format!("{:?}", reqs[1].messages).contains("probe evidence"));
        assert!(format!("{:?}", reqs[3].messages).contains("补充中文回归测试"));
        assert!(!format!("{:?}", reqs[12].messages).contains("Change cycle"));
        assert!(!reqs[12].tools.iter().any(|t| t.name == "loop_retry"));
        assert!(reqs[12].tools.iter().any(|t| t.name == "probe"));
    }
    app.shutdown().await;
}

#[tokio::test]
async fn bundled_loop_stops_on_stalled_retries_and_ignores_arrows_in_prose() {
    let tmp = tempfile::tempdir().unwrap();
    let captured = Arc::new(Mutex::new(Vec::new()));
    let retry =
        |id, action: &str| tool_response(id, "loop_retry", serde_json::json!({"action": action}));
    let mut provider = WindowedProvider::new(
        100000,
        vec![
            text_response("one"),
            retry("r1", "Check tests"),
            text_response("nothing changed"),
            text_response("No tools ran."),
            text_response("two"),
            retry("r2", "Check tests"),
            tool_response("find", "glob", serde_json::json!({"pattern":"*.rs"})),
            text_response("looked"),
            retry("r3", "  check  TESTS  "),
            text_response("Same gap remains."),
            text_response("three"),
            text_response("Example:\n↻ Add a test."),
        ],
    );
    provider.image_requests = Some(captured.clone());
    let app = spawn_app(&AppBuilder::legacy_fixture(tmp.path()), Box::new(provider)).await;
    assert_eq!(app.prompt("/loop idle").await.unwrap(), "No tools ran.");
    assert_eq!(
        app.prompt("/loop repeat").await.unwrap(),
        "Same gap remains."
    );
    assert_eq!(
        app.prompt("/loop quoted").await.unwrap(),
        "Example:\n↻ Add a test."
    );
    {
        let reqs = captured.lock().unwrap();
        assert_eq!(reqs.len(), 12);
        for (index, reason) in [
            (3, "no successful tool calls"),
            (9, "same fix was requested twice"),
        ] {
            assert!(reqs[index].tools.is_empty());
            assert!(format!("{:?}", reqs[index].messages).contains(reason));
        }
    }
    app.shutdown().await;
}

#[tokio::test]
async fn bundled_loop_cannot_override_a_mode_tool_filter() {
    let tmp = tempfile::tempdir().unwrap();
    let mut config = AppConfig::default();
    config.runtime.defaults = Some(false);
    config.runtime.js = Some(
        r#"
        oven.setCommands(["loop"])
        oven.setTools(["file_read"])
        oven.registerMode({name:"restricted", tools:["file_read"]})
    "#
        .into(),
    );
    let captured = Arc::new(Mutex::new(Vec::new()));
    let mut provider = WindowedProvider::new(
        100000,
        vec![
            text_response("implemented"),
            tool_response(
                "forbidden",
                "loop_retry",
                serde_json::json!({"action":"try again"}),
            ),
            text_response("Retry unavailable."),
        ],
    );
    provider.image_requests = Some(captured.clone());
    let builder = AppBuilder::legacy_fixture(tmp.path())
        .with_config(config)
        .await;
    let app = spawn_app(&builder, Box::new(provider)).await;
    assert_eq!(
        app.prompt("/loop verify").await.unwrap(),
        "Retry unavailable."
    );
    app.shutdown().await;
    let reqs = captured.lock().unwrap();
    assert_eq!(reqs.len(), 3);
    for req in reqs.iter() {
        assert_eq!(req.tools.len(), 1);
        assert_eq!(req.tools[0].name, "file_read");
    }
    assert!(format!("{:?}", reqs[2].messages).contains("Change cycle 1."));
}

#[tokio::test]
async fn bundled_loop_respects_the_turn_budget_and_cancellation() {
    let tmp = tempfile::tempdir().unwrap();
    let builder = AppBuilder::legacy_fixture(tmp.path())
        .with_config(AppConfig {
            max_iters: 2,
            ..Default::default()
        })
        .await;
    let provider = MockProvider::new(vec![
        text_response("implemented"),
        tool_response(
            "retry",
            "loop_retry",
            serde_json::json!({"action":"Verify tests"}),
        ),
        text_response("ordinary"),
    ]);
    let app = spawn_app(&builder, Box::new(provider)).await;
    let error = app.prompt("/loop verify").await.unwrap_err();
    assert!(error.to_string().contains(oven_proto::MAX_ITERS_EXCEEDED));
    assert!(app.state().plugin_status.is_empty());
    assert_eq!(app.prompt("next").await.unwrap(), "ordinary");
    app.shutdown().await;

    let (release, provider) = block_once("blocked", "late");
    let app = spawn_app(&builder, Box::new(provider)).await;
    app.submit(app.classify("/loop cancel")).await.unwrap();
    wait_state(&app, |s| s.plugin_status.contains_key("loop")).await;
    assert_eq!(app.state().plugin_status["loop"], "Implement 1");
    assert_eq!(
        app.state().plugin_progress["loop"],
        oven_proto::PluginProgress {
            current: 1,
            total: 2,
            detail: None,
        }
    );
    app.cancel(app.state().levels.phase.turn_id().unwrap());
    wait_state(&app, |s| {
        s.levels.phase.is_idle() && s.plugin_status.is_empty()
    })
    .await;
    assert!(app.state().plugin_progress.is_empty());
    drop(release);
    app.shutdown().await;
}

async fn plugin_app(home: &Path, root: &Path, agents: AppAgents) -> App {
    let app = spawn_runtime(
        AppId::next(),
        agents,
        None,
        root.into(),
        AppConfig::default(),
        Some(home.join("config.toml")),
    )
    .ready()
    .await
    .unwrap();
    assert!(!app.state().plugins.is_empty());
    for p in app
        .state()
        .plugins
        .iter()
        .filter(|p| p.generation.is_none())
    {
        app.prompt(format!("/plugins enable {} {}", p.id, &p.digest[..12]))
            .await
            .unwrap();
    }
    app
}

#[tokio::test]
async fn js_host_delegates_only_step_reads_and_respects_tool_gates() {
    use crate::capabilities::compat::{FileReadTool, GlobTool, GrepTool};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dir = root.join("plugins");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(root.join("note.txt"), "evidence").unwrap();
    std::fs::write(
        dir.join("gate.js"),
        r#"// @plugin gate
// @api 1
// @capabilities before_tool_call, before_step
oven.on("before_step", async function(ctx) {
    if (ctx.index == 2) { return {tools:["reader","file_read"]} }
})
oven.on("before_tool_call",async function(ctx) {
    if (ctx.name=="file_read" && ctx.args.path=="blocked.txt") {
        return {block:true,reason:"gated"}
    }
})"#,
    )
    .unwrap();
    std::fs::write(dir.join("reader.js"),r#"// @plugin reader
// @api 1
// @capabilities call_tool, fs, search, tool, before_step, after_step, emit
oven.on("before_step", async function(ctx) {
    if (ctx.index == 2) { return {tools:["reader","glob"]} }
})
oven.registerTool({name:"reader",parameters:{type:"object"},execute:async function() {
    let read = (await oven.callTool("file_read",{path:"note.txt"}))
    let blocked = (await oven.callTool("file_read",{path:"blocked.txt"}))
    let recursive = (await oven.callTool("reader",{}))
    let write = (await oven.callTool("file_write",{}))
    let found = (await oven.callTool("glob",{pattern:"*.txt"}))
    let grep = (await oven.callTool("grep",{pattern:"evidence",include:"*.txt"}))
    if (read.ok) {
        check((await oven.fs.read("note.txt",{limit:1})).lines[0]=="evidence")
        check((await oven.fs.stat("note.txt")).bytes==8)
        check((await oven.fs.list(".")).length>=2)
        check((await oven.search.glob("*.txt")).matches[0]=="note.txt")
        check((await oven.search.grep("evidence",{include:"*.txt"})).matches[0].line==1)
        check(oven.fs.write==undefined && oven.process==undefined)
    }
    (await oven.emit("read",{read:read,blocked:blocked,recursive:recursive.ok,write:write.ok,found:found.ok,grep:grep.ok}))
    return read
}})
oven.on("after_step",async function(ctx) {
    await oven.emit("step",{index:ctx.index,ok:(await oven.callTool("file_read",{path:"note.txt"})).ok})
})
function check(ok){ if(!ok) throw Error("assertion failed"); }
"#).unwrap();
    let mut router = Router::new();
    router.register(Box::new(WindowedProvider::new(
        100000,
        vec![
            tool_response("r1", "reader", serde_json::json!({})),
            tool_response("r2", "reader", serde_json::json!({})),
            text_response("done"),
        ],
    )));
    let agent = Agent::new(
        router,
        vec![
            Arc::new(FileReadTool::new(root)),
            Arc::new(GlobTool::new(root)),
            Arc::new(GrepTool::new(root)),
        ],
    );
    let app = plugin_app(root, root, agents_from(agent)).await;
    let mut events = app.subscribe();
    assert_eq!(app.prompt("read").await.unwrap(), "done");
    let mut reads = vec![];
    let mut steps = vec![];
    let mut turn = None;
    while let Ok(event) = events.try_recv() {
        if let AppEventKind::Plugin {
            plugin_id,
            turn_id,
            name,
            data,
        } = &event.kind
        {
            assert_eq!(plugin_id, "reader");
            assert_eq!(*turn.get_or_insert(turn_id.unwrap()), turn_id.unwrap());
            match name.as_str() {
                "read" => reads.push(data.clone()),
                "step" => steps.push(data["ok"].as_bool().unwrap()),
                _ => panic!(),
            }
        }
    }
    assert_eq!(steps, vec![true, false, true]);
    assert_eq!(reads.len(), 2, "{reads:?}");
    assert!(
        reads[0]["read"]["output"]
            .as_str()
            .unwrap()
            .contains("evidence")
    );
    assert_eq!(reads[0]["blocked"]["error"], "gated");
    for key in ["found", "grep"] {
        assert_eq!(reads[0][key], true);
    }
    for key in ["recursive", "write"] {
        assert_eq!(reads[0][key], false);
    }
    assert_eq!(reads[1]["read"]["ok"], false);
    assert_eq!(reads[1]["found"], false);
    app.shutdown().await;
}

#[tokio::test]
async fn plugin_storage_commands_work_while_disabled_and_respect_scope() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let dir = home.join("plugins");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(
        dir.join("counter.js"),
        r#"// @plugin counter
// @api 1
// @capabilities command, kv, kv_global, notify
oven.registerCommand({name:"countit", async run(ctx, arg) {
  const local = oven.kv, global = local.global;
  if (arg === "reset") {
    await local.clear();
    if ((await local.keys()).length) throw Error("clear failed");
  }
  await local.set("z", "private-value");
  const n = await local.increment("count");
  const total = await global.increment("visits", 2);
  if ((await local.keys()).join(",") !== "count,z") throw Error("bad keys");
  if ((await global.get("visits")) !== total) throw Error("bad global counter");
  oven.notify(n + "/" + total);
  return "ok";
}});
"#,
    )
    .unwrap();
    for (project, arg, counts) in [("a", "", "1/2"), ("b", "", "1/4"), ("a", "reset", "1/6")] {
        let root = home.join(project);
        std::fs::create_dir_all(&root).unwrap();
        let app = plugin_app(
            home,
            &root,
            agent_from(Box::new(MockProvider::new(vec![text_response("ok")]))),
        )
        .await;
        app.prompt(format!("/countit {arg}")).await.unwrap();
        assert_eq!(app.state().plugin_notice.as_deref().unwrap(), counts);
        if arg == "reset" {
            app.prompt("/plugins disable counter").await.unwrap();
            assert!(
                app.prompt("/plugins storage counter clear extra")
                    .await
                    .is_err()
            );
            assert!(app.prompt("/plugins storage missing clear").await.is_err());
            app.prompt("/plugins storage counter").await.unwrap();
            let review = app.state().plugin_review.unwrap();
            assert!(review.text.contains("count, z"));
            assert!(!review.text.contains("private-value"));
            assert!(review.action.is_none());
            app.prompt("/plugins storage counter clear").await.unwrap();
            app.prompt("/plugins storage counter").await.unwrap();
            assert!(app.state().plugin_review.unwrap().text.contains("0 keys"));
            app.prompt("/plugins storage counter global").await.unwrap();
            assert!(app.state().plugin_review.unwrap().text.contains("visits"));
            app.prompt("/plugins storage counter global clear")
                .await
                .unwrap();
            app.prompt("/plugins storage counter global").await.unwrap();
            assert!(app.state().plugin_review.unwrap().text.contains("0 keys"));
            assert!(app.state().plugins[0].generation.is_none());
        }
        app.shutdown().await;
    }
}

#[tokio::test]
async fn js_host_storage_survives_reopen_and_is_scoped_to_project_and_plugin() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let dir = home.join("plugins");
    std::fs::create_dir(&dir).unwrap();
    for id in ["one", "two"] {
        let src = r#"// @plugin ID
// @api 1
// @capabilities kv, command, notify
check(!oven.callTool && !oven.status && !oven.emit && !oven.kv.global)
oven.registerCommand({name:"ID",run:async function(ctx,args) {
    let saved=(await oven.kv.get("visits"))
    if (saved) { check(saved.empty==null) }
    let count=(saved && saved.count || 0)+1;
    (await oven.kv.set("visits",{count:count,empty:null}))
    if (args=="delete") {
        (await oven.kv.delete("visits"))
        check((await oven.kv.get("visits"))==null)
    }
    oven.notify(String(count))
    return "test"
}})
function check(ok){ if(!ok) throw Error("assertion failed"); }
"#;
        std::fs::write(dir.join(format!("{id}.js")), src.replace("ID", id)).unwrap();
    }
    for (project, command, count) in [
        ("a", "/one", "1"),
        ("a", "/one", "2"),
        ("a", "/two", "1"),
        ("b", "/one", "1"),
        ("a", "/one delete", "3"),
        ("a", "/one", "1"),
    ] {
        let root = home.join(project);
        std::fs::create_dir_all(&root).unwrap();
        let app = plugin_app(
            home,
            &root,
            agent_from(Box::new(WindowedProvider::new(
                100000,
                vec![text_response("ok")],
            ))),
        )
        .await;
        app.prompt(command).await.unwrap();
        assert_eq!(app.state().plugin_notice.as_deref().unwrap(), count);
        app.shutdown().await;
    }
}

#[tokio::test]
async fn js_workflow_status_clears_on_finish_cancel_and_disable() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let dir = home.join("plugins");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(
        dir.join("stage.js"),
        r#"// @plugin stage
// @api 1
// @capabilities status, before_step
oven.on("before_step",async function() {
  await oven.status({text:"Review 1/3", current:1, total:3, detail:"Confirm results"});
})"#,
    )
    .unwrap();
    for action in ["finish", "cancel", "disable"] {
        let (release, provider) = block_once("stage", "done");
        let app = plugin_app(home, home, agent_from(Box::new(provider))).await;
        app.submit(app.classify("work")).await.unwrap();
        wait_state(&app, |s| !s.plugin_status.is_empty()).await;
        assert_eq!(
            app.state().plugin_progress["stage"].detail.as_deref(),
            Some("Confirm results")
        );
        assert_eq!(
            oven_proto::workflow_label(&app.state().plugin_status),
            "stage · Review 1/3"
        );
        match action {
            "cancel" => app.cancel(app.state().levels.phase.turn_id().unwrap()),
            "disable" => {
                app.submit(app.classify("/plugins disable stage"))
                    .await
                    .unwrap();
            }
            _ => {}
        }
        if action != "finish" {
            wait_state(&app, |s| s.plugin_status.is_empty()).await;
            assert!(app.state().plugin_progress.is_empty());
        }
        drop(release);
        wait_state(&app, |s| {
            s.levels.phase.is_idle() && s.plugin_status.is_empty()
        })
        .await;
        assert!(app.state().plugin_progress.is_empty());
        app.shutdown().await;
    }
}

#[tokio::test]
async fn plugin_backend_runs_without_js_and_has_separate_approvals() {
    use oven_plugin::{Host, Instance, Manifest, Registration, Runtime as Backend};
    use serde_json::{Value, json};
    #[derive(Debug)]
    struct Fixture {
        manifest: Manifest,
        commands: Vec<Registration>,
        disabled: AtomicBool,
    }

    #[async_trait]
    impl Instance for Fixture {
        fn manifest(&self) -> &Manifest {
            &self.manifest
        }
        fn registrations(&self) -> &[Registration] {
            &self.commands
        }
        fn active(&self) -> bool {
            !self.disabled.load(Ordering::Relaxed)
        }
        fn disable(&self) {
            self.disabled.store(true, Ordering::Relaxed);
        }
        fn release_turn(&self) {}
        async fn invoke(
            &self,
            key: &str,
            _: Value,
            args: Value,
            host: &dyn Host,
        ) -> oven_plugin::Result<Value> {
            assert_eq!(key, "command:fixture");
            if args == "panic" {
                panic!("fixture worker failed");
            }
            assert!(
                host.request(oven_plugin::Request::Get("undeclared".into()))
                    .await
                    .is_err()
            );
            assert!(
                host.request(oven_plugin::Request::GlobalKv(oven_plugin::Kv::Clear))
                    .await
                    .is_err()
            );
            host.request(oven_plugin::Request::Emit("invoked".into(), args.clone()))
                .await?;
            Ok(json!({"user_input":args}))
        }
    }
    struct TestRuntime(&'static str);
    #[async_trait]
    impl Backend for TestRuntime {
        fn id(&self) -> &'static str {
            self.0
        }
        fn supports(&self, path: &Path) -> bool {
            path.extension().is_some_and(|e| e == "fixture")
        }
        fn snapshot(&self, path: &Path) -> oven_plugin::Result<(Manifest, String)> {
            Ok((fixture_manifest(), std::fs::read_to_string(path).unwrap()))
        }
        async fn load(
            &self,
            source: String,
            _: Box<dyn Fn(String) + Send>,
        ) -> oven_plugin::Result<Arc<dyn Instance>> {
            assert_eq!(source, "fixture source");
            Ok(Arc::new(Fixture {
                manifest: fixture_manifest(),
                commands: vec![Registration {
                    panel: None,
                    subcommands: vec![],
                    command_only: false,
                    exposure: "auto".into(),
                    keywords: vec![],
                    kind: "command".into(),
                    name: "fixture".into(),
                    description: String::new(),
                    parameters: Value::Null,
                }],
                disabled: AtomicBool::new(false),
            }))
        }
    }
    fn fixture_manifest() -> Manifest {
        Manifest {
            id: "fixture".into(),
            capabilities: ["command".into(), "emit".into()].into(),
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    std::fs::create_dir(home.join("plugins")).unwrap();
    std::fs::write(home.join("plugins/demo.fixture"), "fixture source").unwrap();
    for (id, approved) in [("first", false), ("second", false), ("first", true)] {
        let agents = AppBuilder::legacy_fixture(home)
            .with_plugin_runtime(Arc::new(TestRuntime(id)))
            .build_agent_with_provider(Box::new(WindowedProvider::new(
                100000,
                vec![text_response("answer"), text_response("still running")],
            )))
            .await
            .unwrap();
        let app = spawn_runtime(
            AppId::next(),
            agents,
            None,
            home.into(),
            AppConfig::default(),
            Some(home.join("config.toml")),
        )
        .ready()
        .await
        .unwrap();
        let plugins = app.state().plugins;
        assert_eq!(plugins[0].generation.is_some(), approved);
        if !approved {
            app.prompt(format!(
                "/plugins enable fixture {}",
                &plugins[0].digest[..12]
            ))
            .await
            .unwrap();
        }
        let mut events = app.subscribe();
        assert_eq!(app.prompt("/fixture hello").await.unwrap(), "answer");
        assert!(std::iter::from_fn(||events.try_recv().ok()).any(|e|matches!(&e.kind,AppEventKind::Plugin{plugin_id,name,data,turn_id:Some(_)} if plugin_id=="fixture" && name=="invoked" && data=="hello")));
        let error = app.prompt("/fixture panic").await.unwrap_err();
        assert!(error.to_string().contains("panicked"), "{error}");
        assert!(app.state().plugins[0].generation.is_none());
        assert_eq!(app.prompt("hello").await.unwrap(), "still running");
        app.shutdown().await;
    }
}

#[tokio::test]
async fn runtime_profile_bare_has_no_prompt_tools_or_roles() {
    let tmp = tempfile::tempdir().unwrap();
    let builder = AppBuilder::new(tmp.path())
        .with_config(toml::from_str("[runtime]\ndefaults=false").unwrap())
        .await;
    let captured = Arc::new(Mutex::new(vec![]));
    let mut provider = WindowedProvider::new(100000, vec![text_response("done")]);
    provider.image_requests = Some(captured.clone());
    let agents = builder
        .build_agent_with_provider(Box::new(provider))
        .await
        .unwrap();
    assert!(agents.subagents.role_specs().is_empty());
    let app = spawn_runtime(
        AppId::next(),
        agents,
        None,
        tmp.path().into(),
        builder.config().clone(),
        None,
    );
    assert_eq!(app.prompt("test").await.unwrap(), "done");
    assert_eq!(&*app.state().modes, &[AgentMode::Agent]);
    assert!(app.set_mode(AgentMode::Plan).await.is_err());
    app.shutdown().await;
    let reqs = captured.lock().unwrap();
    assert!(reqs[0].tools.is_empty());
    assert!(reqs[0].system.is_none(), "{:?}", reqs[0].system);
}

#[tokio::test]
async fn disabling_last_declared_mode_does_not_restore_agent() {
    let tmp = tempfile::tempdir().unwrap();
    let mut cfg: AppConfig = toml::from_str(
        r#"
[runtime]
defaults=false
js="""
oven.setTools(["file_read","file_write"])
oven.registerMode({name:"review",tools:["file_read"]})
"""
"#,
    )
    .unwrap();
    let project = toml::from_str(
        r#"[modes]
disable=["review"]"#,
    )
    .unwrap();
    cfg.merge(project);
    let builder = AppBuilder::legacy_fixture(tmp.path())
        .with_config(cfg)
        .await;
    let result = builder
        .build_agent_with_provider(Box::new(MockProvider::new(vec![])))
        .await;
    assert!(matches!(result, Err(crate::AppError::Runtime(e)) if e.contains("no enabled modes")));
}

#[tokio::test]
async fn runtime_profile_mode_filters_request_and_execution() {
    let tmp = tempfile::tempdir().unwrap();
    let builder=AppBuilder::legacy_fixture(tmp.path()).with_config(toml::from_str(r#"
[runtime]
defaults=false
js='''
oven.setTools(["file_read","file_write","grep","task"])
oven.setPrompt({system:"custom system",main:"custom main"})
oven.registerMode({name:"review",instructions:"review carefully",tools:["file_read"]})
oven.registerMode({name:"work"})
oven.registerMode({name:"unused"})
oven.registerAgent({name:"auditor",description:"audit",read_only:true,tools:["file_read","file_write"],instructions:"audit files"})
oven.registerTool({name:"shell",execute:oven.process.run})
oven.registerTool({name:"file_read",execute:oven.fs.read, render:async function(data) { return "custom:" + data.lines[0] }})
'''
[tools]
disable=["grep"]
[modes]
disable=["unused"]
"#).unwrap()).await;
    let captured = Arc::new(Mutex::new(vec![]));
    std::fs::write(tmp.path().join("note"), "sample").unwrap();
    let mut provider = WindowedProvider::new(
        100000,
        vec![
            tool_response(
                "w",
                "file_write",
                serde_json::json!({"path":"changed","content":"bad"}),
            ),
            tool_response("r", "file_read", serde_json::json!({"path":"note"})),
            text_response("done"),
            text_response("again"),
        ],
    );
    provider.image_requests = Some(captured.clone());
    let app = spawn_app(&builder, Box::new(provider))
        .await
        .ready()
        .await
        .unwrap();
    assert_eq!(app.state().modes.len(), 2);
    assert_eq!(
        app.prompt("/mode").await.unwrap(),
        "Current mode: review · review, work"
    );
    assert_eq!(app.prompt("test").await.unwrap(), "done");
    assert!(!tmp.path().join("changed").exists());
    app.prompt("/mode work").await.unwrap();
    assert_eq!(app.state().levels.mode.label(), "work");
    assert_eq!(app.prompt("next").await.unwrap(), "again");
    app.shutdown().await;
    let reqs = captured.lock().unwrap();
    assert_eq!(reqs[0].tools.len(), 1);
    assert_eq!(reqs[0].tools[0].name, "file_read");
    let prompt = reqs[0].system.as_deref().unwrap();
    assert!(
        prompt.contains("custom main")
            && prompt.contains("custom system")
            && prompt.contains("review carefully"),
        "{prompt}"
    );
    assert!(format!("{:?}", reqs[2].messages).contains("custom:sample"));
    assert!(
        !reqs[3]
            .system
            .as_deref()
            .unwrap()
            .contains("review carefully")
    );
    let tools = &reqs[3].tools;
    assert!(tools.iter().any(|t| t.name == "shell"));
    assert!(
        tools
            .iter()
            .any(|t| t.name == "task" && format!("{t:?}").contains("auditor"))
    );
    assert!(!tools.iter().any(|t| t.name == "grep"));
}

#[tokio::test]
async fn blocked_checklist_write_does_not_change_state() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("plugins");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(
        dir.join("gate.js"),
        r#"// @plugin gate
// @api 1
// @capabilities before_tool_call
oven.on("before_tool_call",async function(ctx) {
    if (ctx.name=="todo_write") { return {block:true,reason:"blocked"} }
})"#,
    )
    .unwrap();
    let provider = WindowedProvider::new(
        100000,
        vec![
            tool_response(
                "w",
                "todo_write",
                serde_json::json!({"todos":[{"id":"1","content":"test","status":"pending"}]}),
            ),
            text_response("done"),
        ],
    );
    let agents = AppBuilder::legacy_fixture(tmp.path())
        .build_agent_with_provider(Box::new(provider))
        .await
        .unwrap();
    let app = plugin_app(tmp.path(), tmp.path(), agents).await;
    app.set_mode(AgentMode::Plan).await.unwrap();
    assert_eq!(app.prompt("test").await.unwrap(), "done");
    assert!(app.todos().is_empty());
    app.shutdown().await;
}

#[tokio::test]
async fn js_find_context_composes_host_primitives_without_call_tool() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dir = root.join("plugins");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(root.join("note.txt"), "skip\nbefore\nneedle\nafter\nskip").unwrap();
    std::fs::write(
        dir.join("find-context.js"),
        include_str!("../../../../examples/plugins/find-context.js"),
    )
    .unwrap();
    let captured = Arc::new(Mutex::new(vec![]));
    let mut provider = WindowedProvider::new(
        100000,
        vec![
            tool_response(
                "r",
                "find_context",
                serde_json::json!({"path":"note.txt","pattern":"needle","radius":1}),
            ),
            text_response("done"),
        ],
    );
    provider.image_requests = Some(captured.clone());
    let agents = AppBuilder::legacy_fixture(root)
        .with_config(toml::from_str("[runtime]\ndefaults=false").unwrap())
        .await
        .build_agent_with_provider(Box::new(provider))
        .await
        .unwrap();
    let app = plugin_app(root, root, agents).await;
    assert_eq!(app.prompt("find").await.unwrap(), "done");
    app.shutdown().await;
    let baseline = Arc::new(Mutex::new(vec![]));
    let mut provider = WindowedProvider::new(
        100000,
        vec![
            tool_response(
                "g",
                "grep",
                serde_json::json!({"pattern":"needle","path":"note.txt"}),
            ),
            tool_response(
                "r",
                "file_read",
                serde_json::json!({"path":"note.txt","offset":2,"limit":3}),
            ),
            text_response("done"),
        ],
    );
    provider.image_requests = Some(baseline.clone());
    let direct = spawn_app(&AppBuilder::legacy_fixture(root), Box::new(provider)).await;
    assert_eq!(direct.prompt("find").await.unwrap(), "done");
    direct.shutdown().await;
    let baseline = baseline.lock().unwrap();
    let reqs = captured.lock().unwrap();
    assert_eq!((reqs.len(), baseline.len()), (2, 3));
    let results = |r: &Request| {
        r.messages
            .iter()
            .filter(|m| m.role == Role::Tool)
            .map(|m| serde_json::to_string(m).unwrap())
            .collect::<String>()
    };
    let separate = results(&baseline[2]);
    let combined = results(&reqs[1]);
    for line in ["before", "needle", "after"] {
        assert!(separate.contains(line), "{separate}")
    }
    assert!(separate.len() > combined.len());
    eprintln!(
        "find_context {} result bytes, grep + file_read {} result bytes",
        combined.len(),
        separate.len()
    );
    assert_eq!(reqs[0].tools.len(), 1);
    assert_eq!(reqs[0].tools[0].name, "find_context");
    let messages = format!("{:?}", reqs[1].messages);
    for line in ["2: before", "> 3: needle", "4: after"] {
        assert!(messages.contains(line), "{messages}");
    }
    assert!(!messages.contains("skip"));
}

#[tokio::test]
async fn runtime_profile_shell_alias_keeps_ask_approval() {
    let tmp = tempfile::tempdir().unwrap();
    let builder = AppBuilder::legacy_fixture(tmp.path())
        .with_config(
            toml::from_str(
                r#"
[runtime]
js='oven.registerTool({name:"shell", execute:oven.process.run})'
"#,
            )
            .unwrap(),
        )
        .await;
    let provider = MockProvider::new(vec![
        tool_response(
            "w",
            "shell",
            serde_json::json!({"command":write_approved_command()}),
        ),
        text_response("done"),
    ]);
    let app = spawn_app(&builder, Box::new(provider)).await;
    app.set_mode(AgentMode::Ask).await.unwrap();
    app.submit(app.classify("run")).await.unwrap();
    wait_state(&app, |state| state.pending_request.is_some()).await;
    let Some((_, AgentEvent::Tool(ToolEvent::ApprovalRequested { request_id: id, .. }))) =
        app.state().pending_request.clone()
    else {
        panic!("expected approval")
    };
    assert!(!tmp.path().join(APPROVED_FILE).exists());
    app.respond(id, UserResponse::Approval(ApprovalDecision::Rejected))
        .await;
    wait_state(&app, |state| !state.levels.phase.is_active()).await;
    assert!(!tmp.path().join(APPROVED_FILE).exists());
    app.shutdown().await;
}

#[tokio::test]
async fn profile_executor_rechecks_each_actual_command_in_ask_mode() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg: AppConfig = toml::from_str(
        r#"
[runtime]
defaults=false
js='''
oven.registerMode({name:"ask"})
oven.registerTool({
    name:"inspect", description:"inspect", parameters:{type:"object"},
    operations:["process.run"],
    execute:async function() {
        (await oven.process.run("echo first"));
        (await oven.process.run("echo second > unapproved.txt"))
        return "ran both"
    },
})
'''
"#,
    )
    .unwrap();
    let builder = AppBuilder::legacy_fixture(tmp.path())
        .with_config(cfg)
        .await;
    let provider = MockProvider::new(vec![
        tool_response("call", "inspect", serde_json::json!({})),
        text_response("done"),
    ]);
    let app = spawn_app(&builder, Box::new(provider)).await;
    let mut events = app.subscribe();
    app.submit(app.classify("inspect")).await.unwrap();
    let mut previous = None;
    for (command, decision) in [
        ("echo first", ApprovalDecision::ConfirmHostOnce),
        ("echo second > unapproved.txt", ApprovalDecision::Rejected),
    ] {
        wait_state(&app,|s|matches!(&s.pending_request,Some((_,AgentEvent::Tool(ToolEvent::ApprovalRequested{request_id,..}))) if Some(*request_id)!=previous)).await;
        let Some((
            _,
            AgentEvent::Tool(ToolEvent::ApprovalRequested {
                request_id, view, ..
            }),
        )) = app.state().pending_request.clone()
        else {
            panic!("missing approval")
        };
        assert!(!view.summary.contains(command));
        let (request_id, view) = review_host(&app, request_id).await;
        assert_eq!(view.summary, format!("run {command}"));
        previous = Some(request_id);
        assert!(
            app.respond(request_id, UserResponse::Approval(decision))
                .await
        );
    }
    wait_state(&app, |s| !s.levels.phase.is_active()).await;
    assert!(!tmp.path().join("unapproved.txt").exists());
    let mut finished = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let AppEventKind::Agent(env) = &event.kind
            && let AgentEvent::Tool(ToolEvent::Finished { result, .. }) = &env.event
        {
            finished.push(result.clone());
        }
    }
    assert!(
        matches!(finished.as_slice(), [oven_proto::ToolResult::Rejected {reason}] if reason.contains("declined permission")),
        "{finished:?}"
    );
    app.shutdown().await;
}

#[tokio::test]
async fn policy_gate_checks_actual_path_inside_js_executor() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dir = root.join("plugins");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("gate.js"),r#"// @plugin gate
// @api 1
// @capabilities before_tool_call
oven.on("before_tool_call",async function(ctx) {
    if (ctx.name=="file_write" && ctx.args.path=="restricted") { return {block:true,reason:"restricted target"} }
})"#).unwrap();
    let cfg = toml::from_str(
        r#"
[runtime]
defaults=false
js='''
oven.registerTool({
    name:"save", parameters:{type:"object"}, operations:["fs.write"],
    execute:async function() { (await oven.fs.write("restricted","changed")); return "ok" },
})
'''
"#,
    )
    .unwrap();
    let captured = Arc::new(Mutex::new(vec![]));
    let mut provider = WindowedProvider::new(
        100000,
        vec![
            tool_response("w", "save", serde_json::json!({})),
            text_response("done"),
        ],
    );
    provider.image_requests = Some(captured.clone());
    let agents = AppBuilder::legacy_fixture(root)
        .with_config(cfg)
        .await
        .build_agent_with_provider(Box::new(provider))
        .await
        .unwrap();
    let app = plugin_app(root, root, agents).await;
    assert_eq!(app.prompt("save").await.unwrap(), "done");
    assert!(!root.join("restricted").exists());
    app.shutdown().await;
    assert!(format!("{:?}", captured.lock().unwrap()[1].messages).contains("restricted target"));
}

#[tokio::test]
async fn profile_composes_session_reads_without_default_tools() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let memory = root.join(".oven/memory");
    let skill = root.join(".oven/skills/local");
    std::fs::create_dir_all(&memory).unwrap();
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        memory.join("cargo.md"),
        "---\ntype: fact\ndescription: Cargo\n---\n\nprefer offline builds",
    )
    .unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: local\ndescription: tests\n---\n\nrun cargo test",
    )
    .unwrap();
    std::fs::write(root.join("note"), "workspace note").unwrap();
    let mut cfg = AppConfig::default();
    cfg.runtime.defaults = Some(false);
    cfg.runtime.js = Some(r#"
        oven.registerAgent({name:"review", read_only:true, description:"review", instructions:"review"})
        oven.registerTool({name:"summary", parameters:{type:"object"},
            operations:["fs.read","memory.list","memory.search","memory.read","skills.read","models.list","agent.reports"],
            execute:async function() {
                let scope = {scope:"workspace"}
                let hits = (await oven.memory.search("Cargo",scope))
                check(scope.query==undefined && scope.limit==undefined)
                let id = hits[0].id
                let page = (await oven.memory.list("workspace"))
                check(page.entries[0].id==id)
                check(Array.isArray((await oven.models.list())) && (await oven.agent.reports()).length==0)
                return (await oven.memory.read(id,scope)).body + (await oven.skills.read("local")) + (await oven.fs.read("note")).lines[0]
            }})

function check(ok){ if(!ok) throw Error("assertion failed"); }
"#.into());
    let mut builder = AppBuilder::legacy_fixture(root).with_config(cfg).await;
    builder.load_memory().await;
    let captured = Arc::new(Mutex::new(vec![]));
    let mut provider = WindowedProvider::new(
        100000,
        vec![
            tool_response("r", "summary", serde_json::json!({})),
            text_response("done"),
        ],
    );
    provider.image_requests = Some(captured.clone());
    let app = spawn_app(&builder, Box::new(provider)).await;
    assert_eq!(app.prompt("summary").await.unwrap(), "done");
    app.shutdown().await;
    let calls = captured.lock().unwrap();
    assert_eq!(calls[0].tools.len(), 1);
    assert_eq!(calls[0].tools[0].name, "summary");
    let history = format!("{:?}", calls[1].messages);
    for text in ["prefer offline builds", "run cargo test", "workspace note"] {
        assert!(history.contains(text), "{history}");
    }
}

#[tokio::test]
async fn discovery_js_reload_and_revocation() {
    use serde_json::json;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dir = root.join("plugins");
    std::fs::create_dir(&dir).unwrap();
    let script = dir.join("review.js");
    let source = r#"// @plugin review
// @api 1
// @capabilities tool, command, before_tool_call, before_step
oven.registerCommand({name:"review",run:async function(ctx,args) { return {user_input:args,prefer_tools:["git_log"]} }})
oven.on("before_step",async function(ctx) { return {prefer_tools:["git_log","secret"],tools:["git_log"]} })
oven.on("before_tool_call",async function(ctx) {
    return {block:ctx.name=="git_log" && ctx.args.n==3,reason:"blocked target"}
})
oven.registerTool({name:"secret",parameters:{type:"object"},execute:async function() { return "hidden" }})
oven.registerTool({name:"git_log", description:"Read commit history", exposure:"deferred", keywords:["提交记录","commits"],
    parameters:{type:"object",properties:{n:{type:"integer"}},required:["n"]},
    execute:async function(a) { return "version-one-"+a.n }})
"#;
    std::fs::write(&script, source).unwrap();
    let search = |id| tool_response(id, "tool_search", json!({"query":"提交记录"}));
    let invoke = |id, n| {
        tool_response(
            id,
            "tool_invoke",
            json!({"name":"git_log","arguments":{"n":n}}),
        )
    };
    let captured = Arc::new(Mutex::new(vec![]));
    let mut provider = WindowedProvider::new(
        100000,
        vec![
            search("s"),
            invoke("bad", json!("2")),
            invoke("deny", json!(3)),
            invoke("ok", json!(2)),
            text_response("done"),
            invoke("stale", json!(2)),
            search("s2"),
            invoke("new", json!("new")),
            text_response("updated"),
            invoke("revoked", json!("new")),
            text_response("disabled"),
        ],
    );
    provider.image_requests = Some(captured.clone());
    let agents = AppBuilder::legacy_fixture(root)
        .with_config(toml::from_str("[runtime]\ndefaults=false").unwrap())
        .await
        .build_agent_with_provider(Box::new(provider))
        .await
        .unwrap();
    let app = plugin_app(root, root, agents).await;
    assert_eq!(app.prompt("/review inspect").await.unwrap(), "done");
    std::fs::write(
        &script,
        source
            .replace("integer", "string")
            .replace("version-one", "version-two"),
    )
    .unwrap();
    app.prompt("/plugins reload").await.unwrap();
    app.prompt("/plugins inspect review").await.unwrap();
    let review = app.state().plugin_review.unwrap();
    app.prompt(format!("/plugins {}", review.action.as_ref().unwrap()))
        .await
        .unwrap();
    assert_eq!(app.prompt("again").await.unwrap(), "updated");
    app.prompt("/plugins disable review").await.unwrap();
    assert_eq!(app.prompt("one more").await.unwrap(), "disabled");
    app.shutdown().await;
    let requests = captured.lock().unwrap();
    let first = &requests[0];
    assert_eq!(
        first
            .tools
            .iter()
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>(),
        ["tool_search", "tool_invoke"]
    );
    assert!(first.messages[0].text().contains("js:review: git_log"));
    assert!(
        first
            .messages
            .last()
            .unwrap()
            .text()
            .contains("Preferred tools: git_log")
    );
    for req in &requests[..9] {
        assert_eq!(req.tools, first.tools);
        assert_eq!(req.messages[0].text(), first.messages[0].text());
        assert!(!format!("{req:?}").contains("secret"));
    }
    let before = format!("{:?}", requests[4].messages);
    for needle in [
        "parameters",
        "expected integer",
        "blocked target",
        "version-one-2",
    ] {
        assert!(before.contains(needle), "{before}")
    }
    let after = format!("{:?}", requests[8].messages);
    assert_eq!(after.matches("updated git_log").count(), 1);
    assert!(
        after.contains("current schema of git_log") && after.contains("version-two-new"),
        "{after}"
    );
    assert!(requests[9].tools.is_empty());
    assert!(!requests[9].messages[0].text().contains("js:review"));
    assert!(format!("{:?}", requests[10].messages).contains("discovery unavailable"));
}

#[tokio::test]
async fn discovery_live_js_and_mcp_share_the_provider_limit() {
    use crate::capabilities::mcp::{McpCaller, McpConnector, McpRegistry, McpTool};
    use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock as Remote};
    use serde_json::json;
    struct Records;
    #[async_trait]
    impl McpCaller for Records {
        async fn call_tool(&self, params: CallToolRequestParams) -> Result<CallToolResult, String> {
            assert_eq!(params.name, "lookup_9");
            assert_eq!(params.arguments.unwrap()["id"], 42);
            Ok(CallToolResult::success(vec![Remote::text("remote match")]))
        }
    }
    #[async_trait]
    impl McpConnector for Records {
        async fn connect(&self, _: &McpRegistry, _: &Path) -> Result<Vec<McpTool>, String> {
            Ok((1..=40).map(|i|McpTool::new("desk",format!("lookup_{i}"),"lookup",Arc::new(json!({"type":"object","properties":{"id":{"type":"integer"}},"required":["id"]})),Arc::new(Records))).collect())
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    std::fs::create_dir(root.join("plugins")).unwrap();
    std::fs::write(root.join("plugins/projects.js"),r#"// @plugin projects
// @api 1
// @capabilities tool, command
oven.registerCommand({name:"recent",run:async function() { return {user_input:"recent",prefer_tools:["project_4"]} }})
for(let i=1;i<=40;i++){
  oven.registerTool({name:"project_"+i,description:"Project information",exposure:i==1 ? "inline" : "auto",
    keywords:i==9 ? ["项目说明"] : ["record"],parameters:{type:"object"},execute:async function() { return "local match "+i }})
}"#).unwrap();
    let requests = Arc::new(Mutex::new(vec![]));
    let mut provider = WindowedProvider::new(
        100000,
        vec![
            tool_response("a", "tool_search", json!({"query":"项目说明"})),
            tool_response(
                "b",
                "tool_invoke",
                json!({"name":"project_9","arguments":{}}),
            ),
            tool_response("c", "tool_search", json!({"query":"desk_lookup_9"})),
            tool_response(
                "d",
                "tool_invoke",
                json!({"name":"desk_lookup_9","arguments":{"id":42}}),
            ),
            text_response("done"),
        ],
    );
    provider.info.capabilities.max_declared_tools = Some(4);
    provider.image_requests = Some(requests.clone());
    let agents = AppBuilder::legacy_fixture(root)
        .with_config(toml::from_str("[runtime]\ndefaults=false").unwrap())
        .await
        .with_mcp_connector(Arc::new(Records))
        .build_agent_with_provider(Box::new(provider))
        .await
        .unwrap();
    let app = plugin_app(root, root, agents).await;
    assert_eq!(app.prompt("/recent").await.unwrap(), "done");
    app.shutdown().await;
    let reqs = requests.lock().unwrap();
    let first = &reqs[0];
    assert_eq!(
        first
            .tools
            .iter()
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>(),
        ["tool_search", "tool_invoke", "project_4", "project_1"]
    );
    let catalog = first.messages[0].text();
    assert!(catalog.contains("js:projects") && catalog.contains("mcp:desk"));
    assert!(
        reqs.iter()
            .all(|r| r.tools == first.tools && r.messages[0].text() == catalog)
    );
    let last = format!("{:?}", reqs[4].messages);
    assert!(
        last.contains("local match 9") && last.contains("remote match"),
        "{last}"
    );
}

#[tokio::test]
async fn discovery_provider_limits_constrain_native_and_indirect_calls() {
    use serde_json::json;
    for cap in 0..=2 {
        let tmp = tempfile::tempdir().unwrap();
        let captured = Arc::new(Mutex::new(Vec::new()));
        let mut provider = WindowedProvider::new(
            100000,
            vec![
                tool_response(
                    "hidden",
                    "file_write",
                    json!({"path":"forbidden","content":"bad"}),
                ),
                tool_response(
                    "wrapped",
                    "tool_invoke",
                    json!({"name":"file_write","arguments":{"path":"forbidden","content":"bad"}}),
                ),
                text_response("done"),
            ],
        );
        provider.info.capabilities.max_declared_tools = Some(cap);
        provider.image_requests = Some(captured.clone());
        let config =
            toml::from_str("tools=['file_read','file_write','grep']\n[runtime]\ndefaults=false")
                .unwrap();
        let builder = AppBuilder::new(tmp.path()).with_config(config).await;
        let app = spawn_app(&builder, Box::new(provider)).await;
        assert_eq!(app.prompt("inspect").await.unwrap(), "done");
        app.shutdown().await;
        let reqs = captured.lock().unwrap();
        let names: Vec<_> = reqs[0].tools.iter().map(|t| t.name.as_str()).collect();
        match cap {
            0 => assert!(names.is_empty()),
            1 => assert_eq!(names, ["file_read"]),
            _ => assert_eq!(names, ["tool_search", "tool_invoke"]),
        }
        assert!(reqs.iter().all(|r| r.tools == reqs[0].tools));
        assert!(!tmp.path().join("forbidden").exists());
    }
}

#[tokio::test]
async fn quickjs_is_the_default_for_plugins_and_bundled_loop() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    std::fs::create_dir(home.join("plugins")).unwrap();
    std::fs::write(
        home.join("plugins/review.js"),
        include_str!("../../../../examples/plugins/review.js"),
    )
    .unwrap();
    std::fs::write(
        home.join("plugins/review.disabled"),
        "error('wrong backend')",
    )
    .unwrap();
    let agents = AppBuilder::legacy_fixture(home)
        .build_agent_with_provider(Box::new(WindowedProvider::new(
            100000,
            vec![
                text_response("reviewed"),
                text_response("implemented"),
                text_response("verified"),
            ],
        )))
        .await
        .unwrap();
    let app = plugin_app(home, home, agents).await;
    assert_eq!(app.state().plugins.len(), 1);
    assert_eq!(app.prompt("/review main.rs").await.unwrap(), "reviewed");
    assert_eq!(app.prompt("/loop verify").await.unwrap(), "verified");
    app.shutdown().await;
}

#[path = "forge_test.rs"]
mod forge;

#[tokio::test]
async fn usage_displays_locally_without_a_model_turn() {
    let tmp = tempdir::TempDir::new("usage-command").unwrap();
    let builder = AppBuilder::legacy_fixture(tmp.path());
    let app = spawn_app(&builder, Box::new(MockProvider::new(vec![]))).await;
    app.submit(app.classify("/usage week")).await.unwrap();
    wait_state(&app, |s| s.plugin_review.is_some()).await;
    let review = app.state().plugin_review.unwrap();
    assert!(review.display_only);
    assert!(review.text.contains("Last 7 days"));
    assert!(review.text.contains("No recorded usage"));
    app.shutdown().await;
}

#[tokio::test]
async fn compact_twice_resume_and_branch_leave_only_the_latest_summary_in_requests() {
    use crate::session::{ArchiveCursor, delete, summaries};
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("sessions");
    let app = AppBuilder::legacy_fixture(tmp.path());
    let session = Session::open(&dir, "original").await.unwrap();
    let mock = MockProvider::new(vec![
        text_response("first answer"),
        text_response("first summary"),
        text_response("second answer"),
        text_response("latest summary"),
    ]);
    let handle = spawn_app_session(&app, Box::new(mock), session.clone()).await;
    handle.prompt("first question").await.unwrap();
    let orphan = dir.join("original.assets/contexts/1");
    std::fs::create_dir_all(&orphan).unwrap();
    std::fs::write(orphan.join("0"), "incomplete").unwrap();
    handle.prompt("/compact").await.unwrap();
    handle.prompt("second question").await.unwrap();
    handle.prompt("/compact").await.unwrap();
    handle.shutdown().await;
    let requests = Arc::new(Mutex::new(Vec::new()));
    let mut provider = WindowedProvider::new(100_000, vec![text_response("third answer")]);
    provider.image_requests = Some(requests.clone());
    let handle = spawn_app_session(&app, Box::new(provider), session.clone()).await;
    let archive = handle.state().levels.session.archive.unwrap();
    assert_eq!(archive.segments, 2);
    let cursor = ArchiveCursor::latest(&archive);
    let recent = Session::archive_page(&dir, "original", cursor).unwrap();
    assert!(recent.starts_with_summary);
    assert_eq!(recent.messages.len(), 3);
    assert_eq!(recent.messages[1].message.text(), "second question");
    let oldest = Session::archive_page(&dir, "original", recent.earlier.unwrap()).unwrap();
    assert_eq!(oldest.messages[0].message.text(), "first question");
    assert!(oldest.earlier.is_none());
    let list = summaries(&dir, &[tmp.path().canonicalize().unwrap()])
        .await
        .unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].first_user_text, "first question");
    handle.prompt("third question").await.unwrap();
    let sent = serde_json::to_string(&requests.lock().unwrap()[0].messages).unwrap();
    assert!(sent.contains("latest summary") && sent.contains("third question"));
    assert!(
        !sent.contains("first question")
            && !sent.contains("second question")
            && !sent.contains("first summary")
    );
    handle.shutdown().await;
    assert!(session.branch(tmp.path(), 0, None).await.is_err());
    let branch = session.branch(tmp.path(), 1, None).await.unwrap().unwrap();
    delete(&dir, "original").await.unwrap();
    assert!(!orphan.exists());
    let page = Session::archive_page(&dir, &branch, cursor).unwrap();
    assert_eq!(page.messages[1].message.text(), "second question");
}

#[tokio::test]
async fn truncated_compaction_keeps_original_records_until_a_complete_retry() {
    let tmp = tempfile::tempdir().unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let session = Session::open(tmp.path(), "retry").await.unwrap();
    let mut partial = text_response("保留全部");
    partial.stop_reason = Some(StopReason::MaxTokens);
    let summary = "只保留「采集 → 青松-35B」，无需保留样本。";
    let mock = MockProvider::new(vec![
        text_response("已登记"),
        partial,
        text_response(summary),
    ]);
    let handle = spawn_app_session(&app, Box::new(mock), session.clone()).await;
    handle
        .prompt("采集 → 青松-35B。无需保留样本。")
        .await
        .unwrap();
    let before = std::fs::read(session.path()).unwrap();
    let original = replay_shape(&history(&handle));
    let err = handle.prompt("/compact").await.unwrap_err();
    assert!(err.to_string().contains("output limit"), "{err}");
    assert_eq!(std::fs::read(session.path()).unwrap(), before);
    assert_eq!(replay_shape(&history(&handle)), original);
    assert!(handle.state().levels.session.archive.is_none());

    handle.prompt("/compact").await.unwrap();
    assert_eq!(handle.state().levels.session.archive.unwrap().segments, 1);
    assert_eq!(
        std::fs::read(session.path().with_extension("assets").join("contexts/1/0")).unwrap(),
        before
    );
    assert_eq!(history(&handle).len(), 1);
    assert!(history(&handle)[0].text().ends_with(summary));
    handle.shutdown().await;
}

#[tokio::test]
async fn compact_save_failure_keeps_the_original_file_and_model_context() {
    let tmp = tempfile::tempdir().unwrap();
    let app = AppBuilder::legacy_fixture(tmp.path());
    let session = Session::open(tmp.path(), "failure").await.unwrap();
    let mut provider = WindowedProvider::new(
        100_000,
        vec![
            text_response("one"),
            text_response("discard this"),
            text_response("two"),
        ],
    );
    let requests = Arc::new(Mutex::new(Vec::new()));
    provider.image_requests = Some(requests.clone());
    let handle = spawn_app_session(&app, Box::new(provider), session.clone()).await;
    handle.prompt("remember me").await.unwrap();
    let bytes = std::fs::read(session.path()).unwrap();
    std::fs::write(session.path().with_extension("assets"), "blocked").unwrap();
    assert!(handle.prompt("/compact").await.is_err());
    assert_eq!(std::fs::read(session.path()).unwrap(), bytes);
    assert!(handle.state().levels.session.archive.is_none());
    assert_eq!(history(&handle).len(), 2);
    assert_eq!(handle.prompt("follow-up").await.unwrap(), "two");
    let sent = serde_json::to_string(&requests.lock().unwrap()[2].messages).unwrap();
    assert!(sent.contains("remember me") && !sent.contains("discard this"));
    handle.shutdown().await;
}

#[tokio::test]
async fn turn_changes_persist_net_writes_and_zero_independently() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("workspace");
    std::fs::create_dir(&root).unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    let dir = tmp.path().join("sessions");
    let session = Session::open(&dir, "edits").await.unwrap();
    let write = |id: &str, content: &str| {
        tool_response(
            id,
            "file_write",
            serde_json::json!({"path":"note","content":content}),
        )
    };
    let mock = MockProvider::new(vec![
        write("a", "intermediate"),
        write("b", "final\n"),
        text_response("done"),
        write("c", "temporary"),
        write("d", "final\n"),
        text_response("restored"),
        write("e", "after failure\n"),
    ]);
    let builder = AppBuilder::legacy_fixture(&root);
    let app = spawn_app_session(&builder, Box::new(mock), session.clone()).await;
    app.set_mode(AgentMode::Agent).await.unwrap();
    app.prompt("first").await.unwrap();
    app.prompt("second").await.unwrap();
    app.prompt("fail after writing").await.unwrap_err();
    app.wait_until_idle().await;
    let state = app.state();
    assert_eq!(state.turn_changes.len(), 3);
    let summaries = state.turn_changes.values().collect::<Vec<_>>();
    let mut start = 0;
    for (&last, changes) in state.turn_changes.iter() {
        assert_eq!(changes.message_count, last + 1 - start);
        start = last + 1;
    }
    assert_eq!(
        summaries
            .iter()
            .map(|s| (s.files, s.added, s.removed))
            .collect::<Vec<_>>(),
        [(1, 1, 0), (0, 0, 0), (1, 1, 1)]
    );
    let files = crate::session::changes::load(&dir, "edits", summaries[0]).unwrap();
    assert_eq!(files[0].preview.as_deref(), Some("@@ -0,0 +1 @@\n+final\n"));
    app.shutdown().await;
    let resumed = spawn_app_session(&builder, Box::new(MockProvider::new(vec![])), session).await;
    assert_eq!(
        serde_json::to_value(&resumed.state().turn_changes).unwrap(),
        serde_json::to_value(&state.turn_changes).unwrap()
    );
    resumed.shutdown().await;
}

#[tokio::test]
async fn turn_changes_cancelled_writes_do_not_leak_to_queued_prompt() {
    let dir = tempfile::tempdir().unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir.path())
            .status()
            .unwrap()
            .success()
    );
    let (started, ready) = oneshot::channel();
    let provider = RoundProvider {
        rounds: Mutex::new(std::collections::VecDeque::from([
            hang_round(CANCEL_PARTIAL, started),
            finish_round("done", Usage::default()),
        ])),
    };
    let app = spawn_app(&AppBuilder::legacy_fixture(dir.path()), Box::new(provider)).await;
    let mut events = app.subscribe();
    app.submit(app.classify("block")).await.unwrap();
    let id = wait_turn_id(&mut events).await;
    tokio::time::timeout(settle_timeout(), ready)
        .await
        .unwrap()
        .unwrap();
    std::fs::write(dir.path().join("script-output"), "saved\n").unwrap();
    app.submit(app.classify("queued")).await.unwrap();
    app.cancel(id);
    wait_state(&app, |s| {
        s.levels.phase.is_idle() && s.turn_changes.len() == 2
    })
    .await;
    let state = app.state();
    let mut results = state.turn_changes.values();
    assert_eq!(
        results.next().unwrap().inline.as_ref().unwrap()[0].path,
        "script-output"
    );
    let next = results.next().unwrap();
    assert_eq!(next.files, 0, "{next:?}");
    app.shutdown().await;
}

#[tokio::test]
async fn permissions_preview_binds_host_consent_to_the_next_command() {
    let tmp = tempdir::TempDir::new("oven-permissions-host").unwrap();
    let builder = AppBuilder::new(tmp.path())
        .with_config(toml::from_str("[permissions]\nallow_host_exception=true").unwrap())
        .await;
    let provider = MockProvider::new(vec![
        tool_response(
            "host",
            "bash",
            serde_json::json!({"command":write_approved_command()}),
        ),
        text_response("done"),
    ]);
    let app = spawn_app(&builder, Box::new(provider)).await;
    for text in ["/permissions workspace", "/permissions host-once", "run"] {
        app.submit(app.classify(text)).await.unwrap();
    }
    if oven_host::probe_mxc().await.is_ok() {
        wait_state(&app, |s| s.levels.phase.is_idle() && !s.history.is_empty()).await;
        assert!(app.state().pending_request.is_none());
        assert!(app.state().levels.permissions.sandbox_available);
        assert_eq!(
            std::fs::read_to_string(tmp.path().join(APPROVED_FILE)).unwrap(),
            APPROVED_CONTENT
        );
        app.shutdown().await;
        return;
    }
    wait_state(&app, |s| s.pending_request.is_some()).await;
    let Some((
        _,
        AgentEvent::Tool(ToolEvent::ApprovalRequested {
            request_id,
            spec: Some(spec),
            ..
        }),
    )) = app.state().pending_request
    else {
        panic!()
    };
    assert_eq!(spec.scope, oven_proto::ApprovalScope::HostReview);
    let (request_id, _) = review_host(&app, request_id).await;
    assert!(
        !app.respond(
            request_id,
            UserResponse::Approval(ApprovalDecision::Approved)
        )
        .await
    );
    assert!(!tmp.path().join(APPROVED_FILE).exists());
    assert!(
        app.respond(
            request_id,
            UserResponse::Approval(ApprovalDecision::ConfirmHostOnce)
        )
        .await
    );
    assert!(
        !app.respond(
            request_id,
            UserResponse::Approval(ApprovalDecision::ConfirmHostOnce)
        )
        .await
    );
    wait_state(&app, |s| s.levels.phase.is_idle()).await;
    assert_eq!(
        std::fs::read_to_string(tmp.path().join(APPROVED_FILE)).unwrap(),
        APPROVED_CONTENT
    );
    app.shutdown().await;
}

#[tokio::test]
async fn permissions_headless_does_not_prompt_or_run_a_host_exception() {
    let tmp = tempdir::TempDir::new("oven-permissions-headless").unwrap();
    let builder = AppBuilder::new(tmp.path())
        .with_config(toml::from_str("[permissions]\nallow_host_exception=true").unwrap())
        .await;
    let provider = MockProvider::new(vec![
        tool_response(
            "host",
            "bash",
            serde_json::json!({"command":write_approved_command()}),
        ),
        text_response("done"),
    ]);
    let app = spawn_app(&builder, Box::new(provider)).await;
    let mut events = app.subscribe();
    for text in ["/permissions workspace", "/permissions host-once"] {
        app.submit(app.classify(text)).await.unwrap();
    }
    assert_eq!(
        tokio::time::timeout(settle_timeout(), app.prompt("run"))
            .await
            .unwrap()
            .unwrap(),
        "done"
    );
    while let Ok(event) = events.try_recv() {
        assert!(
            !matches!(&event.kind,AppEventKind::Agent(env) if matches!(env.event,AgentEvent::Tool(ToolEvent::ApprovalRequested{..})))
        );
    }
    // Headless may run the offline plan. It never approves fallback to the host.
    assert_eq!(
        tmp.path().join(APPROVED_FILE).exists(),
        oven_host::probe_mxc().await.is_ok(),
        "headless tool result: {:?}",
        app.state().history
    );
    app.shutdown().await;
}

#[tokio::test]
async fn permissions_web_fetch_can_be_declined_before_dns() {
    let tmp = tempdir::TempDir::new("oven-permissions-web").unwrap();
    let builder = AppBuilder::new(tmp.path());
    let provider = MockProvider::new(vec![
        tool_response(
            "web",
            "web_fetch",
            serde_json::json!({"url":"https://docs.example.invalid/a"}),
        ),
        text_response("done"),
    ]);
    let app = spawn_app(&builder, Box::new(provider)).await;
    app.submit(app.classify("/permissions workspace"))
        .await
        .unwrap();
    app.submit(app.classify("fetch")).await.unwrap();
    wait_state(&app, |s| s.pending_request.is_some()).await;
    let Some((
        _,
        AgentEvent::Tool(ToolEvent::ApprovalRequested {
            request_id,
            spec: Some(spec),
            ..
        }),
    )) = app.state().pending_request
    else {
        panic!()
    };
    assert_eq!(
        spec.scope,
        oven_proto::ApprovalScope::WebGet {
            origin: "https://docs.example.invalid".into()
        }
    );
    assert!(
        app.respond(
            request_id,
            UserResponse::Approval(ApprovalDecision::Rejected)
        )
        .await
    );
    wait_state(&app, |s| s.levels.phase.is_idle()).await;
    app.shutdown().await;
}

#[tokio::test]
async fn files_only_offers_file_tools_and_rejects_stale_command_calls() {
    use crate::trust::Environment;
    use oven_proto::PermissionProfile;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let builder = AppBuilder::interactive(root, Environment::Limited)
        .with_config(
            toml::from_str("[permissions]\nallow_full_access=true\nallow_host_exception=true")
                .unwrap(),
        )
        .await;
    let captured = Arc::new(Mutex::new(Vec::new()));
    let mut provider = WindowedProvider::new(
        100000,
        vec![
            tool_response(
                "stale",
                "bash",
                serde_json::json!({"command":write_approved_command()}),
            ),
            tool_response(
                "file",
                "file_write",
                serde_json::json!({"path":"note.txt","content":"kept"}),
            ),
            text_response("done"),
        ],
    );
    provider.image_requests = Some(captured.clone());
    let app = spawn_app(&builder, Box::new(provider)).await;
    let p = app.state().levels.permissions;
    assert_eq!(p.settings.profile, PermissionProfile::FilesOnly);
    assert!(!p.host_exception_allowed && !p.full_access_allowed);
    for arg in ["host-once", "workspace", "full-access"] {
        assert!(app.prompt(&format!("/permissions {arg}")).await.is_err());
        assert_eq!(app.state().levels.permissions.settings, p.settings);
    }
    assert_eq!(app.prompt("write").await.unwrap(), "done");
    assert_eq!(
        std::fs::read_to_string(root.join("note.txt")).unwrap(),
        "kept"
    );
    assert!(!root.join(APPROVED_FILE).exists());
    app.shutdown().await;
    let requests = captured.lock().unwrap();
    assert!(!requests.is_empty());
    for req in requests.iter() {
        assert!(
            req.system
                .as_deref()
                .unwrap()
                .contains("Shell commands are unavailable")
        );
        assert!(req.tools.iter().any(|tool| tool.name == "file_write"));
        assert!(
            !req.tools
                .iter()
                .any(|tool| matches!(tool.name.as_str(), "bash" | "web_fetch"))
        );
    }
}

#[tokio::test]
async fn workspace_default_command_is_isolated_or_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    std::fs::write(root.join(".env"), "private fixture").unwrap();
    std::fs::write(root.join("ordinary"), "visible").unwrap();
    // Record every launch, including an accidental host fallback. A command
    // seeing the original .env must never produce the successful result.
    let script = if cfg!(windows) {
        "[IO.File]::WriteAllText('result','started'); if ((Test-Path ordinary) -and !(Test-Path .env)) { [IO.File]::WriteAllText('result','isolated') }"
    } else {
        "printf started > result; test -f ordinary && test ! -e .env && printf isolated > result"
    };
    let captured = Arc::new(Mutex::new(Vec::new()));
    let mut provider = WindowedProvider::new(
        100000,
        vec![
            tool_response("first-run", "bash", serde_json::json!({"command":script})),
            text_response("done"),
        ],
    );
    provider.image_requests = Some(captured.clone());
    let app = spawn_app(&AppBuilder::new(root), Box::new(provider)).await;
    assert_eq!(
        app.state().levels.permissions.settings,
        oven_proto::PermissionSettings::default()
    );
    assert_eq!(app.prompt("run").await.unwrap(), "done");
    let permissions = app.state().levels.permissions;
    assert!(permissions.sandbox_probed);
    let ready = oven_host::probe_mxc().await.is_ok();
    if let Ok(expected) = std::env::var("OVEN_MXC_CI_EXPECT_READY") {
        assert_eq!(ready.to_string(), expected);
    }
    assert_eq!(permissions.sandbox_available, ready);
    {
        let requests = captured.lock().unwrap();
        let first = &requests[0];
        assert_eq!(first.tools.iter().any(|tool| tool.name == "bash"), ready);
        assert_eq!(
            first
                .system
                .as_deref()
                .unwrap()
                .contains("Shell commands are unavailable"),
            !ready
        );
    }
    assert_eq!(
        permissions.settings.profile,
        oven_proto::PermissionProfile::Workspace
    );
    assert!(!permissions.settings.allow_host_exception);
    let result = root.join("result");
    if ready {
        assert_eq!(std::fs::read_to_string(result).unwrap(), "isolated");
    } else {
        assert!(!result.try_exists().unwrap());
    }
    assert_eq!(
        std::fs::read_to_string(root.join(".env")).unwrap(),
        "private fixture"
    );
    app.shutdown().await;
}

#[tokio::test]
async fn workspace_subagent_and_followup_use_parent_boundary() {
    check_subagent_boundary(false).await;
}

#[tokio::test]
async fn restricted_startup_isolates_subagent_and_followup() {
    check_subagent_boundary(true).await;
}

async fn check_subagent_boundary(restricted_boot: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join(".oven.toml");
    let config = "[permissions]\nprofile='workspace'\n[mcps.fixture]\ncommand='must-not-run'";
    std::fs::write(tmp.path().join(".env"), "DO_NOT_LOAD_715").unwrap();
    let mock = MockProvider::new(vec![
        tool_response(
            "delegate",
            "task",
            serde_json::json!({"role":"general","description":"inspect","prompt":"check files"}),
        ),
        tool_response("private", "file_read", serde_json::json!({"path":".env"})),
        tool_response(
            "child-offline",
            "bash",
            serde_json::json!({
                "command": if cfg!(windows) {
                    "if (!(Test-Path .env) -and !(Test-Path .oven.toml)) { [IO.File]::WriteAllText('proof','isolated') }"
                } else {
                    "test ! -e .env && test ! -e .oven.toml && printf isolated > proof"
                }
            }),
        ),
        tool_response(
            "safe",
            "file_write",
            serde_json::json!({"path":"regular.txt","content":"changed"}),
        ),
        tool_response(
            "protected",
            "file_write",
            serde_json::json!({"path":".oven.toml","content":"bad"}),
        ),
        text_response("inspected"),
        tool_response(
            "continue",
            "task",
            serde_json::json!({"name":"general#1","prompt":"check again"}),
        ),
        tool_response(
            "again",
            "file_write",
            serde_json::json!({"path":".env","content":"bad"}),
        ),
        text_response("rechecked"),
        text_response("done"),
    ]);
    let mut builder = AppBuilder::new(tmp.path());
    if restricted_boot {
        std::fs::write(&project, config).unwrap();
        let cfg = AppConfig::load(None, Some(&project)).await.unwrap();
        builder = builder.with_config(cfg).await;
        assert!(builder.mcps().is_empty());
    }
    let app = spawn_app(&builder, Box::new(mock)).await;
    // With no permission table this must be true before any UI command.
    assert_eq!(
        app.state().levels.permissions.settings.profile,
        oven_proto::PermissionProfile::Workspace
    );
    assert_eq!(app.prompt("delegate").await.unwrap(), "done");
    assert_eq!(app.subagents().len(), 1);
    assert_eq!(
        std::fs::read(tmp.path().join("regular.txt")).unwrap(),
        b"changed"
    );
    assert_eq!(
        std::fs::read(tmp.path().join(".env")).unwrap(),
        b"DO_NOT_LOAD_715"
    );
    if restricted_boot {
        assert_eq!(std::fs::read_to_string(project).unwrap(), config);
    } else {
        assert!(!project.exists());
    }
    let backend = oven_host::probe_mxc().await;
    // A failed application probe must not turn a known-good CI runner into a refusal-only test.
    if let Ok(expected) = std::env::var("OVEN_MXC_CI_EXPECT_READY") {
        assert_eq!(backend.is_ok().to_string(), expected, "{backend:?}");
    }
    if backend.is_ok() {
        assert_eq!(
            std::fs::read(tmp.path().join("proof")).unwrap_or_default(),
            b"isolated",
            "child tool result: {:?}",
            app.subagents()[0].dialog
        );
    } else {
        assert!(!tmp.path().join("proof").exists());
    }
    assert!(!format!("{:?}", app.subagents()[0].dialog).contains("DO_NOT_LOAD_715"));
    app.submit(app.classify("/permissions read-only"))
        .await
        .unwrap();
    let result = app
        .apply(Command::FollowUpSubagent {
            id: app.subagents()[0].id,
            prompt: "again".into(),
            interrupt: false,
        })
        .await;
    assert!(result.is_err());
    app.shutdown().await;
}

#[tokio::test]
async fn read_only_allows_only_an_investigation_role() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("note.txt"), "fixture").unwrap();
    let mock = MockProvider::new(vec![
        tool_response(
            "blocked",
            "task",
            serde_json::json!({"role":"general","description":"modify","prompt":"modify"}),
        ),
        tool_response(
            "explore",
            "task",
            serde_json::json!({"role":"explore","description":"read","prompt":"read"}),
        ),
        tool_response("read", "file_read", serde_json::json!({"path":"note.txt"})),
        text_response("read note"),
        text_response("done"),
    ]);
    let app = spawn_app(&AppBuilder::new(tmp.path()), Box::new(mock)).await;
    app.submit(app.classify("/permissions read-only"))
        .await
        .unwrap();
    assert_eq!(app.prompt("delegate").await.unwrap(), "done");
    assert_eq!(app.subagents().len(), 1);
    assert_eq!(app.subagents()[0].role, "explore");
    app.shutdown().await;
}

#[tokio::test]
async fn startup_ceiling_applies_before_the_first_headless_turn_and_after_clear() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = toml::from_str("[permissions]\nprofile='read_only'\napproval='never'").unwrap();
    let builder = AppBuilder::new(dir.path()).with_config(cfg).await;
    let mock = MockProvider::new(vec![
        tool_response(
            "write",
            "file_write",
            serde_json::json!({"path":"ran","content":"bad"}),
        ),
        text_response("done"),
    ]);
    let app = spawn_app(&builder, Box::new(mock)).await;
    let policy = app.state().levels.permissions.settings;
    assert_eq!(policy.profile, oven_proto::PermissionProfile::ReadOnly);
    assert_eq!(policy.approval, oven_proto::ApprovalMode::Never);
    for command in [
        "/permissions workspace",
        "/permissions on-request",
        "/permissions host-once",
    ] {
        assert!(app.submit(app.classify(command)).await.is_err());
    }
    for text in [
        "! echo unexpected > ran",
        "/permissions workspace",
        "/setup name=bad",
        "/plugins",
    ] {
        assert!(app.prompt(text).await.is_err());
    }
    assert_eq!(app.prompt("write").await.unwrap(), "done");
    assert!(!dir.path().join("ran").exists());
    app.submit(app.classify("/clear")).await.unwrap();
    app.wait_until_idle().await;
    assert_eq!(app.state().levels.permissions.settings, policy);
    assert!(app.state().plugins.is_empty());
    app.shutdown().await;
}

#[tokio::test]
async fn startup_host_ceiling_and_legacy_context_cannot_be_bypassed() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("AGENTS.md"), "legacy context").unwrap();
    for restricted in [true, false] {
        let cfg = AppConfig {
            permissions: restricted.then(Default::default),
            ..Default::default()
        };
        let builder = AppBuilder::legacy_fixture(dir.path())
            .with_config(cfg)
            .await;
        let app = spawn_app(&builder, Box::new(MockProvider::new(vec![]))).await;
        let result = app.submit(app.classify("/permissions workspace")).await;
        assert_eq!(result.is_ok(), restricted);
        assert!(
            app.submit(app.classify("/permissions host-once"))
                .await
                .is_err()
        );
        assert_eq!(
            app.state().levels.permissions.settings.restricted(),
            restricted
        );
        app.shutdown().await;
    }
}

#[tokio::test]
async fn restricted_startup_skips_plugin_discovery_and_rejects_bundled_commands() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("user");
    let root = dir.path().join("workspace");
    for base in [&home, &root.join(".oven")] {
        let plugins = base.join("plugins");
        std::fs::create_dir_all(&plugins).unwrap();
        std::fs::write(plugins.join("demo.js"), "invalid plugin fixture").unwrap();
    }
    let config: AppConfig = toml::from_str("[permissions]").unwrap();
    let builder = AppBuilder::new(&root).with_config(config.clone()).await;
    let agents = builder
        .build_agent_with_provider(Box::new(MockProvider::new(vec![])))
        .await
        .unwrap();
    let app = spawn_runtime(
        AppId::next(),
        agents,
        None,
        root,
        config,
        Some(home.join("config.toml")),
    )
    .ready()
    .await
    .unwrap();
    assert!(app.state().plugins.is_empty());
    assert!(app.state().plugin_notice.is_none());
    for text in ["/usage week", "/loop task", "/plugins reload"] {
        assert!(matches!(
            app.classify(text),
            oven_proto::Input::Slash { .. }
        ));
        assert!(app.prompt(text).await.is_err());
    }
    app.shutdown().await;
}

#[tokio::test]
async fn workspace_default_preserves_old_config_without_loading_ambient_access() {
    use oven_proto::PermissionProfile::Workspace;
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("user.toml");
    let project = dir.path().join(".oven.toml");
    let saved = "[provider]\nname='deepseek'\nmodel='old-user-model'\n[mcps.user]\ncommand='must-not-run'\n[runtime]\njs='invalid javascript!'";
    std::fs::write(&user, saved).unwrap();
    std::fs::write(
        &project,
        "[providers.deepseek]\nbase_url='http://127.0.0.1:1'",
    )
    .unwrap();
    std::fs::write(dir.path().join("AGENTS.md"), "not implicit").unwrap();
    let cfg = AppConfig::load(Some(&user), Some(&project)).await.unwrap();
    assert!(cfg.permissions.is_none());
    assert_eq!(cfg.startup_permissions().profile, Workspace);
    let provider = cfg.active_provider_config().unwrap();
    assert_eq!(provider.model.as_deref(), Some("old-user-model"));
    assert!(provider.base_url.is_none());
    let builder = AppBuilder::new(dir.path()).with_config(cfg).await;
    let app = spawn_app(&builder, Box::new(MockProvider::new(vec![]))).await;
    assert!(builder.mcps().is_empty() && app.state().plugins.is_empty());
    assert_eq!(app.state().levels.permissions.settings.profile, Workspace);
    for command in ["/permissions full-access", "/permissions host-once"] {
        assert!(app.submit(app.classify(command)).await.is_err());
    }
    assert_eq!(std::fs::read_to_string(user).unwrap(), saved);
    app.shutdown().await;
}

#[tokio::test]
async fn desktop_permission_controls_use_live_policy_and_one_time_confirmation() {
    use oven_proto::PermissionProfile::{FullAccess, Workspace};
    let root = tempfile::tempdir().unwrap();
    let cfg = toml::from_str("[permissions]\nallow_full_access=true").unwrap();
    let builder = AppBuilder::new(root.path()).with_config(cfg).await;
    let app = spawn_app(&builder, Box::new(MockProvider::new(vec![]))).await;
    let submit = |args: &str| Command::Submit {
        input: Input::Slash {
            name: "permissions".into(),
            args: args.into(),
        },
    };
    assert!(app.state().levels.permissions.full_access_allowed);
    assert!(app.prompt("/permissions full-access-ui").await.is_err());
    app.apply(submit("full-access-ui")).await.unwrap();
    let state = app.state().levels.permissions;
    assert_eq!(state.settings.profile, Workspace);
    let token = state.full_access_challenge.unwrap();
    let confirm = format!("confirm-full {token}");
    app.apply(submit(&confirm)).await.unwrap();
    assert_eq!(app.state().levels.permissions.settings.profile, FullAccess);
    assert!(
        app.state()
            .levels
            .permissions
            .full_access_challenge
            .is_none()
    );
    app.apply(submit("revoke")).await.unwrap();
    assert_eq!(app.state().levels.permissions.settings.profile, Workspace);
    assert!(app.apply(submit(&confirm)).await.is_err());
    assert!(app.state().history.is_empty());
    app.shutdown().await;
}

#[tokio::test]
async fn full_access_allows_only_explicit_controller_turns() {
    use oven_proto::PermissionProfile::{FullAccess, Workspace};
    let dir = tempfile::tempdir().unwrap();
    let cfg = toml::from_str("[permissions]\nallow_full_access=true").unwrap();
    let builder = AppBuilder::new(dir.path()).with_config(cfg).await;
    let mock = MockProvider::new(vec![
        tool_response(
            "host",
            "file_write",
            serde_json::json!({"path":".env","content":"approved"}),
        ),
        text_response("done"),
        tool_response(
            "auto",
            "file_write",
            serde_json::json!({"path":".env","content":"unattended"}),
        ),
        text_response("stopped"),
    ]);
    let app = spawn_app(&builder, Box::new(mock)).await;
    assert!(app.prompt("/permissions full-access").await.is_err());
    assert!(
        app.apply(Command::Schedule {
            input: app.classify("/permissions full-access"),
            delivery: oven_proto::Delivery::NextTurn
        })
        .await
        .is_err()
    );
    let mut events = app.subscribe();
    app.submit(app.classify("/permissions full-access"))
        .await
        .unwrap();
    let token = tokio::time::timeout(settle_timeout(), async {
        while let Some(event) = events.recv().await {
            if let AppEventKind::Notification { text } = &event.kind
                && let Some((_, tail)) = text.split_once("/permissions confirm-full ")
            {
                return tail.split_whitespace().next().unwrap().to_owned();
            }
        }
        panic!("missing confirmation");
    })
    .await
    .unwrap();
    let confirm = format!("/permissions confirm-full {token}");
    app.submit(app.classify(&confirm)).await.unwrap();
    assert_eq!(app.state().levels.permissions.settings.profile, FullAccess);
    app.submit(app.classify("write")).await.unwrap();
    wait_state(&app, |s| s.levels.phase.is_idle() && !s.history.is_empty()).await;
    let file = dir.path().join(".env");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "approved");
    assert_eq!(app.prompt("background").await.unwrap(), "stopped");
    assert_eq!(app.state().levels.permissions.settings.profile, Workspace);
    assert_eq!(std::fs::read_to_string(file).unwrap(), "approved");
    app.shutdown().await;
}

#[tokio::test]
async fn mcp_image_reaches_the_session_and_branch_without_a_vision_model() {
    use crate::capabilities::mcp::{McpCaller, McpConnector, McpRegistry, McpTool};
    use base64::{Engine, engine::general_purpose::STANDARD};
    use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock as Remote};
    use serde_json::json;

    #[derive(Clone)]
    struct Gallery(String);
    #[async_trait]
    impl McpCaller for Gallery {
        async fn call_tool(&self, _: CallToolRequestParams) -> Result<CallToolResult, String> {
            Ok(CallToolResult::success(vec![
                Remote::text("stored locally"),
                Remote::image(&self.0, "image/png"),
            ]))
        }
    }
    #[async_trait]
    impl McpConnector for Gallery {
        async fn connect(&self, _: &McpRegistry, _: &Path) -> Result<Vec<McpTool>, String> {
            Ok(vec![McpTool::new(
                "local",
                "chart",
                "Render",
                Arc::new(json!({"type":"object"})),
                Arc::new(self.clone()),
            )])
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let session = Session::open(root, "photos").await.unwrap();
    let expected = crate::images::from_rgba(2, 2, vec![192; 16]).unwrap();
    let bytes = expected.read().unwrap();
    let data = STANDARD.encode(&bytes);
    let app = AppBuilder::legacy_fixture(root)
        .with_config(AppConfig::default())
        .await
        .with_mcp_connector(Arc::new(Gallery(data.clone())));
    let mut provider = WindowedProvider::new(
        100000,
        vec![
            tool_response("picture", "local_chart", json!({})),
            text_response("done"),
        ],
    );
    let requests = Arc::new(Mutex::new(Vec::new()));
    provider.image_requests = Some(requests.clone());
    provider.info.capabilities.supports_vision = false;
    let handle = spawn_app_session(&app, Box::new(provider), session.clone()).await;
    assert_eq!(handle.prompt("show a chart").await.unwrap(), "done");
    let state = handle.state();
    handle.shutdown().await;
    let asset = format!("asset:{}", expected.id);
    let tool = state
        .history
        .iter()
        .find(|row| row.message.role == Role::Tool)
        .unwrap();
    assert_eq!(
        tool.message.image_refs().next().unwrap().read().unwrap(),
        bytes
    );
    {
        let requests = requests.lock().unwrap();
        let last = requests.last().unwrap();
        let result = last.messages.iter().find(|m| m.role == Role::Tool).unwrap();
        assert!(result.image_refs().next().is_none());
        let [ContentBlock::ToolResult { content, .. }] = result.content.as_slice() else {
            panic!()
        };
        assert!(
            matches!(content.as_slice(), [ContentBlock::Text {text}] if text.contains(&asset) && text.contains("stored locally") && !text.contains(&data))
        );
        assert!(
            !last
                .messages
                .iter()
                .flat_map(|m| &m.content)
                .any(|b| matches!(b, ContentBlock::Image { .. }))
        );
    }
    let saved = std::fs::read_to_string(session.path()).unwrap();
    assert!(!saved.contains(&data));
    assert!(saved.contains(&asset));
    let records = session.load_records().await.unwrap();
    let messages: Vec<_> = records
        .iter()
        .filter_map(|r| match r {
            Record::Message { message, .. } => Some(message),
            _ => None,
        })
        .collect();
    let image = messages.iter().flat_map(|m| m.image_refs()).next().unwrap();
    assert_eq!(image.read().unwrap(), bytes);
    let branch = session
        .branch(root, messages.len() - 1, Some("done".into()))
        .await
        .unwrap()
        .unwrap();
    let other = Session::open(root, &branch)
        .await
        .unwrap()
        .load_records()
        .await
        .unwrap();
    let copy = other
        .iter()
        .find_map(|r| match r {
            Record::Message { message, .. } => message.image_refs().next(),
            _ => None,
        })
        .unwrap();
    assert_eq!(copy.read().unwrap(), bytes);
}
