use super::stub_tools::{AskTool, StubTool, TodoTool};
use super::*;
use crate::RunPolicy;
use crate::core::subagent::NOTICE_MARK;
use crate::core::turn::{PendingInbox, PendingInput, TurnContext};
use crate::core::view::{ToolCaps, ToolOutcome};
use async_trait::async_trait;
use futures::stream::{BoxStream, StreamExt, iter};
use oven_llm::{
    CallOptions, Delta, ModelId, ModelInfo, ProviderError, ProviderName, Result as LlmResult,
    RetryPolicy, StopReason, StreamEvent as LlmStreamEvent,
};
use oven_proto::{Code, ToolCallId};
use oven_proto::{InputId, TurnId};
use oven_proto::{NullSink, VecEventSink};
use std::time::Duration;

use oven_llm::{
    ContentBlock, Message, Provider, Request, Response, Role, ToolArgumentsError, ToolUse, Usage,
};

use crate::core::turn::TurnOutput;
use oven_proto::AgentError;
use oven_proto::ToolPermission;
use oven_proto::{ApprovalDecision, LoopLimitDecision, MAX_ITERS_EXCEEDED, StepStop};
use oven_proto::{StreamEvent, ToolEvent, ToolResult, TurnEvent};
use serde_json::json;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

use tokio::sync::oneshot;

use crate::core::interaction::{PendingRequest, UserRequest};
use oven_proto::{AnswerResponse, Question, QuestionOption};

/// Bounds a test turn so a provider script that runs short fails on the
/// script rather than on an unbounded loop.
const TEST_MAX_ITERS: usize = 8;
const TODO_LIST_HEADING: &str = "## Current TODO list";

fn turn_ctx(agent: &Agent) -> TurnContext {
    turn_ctx_with(agent, TEST_MAX_ITERS)
}

fn turn_ctx_with(agent: &Agent, max_iters: usize) -> TurnContext {
    TurnContext::new(TurnId::next(), CancellationToken::new(), agent.selection())
        .with_policy(RunPolicy::default().with_max_iters(max_iters))
}

async fn run_text(agent: &mut Agent, input: &str) -> String {
    let ctx = turn_ctx(agent);
    agent.run(input, &ctx, &mut NullSink).await.unwrap().text()
}

async fn run_plain(
    agent: &mut Agent,
    input: &str,
    sink: &mut impl EventSink,
) -> Result<TurnOutput, AgentError> {
    let ctx = turn_ctx(agent);
    agent.run(input, &ctx, sink).await
}

async fn run_with(
    agent: &mut Agent,
    input: &str,
    ctx: &TurnContext,
    sink: &mut impl EventSink,
) -> Result<TurnOutput, AgentError> {
    agent.run(input, ctx, sink).await
}

fn tool_approval(request: PendingRequest) -> (String, oneshot::Sender<ApprovalDecision>) {
    match request.request {
        UserRequest::ApproveTool {
            name, responder, ..
        } => (name, responder),
        _ => panic!("the turn must ask to approve a tool call"),
    }
}

fn loop_limit_prompt(request: PendingRequest) -> (usize, oneshot::Sender<LoopLimitDecision>) {
    match request.request {
        UserRequest::LoopLimit {
            max_iters,
            responder,
        } => (max_iters, responder),
        _ => panic!("the turn must ask whether it may keep going"),
    }
}

fn asked_question(request: PendingRequest) -> (Question, oneshot::Sender<AnswerResponse>) {
    match request.request {
        UserRequest::Question {
            question,
            responder,
        } => (question, responder),
        _ => panic!("the turn must ask a question"),
    }
}

fn is_terminal(event: &AgentEvent) -> bool {
    matches!(
        event,
        AgentEvent::Turn(
            TurnEvent::Completed { .. } | TurnEvent::Cancelled { .. } | TurnEvent::Failed { .. }
        )
    )
}

fn assert_valid_event_sequence(events: &[AgentEvent]) {
    assert!(
        matches!(events.first(), Some(AgentEvent::Turn(TurnEvent::Started))),
        "turn must start with Started: {events:?}"
    );
    let started = events
        .iter()
        .filter(|e| matches!(e, AgentEvent::Turn(TurnEvent::Started)))
        .count();
    assert_eq!(started, 1, "exactly one Started: {events:?}");
    let terminals = events.iter().filter(|e| is_terminal(e)).count();
    assert_eq!(terminals, 1, "exactly one terminal: {events:?}");

    let mut open_step = 0;
    for event in events {
        match event {
            AgentEvent::Turn(TurnEvent::StepStarted { index, .. }) => {
                assert_eq!(*index, open_step + 1, "steps count from 1: {events:?}");
                open_step = *index;
            }
            AgentEvent::Turn(TurnEvent::StepFinished { index, .. }) => {
                assert_eq!(*index, open_step, "StepFinished must match its step");
            }
            _ => {}
        }
    }
    assert!(
        is_terminal(events.last().unwrap()),
        "last event must be terminal: {events:?}"
    );

    if let Some(done) = events
        .iter()
        .position(|e| matches!(e, AgentEvent::Stream(StreamEvent::ThinkingDone { .. })))
    {
        assert!(
            !events[..done].iter().any(|e| matches!(
                e,
                AgentEvent::Stream(StreamEvent::TextDelta { .. })
                    | AgentEvent::Tool(ToolEvent::Started { .. })
            )),
            "the thinking window must close before the answer or tool that ended it: {events:?}"
        );
    }

    let mut open: Vec<ToolCallId> = Vec::new();
    for event in events {
        match event {
            AgentEvent::Tool(ToolEvent::Started { call_id, .. }) => open.push(*call_id),
            AgentEvent::Tool(ToolEvent::Finished { call_id, .. }) => {
                assert!(
                    open.iter().any(|id| id == call_id),
                    "Finished without Started: {call_id:?}"
                );
                open.retain(|id| id != call_id);
            }
            AgentEvent::Tool(ToolEvent::OutputDelta { call_id, .. }) => {
                assert!(
                    open.iter().any(|id| id == call_id),
                    "OutputDelta without Started: {call_id:?}"
                );
            }
            _ => {}
        }
    }
}

fn router_with(provider: Box<dyn Provider>) -> Router {
    let mut router = Router::new();
    router.register(provider);
    router
}

struct MockProvider {
    info: Option<ModelInfo>,
    responses: Mutex<VecDeque<Response>>,
}

impl MockProvider {
    fn new(responses: Vec<Response>) -> Self {
        Self {
            info: None,
            responses: Mutex::new(responses.into()),
        }
    }
}

#[async_trait]
impl Provider for MockProvider {
    async fn complete(&self, req: &Request, options: &CallOptions) -> LlmResult<Response> {
        if let Some(info) = &self.info {
            oven_llm::validate_request(req, options, info, false)?;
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
    ) -> LlmResult<BoxStream<'static, LlmResult<LlmStreamEvent>>> {
        Err(ProviderError::Api {
            status: 500,
            body: "stream disabled in mock".into(),
        })
    }

    fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        self.info
            .as_ref()
            .or_else(|| ModelInfo::non_streaming(&self.provider_name(), id))
    }

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom("mock".into())
    }
}

struct SlowComplete {
    response: Response,
    delay: Duration,
}

impl SlowComplete {
    fn new(response: Response, delay: Duration) -> Self {
        Self { response, delay }
    }
}

#[async_trait]
impl Provider for SlowComplete {
    async fn complete(&self, _req: &Request, _options: &CallOptions) -> LlmResult<Response> {
        tokio::time::sleep(self.delay).await;
        Ok(self.response.clone())
    }

    async fn stream(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> LlmResult<BoxStream<'static, LlmResult<LlmStreamEvent>>> {
        Err(ProviderError::Api {
            status: 500,
            body: "stream disabled in mock".into(),
        })
    }

    fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        ModelInfo::non_streaming(&self.provider_name(), id)
    }

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom("slow".into())
    }
}

/// Replays deltas as a provider stream, waiting `delay` between deltas so
/// tests can drive a thinking window of a known length.
struct ScriptedStream {
    deltas: Vec<Delta>,
    delay: Duration,
}

#[async_trait]
impl Provider for ScriptedStream {
    async fn complete(&self, _req: &Request, _options: &CallOptions) -> LlmResult<Response> {
        Err(ProviderError::Api {
            status: 500,
            body: "complete disabled in mock".into(),
        })
    }

    async fn stream(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> LlmResult<BoxStream<'static, LlmResult<LlmStreamEvent>>> {
        let mut events = vec![Ok(message_start())];
        for (index, delta) in self.deltas.iter().enumerate() {
            events.push(Ok(LlmStreamEvent::ContentBlockStart {
                index,
                block: delta_block(delta),
            }));
            events.push(Ok(LlmStreamEvent::ContentBlockDelta {
                index,
                delta: delta.clone(),
            }));
        }
        events.push(Ok(LlmStreamEvent::MessageStop));
        let delay = self.delay;
        Ok(Box::pin(iter(events).then(move |event| async move {
            tokio::time::sleep(delay).await;
            event
        })))
    }

    fn resolve_model(&self, _id: &ModelId) -> Option<&ModelInfo> {
        None
    }

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom("scripted".into())
    }
}

/// Each `stream` call replays the next scripted round and then drops it.
struct QueuedStreams {
    rounds: Mutex<VecDeque<Vec<LlmStreamEvent>>>,
}

impl QueuedStreams {
    fn new(rounds: Vec<Vec<LlmStreamEvent>>) -> Self {
        Self {
            rounds: Mutex::new(rounds.into()),
        }
    }
}

#[async_trait]
impl Provider for QueuedStreams {
    async fn complete(&self, _req: &Request, _options: &CallOptions) -> LlmResult<Response> {
        Err(ProviderError::Api {
            status: 500,
            body: "complete disabled in mock".into(),
        })
    }

    async fn stream(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> LlmResult<BoxStream<'static, LlmResult<LlmStreamEvent>>> {
        let events = self
            .rounds
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| ProviderError::Api {
                status: 500,
                body: "no more scripted streams".into(),
            })?;
        Ok(Box::pin(iter(events.into_iter().map(Ok))))
    }

    fn resolve_model(&self, _id: &ModelId) -> Option<&ModelInfo> {
        None
    }

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom("queued".into())
    }
}

fn delta_block(delta: &Delta) -> ContentBlock {
    const ACCUMULATED_LATER: &str = "";
    match delta {
        Delta::ThinkingDelta { .. } => ContentBlock::thinking(ACCUMULATED_LATER),
        Delta::TextDelta { .. } => ContentBlock::text(ACCUMULATED_LATER),
        Delta::InputJsonDelta { .. } => {
            ContentBlock::ToolUse(ToolUse::new("call_1", "bash", json!({})))
        }
    }
}

fn message_start() -> LlmStreamEvent {
    const MESSAGE_ID: &str = "scripted";
    LlmStreamEvent::MessageStart {
        id: MESSAGE_ID.into(),
        model: MESSAGE_ID.into(),
    }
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

fn file_read_rounds(n: usize) -> Vec<Response> {
    (0..n)
        .map(|i| tool_response(&format!("c{i}"), "file_read", json!({"path": "note.txt"})))
        .collect()
}

/// A reply that carries nothing: no text, no tool call.
fn empty_response() -> Response {
    Response {
        id: "resp".into(),
        model: "mock".into(),
        role: Role::Assistant,
        content: Vec::new(),
        stop_reason: Some(StopReason::EndTurn),
        usage: None,
    }
}

/// A reply the provider cut off at its output token limit.
fn cut_off_response(text: &str) -> Response {
    Response {
        id: "resp".into(),
        model: "mock".into(),
        role: Role::Assistant,
        content: vec![ContentBlock::text(text)],
        stop_reason: Some(StopReason::MaxTokens),
        usage: None,
    }
}

fn thinking_response(thinking: &str, text: &str) -> Response {
    let mut response = text_response(text);
    response.content.insert(0, ContentBlock::thinking(thinking));
    response
}

fn content_has(m: &Message, needle: &str) -> bool {
    m.content.iter().any(|b| match b {
        ContentBlock::Text { text } => text.contains(needle),
        ContentBlock::ToolResult { content, .. } => content.iter().any(|c| match c {
            ContentBlock::Text { text } => text.contains(needle),
            _ => false,
        }),
        _ => false,
    })
}

fn tmp_dir() -> tempdir::TempDir {
    tempdir::TempDir::new("oven-test-agent").unwrap()
}

#[tokio::test]
async fn final_request_validation_rolls_back_only_the_rejected_prompt() {
    let mut mock = MockProvider::new(vec![text_response("first"), text_response("next")]);
    let mut info = ModelInfo::minimal("default", mock.provider_name());
    info.context_window = 12_000;
    info.capabilities.supports_streaming = false;
    mock.info = Some(info);
    let mut agent = Agent::new(router_with(Box::new(mock)), vec![]);
    assert_eq!(run_text(&mut agent, "hi").await, "first");
    let usage = agent.last_turn_usage();
    let rejected = "x".repeat(42_000);
    let result = run_plain(&mut agent, &rejected, &mut NullSink).await;
    assert_eq!(result.err().unwrap().code, Code::SessionFull);
    assert_eq!(agent.history().len(), 2);
    assert_eq!(agent.last_turn_usage(), usage);
    assert_eq!(run_text(&mut agent, "again").await, "next");
    assert_eq!(agent.history().len(), 4);
    assert!(!agent.history().any(|m| content_has(m, &rejected)));
}

#[tokio::test]
async fn agent_loop_executes_tool_then_finishes() {
    let mock = MockProvider::new(vec![
        tool_response("call_1", "file_read", json!({"path": "note.txt"})),
        text_response("done"),
    ]);

    let tools: Vec<Arc<dyn Tool>> = vec![
        Arc::new(StubTool::new("file_read", "hello world")),
        Arc::new(StubTool::new("file_write", "written")),
    ];
    let mut agent = Agent::new(router_with(Box::new(mock)), tools);
    let result = run_text(&mut agent, "read note.txt").await;
    assert_eq!(result, "done");
    assert!(agent.history.iter().any(|m| content_has(m, "hello world")));
}

#[tokio::test]
async fn a_landed_detail_reaches_the_transcript() {
    let mock = MockProvider::new(vec![
        tool_response(
            "call_1",
            "file_edit",
            json!({"path": "note.txt", "edit": [{ "old_string": "two", "new_string": "2" }]}),
        ),
        text_response("done"),
    ]);

    let tools: Vec<Arc<dyn Tool>> = vec![Arc::new(
        StubTool::new("file_edit", "edited").with_detail("2 - two\n2 + 2"),
    )];
    let mut agent = Agent::new(router_with(Box::new(mock)), tools);
    let mut sink = VecEventSink::default();
    run_plain(&mut agent, "edit note.txt", &mut sink)
        .await
        .unwrap();

    let detail = sink
        .events
        .iter()
        .find_map(|event| match event {
            AgentEvent::Tool(ToolEvent::Finished { detail, .. }) => detail.clone(),
            _ => None,
        })
        .expect("the landing event reports what the call shows");
    assert_eq!(detail, "2 - two\n2 + 2");
}

#[tokio::test]
async fn ask_rejects_hidden_write_tool_without_writing() {
    let tmp = tmp_dir();
    let mock = MockProvider::new(vec![
        tool_response(
            "call_1",
            "file_write",
            json!({"path": "created.txt", "content": "unexpected"}),
        ),
        text_response("explained"),
    ]);
    let mut agent = Agent::new(
        router_with(Box::new(mock)),
        vec![Arc::new(
            StubTool::new("file_write", "written")
                .with_permission(ToolPermission::Write)
                .creating(tmp.path().join("created.txt")),
        )],
    );
    agent.set_mode(AgentMode::Ask);

    assert_eq!(run_text(&mut agent, "write it").await, "explained");
    assert!(!tmp.path().join("created.txt").exists());
    assert!(
        agent
            .history
            .iter()
            .any(|message| content_has(message, "unavailable in Ask mode"))
    );
}

#[tokio::test]
async fn permissions_are_rechecked_after_a_tool_gets_its_execution_slot() {
    let tmp = tmp_dir();
    let marker = tmp.path().join("created.txt");
    let mock = MockProvider::new(vec![
        tool_response("c1", "file_write", json!({})),
        text_response("done"),
    ]);
    let mut agent = Agent::new(
        router_with(Box::new(mock)),
        vec![Arc::new(
            StubTool::new("file_write", "written")
                .with_permission(ToolPermission::Write)
                .creating(marker.clone()),
        )],
    );
    struct RevokeOnStart(tokio::sync::watch::Sender<Selection>, VecEventSink);
    impl EventSink for RevokeOnStart {
        fn emit_at(&mut self, _: u64, event: AgentEvent) {
            self.emit(event)
        }

        fn emit(&mut self, event: AgentEvent) {
            if matches!(event, AgentEvent::Tool(ToolEvent::Started { .. })) {
                self.0.send_modify(|s| s.set_mode(AgentMode::Ask));
            }
            self.1.emit(event);
        }
    }
    let (tx, updates) = tokio::sync::watch::channel(agent.selection());
    let ctx = turn_ctx(&agent).with_selection_updates(updates);
    let mut sink = RevokeOnStart(tx, VecEventSink::default());
    assert_eq!(
        agent.run("write", &ctx, &mut sink).await.unwrap().text(),
        "done"
    );
    assert!(sink.1.events.iter().any(|e| matches!(
        e,
        AgentEvent::Tool(ToolEvent::Finished {
            result: ToolResult::Rejected { .. },
            ..
        })
    )));
    assert!(!marker.exists());
    assert!(
        agent
            .history
            .iter()
            .any(|m| content_has(m, "permission changed"))
    );
}

#[tokio::test]
async fn ask_requires_approval_before_running_bash() {
    let tmp = tmp_dir();
    let marker = tmp.path().join("approved.txt");
    let mock = MockProvider::new(vec![
        tool_response("call_1", "bash", json!({"command": "anything"})),
        text_response("done"),
    ]);
    let mut agent = Agent::new(
        router_with(Box::new(mock)),
        vec![Arc::new(
            StubTool::new("bash", "ran")
                .with_permission(ToolPermission::Execute)
                .creating(marker.clone()),
        )],
    );
    agent.legacy_fixture();
    agent.set_mode(AgentMode::Ask);
    let (requests, mut asked) = tokio::sync::mpsc::unbounded_channel();
    let ctx = turn_ctx(&agent).with_requests(Arc::new(requests));
    let mut sink = NullSink;
    let turn = agent.run("run it", &ctx, &mut sink);
    tokio::pin!(turn);

    let (id, request) = tokio::select! {
        request = asked.recv() => request.unwrap(),
        _ = &mut turn => panic!("turn completed before requesting approval"),
    };
    assert_eq!(id, ctx.turn_id);
    let (name, responder) = tool_approval(request);
    assert_eq!(name, "bash");
    assert!(!marker.exists());
    responder.send(ApprovalDecision::Approved).unwrap();

    assert_eq!(turn.await.unwrap().text(), "done");
    assert!(marker.exists(), "the approved call ran");
}

#[tokio::test]
async fn an_approval_carries_the_call_as_it_is_asked_for() {
    let mock = MockProvider::new(vec![
        tool_response("call_1", "bash", json!({"command": "anything"})),
        text_response("done"),
    ]);
    let mut agent = Agent::new(
        router_with(Box::new(mock)),
        vec![Arc::new(
            StubTool::new("bash", "ran")
                .with_permission(ToolPermission::Execute)
                .with_request("run anything"),
        )],
    );
    agent.legacy_fixture();
    agent.set_mode(AgentMode::Ask);
    let (requests, mut asked) = tokio::sync::mpsc::unbounded_channel();
    let ctx = turn_ctx(&agent).with_requests(Arc::new(requests));
    let mut sink = NullSink;
    let turn = agent.run("run it", &ctx, &mut sink);
    tokio::pin!(turn);

    let (id, request) = tokio::select! {
        request = asked.recv() => request.unwrap(),
        _ = &mut turn => panic!("turn completed before requesting approval"),
    };
    assert_eq!(id, ctx.turn_id);
    let UserRequest::ApproveTool {
        view, responder, ..
    } = request.request
    else {
        panic!("the turn must ask to approve a tool call");
    };
    assert_eq!(view.summary, "run anything");
    responder.send(ApprovalDecision::Approved).unwrap();
    assert_eq!(turn.await.unwrap().text(), "done");
}

#[tokio::test]
async fn the_answer_tool_blocks_the_turn_until_the_user_replies() {
    const QUESTION: &str = "which database?";
    const ANSWER: &str = "postgres";
    let mock = MockProvider::new(vec![
        tool_response(
            "call_1",
            "answer",
            json!({
                "question": QUESTION,
                "options": [{ "label": ANSWER }, { "label": "sqlite" }]
            }),
        ),
        text_response("done"),
    ]);
    let mut agent = Agent::new(
        router_with(Box::new(mock)),
        vec![Arc::new(AskTool::new(
            QUESTION,
            vec![
                QuestionOption {
                    label: ANSWER.into(),
                    description: None,
                },
                QuestionOption {
                    label: "sqlite".into(),
                    description: None,
                },
            ],
        ))],
    );
    let (requests, mut asked) = tokio::sync::mpsc::unbounded_channel();
    let ctx = turn_ctx(&agent).with_requests(Arc::new(requests));
    let mut sink = VecEventSink::default();
    let reply = {
        let turn = agent.run("pick one", &ctx, &mut sink);
        tokio::pin!(turn);

        let (id, request) = tokio::select! {
            request = asked.recv() => request.unwrap(),
            _ = &mut turn => panic!("turn completed before asking the user"),
        };
        assert_eq!(id, ctx.turn_id);
        let (question, responder) = asked_question(request);
        assert_eq!(question.question, QUESTION);
        assert_eq!(question.options.len(), 2);
        responder
            .send(AnswerResponse::Answered {
                answer: ANSWER.into(),
            })
            .unwrap();

        turn.await.unwrap().text()
    };

    assert_eq!(reply, "done");
    assert!(
        agent.history().any(|message| content_has(message, ANSWER)),
        "the answer must reach the model"
    );
    let detail = sink
        .events
        .iter()
        .find_map(|event| match event {
            AgentEvent::Tool(ToolEvent::Finished { detail, .. }) => detail.clone(),
            _ => None,
        })
        .expect("the landing event reports what the call shows");
    assert_eq!(detail, ANSWER, "the row shows the answer the user picked");
}

#[tokio::test]
async fn event_sequence_for_tool_calling_turn() {
    let mock = MockProvider::new(vec![
        tool_response("call_1", "file_read", json!({"path": "note.txt"})),
        text_response("all good"),
    ]);

    let tools: Vec<Arc<dyn Tool>> = vec![Arc::new(StubTool::new("file_read", "hello world"))];
    let mut agent = Agent::new(router_with(Box::new(mock)), tools).with_id(AgentId(7));

    let mut sink = VecEventSink::default();
    let result = run_plain(&mut agent, "read it", &mut sink).await.unwrap();
    assert_eq!(result.text(), "all good");

    let events = sink.events;
    assert_valid_event_sequence(&events);
    assert!(matches!(
        events.first(),
        Some(AgentEvent::Turn(TurnEvent::Started))
    ));
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::Tool(ToolEvent::Started {
            name,
            view,
            ..
        }) if name == "file_read" && view.summary == "file_read"
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::Tool(ToolEvent::Finished {
            result: ToolResult::Success { output },
            ..
        }) if output == "hello world"
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::Stream(StreamEvent::TextDelta { text }) if text == "all good"
    )));
    assert!(matches!(
        events.last(),
        Some(AgentEvent::Turn(TurnEvent::Completed { .. }))
    ));
    let steps: Vec<(usize, StepStop)> = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Turn(TurnEvent::StepFinished { index, stop, .. }) => Some((*index, *stop)),
            _ => None,
        })
        .collect();
    assert_eq!(
        steps,
        [(1, StepStop::ToolUse), (2, StepStop::FinalAnswer)],
        "one step per provider response"
    );
}

/// A response with several calls, which is how the model asks for work
/// to be done at the same time.
fn calls_response(calls: &[(&str, &str)]) -> Response {
    Response {
        content: calls
            .iter()
            .map(|(id, name)| ContentBlock::ToolUse(ToolUse::new(*id, *name, json!({}))))
            .collect(),
        ..tool_response(calls[0].0, calls[0].1, json!({}))
    }
}

struct FaultyTool(&'static str);

#[async_trait]
impl Tool for FaultyTool {
    fn name(&self) -> &str {
        self.0
    }

    fn description(&self) -> &str {
        "fault injection"
    }

    fn schema(&self) -> Arc<serde_json::Value> {
        Arc::new(json!({"type":"object"}))
    }

    fn caps(&self) -> ToolCaps {
        ToolCaps {
            permission: if matches!(self.0, "bash" | "bad_approval") {
                ToolPermission::Execute
            } else {
                ToolPermission::Read
            },
            ..Default::default()
        }
    }

    fn request_view(&self, input: &serde_json::Value) -> oven_proto::ToolView {
        assert_ne!(self.0, "bad_approval");
        self.view(input)
    }

    fn view(&self, _: &serde_json::Value) -> oven_proto::ToolView {
        assert_ne!(self.0, "bad_view");
        oven_proto::ToolView::named(self.0)
    }

    async fn run(
        &self,
        _: &serde_json::Value,
        cx: &TurnContext,
    ) -> Result<ToolOutcome, AgentError> {
        tokio::task::yield_now().await;
        match self.0 {
            "cancel_self" => {
                cx.cancellation.cancel();
                Err(AgentError::cancelled())
            }
            "cancel_pending" => {
                cx.cancellation.cancel();
                std::future::pending().await
            }
            "bad_run" => panic!("internal detail"),
            _ => Ok("unexpected execution".into()),
        }
    }
}

async fn check_tool_isolation(fault: &'static str) {
    let (mock, seen) = CaptureRequests::new(vec![
        calls_response(&[("bad", fault), ("good", "sibling")]),
        text_response("recovered"),
    ]);
    let mut agent = Agent::new(
        router_with(Box::new(mock)),
        vec![
            Arc::new(FaultyTool(fault)),
            Arc::new(StubTool::new("sibling", "ok")),
        ],
    );
    agent.set_mode(AgentMode::Ask);
    let (requests, receiver) = tokio::sync::mpsc::unbounded_channel();
    drop(receiver);
    let ctx = turn_ctx(&agent).with_requests(Arc::new(requests));
    let mut sink = VecEventSink::default();
    let answer = agent.run("go", &ctx, &mut sink).await.unwrap();
    assert_eq!(answer.text(), "recovered");
    assert!(!ctx.cancellation.is_cancelled());
    assert_valid_event_sequence(&sink.events);
    assert_eq!(
        sink.events
            .iter()
            .filter(|event| matches!(event, AgentEvent::Tool(ToolEvent::Finished { .. })))
            .count(),
        2
    );
    let requests = seen.lock().unwrap();
    assert_eq!(requests.len(), 2);
    let results: Vec<_> = requests[1]
        .messages
        .iter()
        .flat_map(|m| &m.content)
        .filter_map(|block| match block {
            ContentBlock::ToolResult {
                tool_use_id,
                is_error,
                ..
            } => Some((tool_use_id.as_str(), *is_error)),
            _ => None,
        })
        .collect();
    assert_eq!(results, [("bad", true), ("good", false)]);
}

#[tokio::test]
async fn tool_isolation_closed_approval() {
    check_tool_isolation("bash").await;
}

#[tokio::test]
async fn tool_isolation_local_cancellation() {
    check_tool_isolation("cancel_self").await;
    tokio::time::timeout(
        Duration::from_secs(2),
        check_tool_isolation("cancel_pending"),
    )
    .await
    .expect("a cancelled tool must release its slot");
}

#[tokio::test]
async fn tool_isolation_panicking_view() {
    check_tool_isolation("bad_view").await;
}

#[tokio::test]
async fn tool_isolation_panicking_approval() {
    check_tool_isolation("bad_approval").await;
}

#[tokio::test]
async fn tool_isolation_panicking_execution() {
    check_tool_isolation("bad_run").await;
}

/// Finishes only once the other one has: whichever runs second lets the
/// first one go.
struct PairedTool {
    name: &'static str,
    signal: Arc<tokio::sync::Notify>,
    waits: bool,
}

#[async_trait]
impl Tool for PairedTool {
    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &str {
        "test tool"
    }

    fn schema(&self) -> std::sync::Arc<serde_json::Value> {
        std::sync::Arc::new(json!({"type": "object"}))
    }

    async fn run(
        &self,
        _args: &serde_json::Value,
        _cx: &TurnContext,
    ) -> Result<ToolOutcome, AgentError> {
        match self.waits {
            true => {
                self.signal.notified().await;
                Ok(format!("{} last", self.name).into())
            }
            false => {
                self.signal.notify_one();
                Ok(format!("{} first", self.name).into())
            }
        }
    }
}

/// Records what it is doing so a test can tell whether two calls of one
/// step overlapped.
struct ExclusiveTool {
    name: &'static str,
    log: Arc<Mutex<Vec<String>>>,
    exclusive: bool,
}

#[async_trait]
impl Tool for ExclusiveTool {
    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &str {
        "test tool"
    }

    fn schema(&self) -> std::sync::Arc<serde_json::Value> {
        std::sync::Arc::new(json!({"type": "object"}))
    }

    fn caps(&self) -> ToolCaps {
        ToolCaps {
            exclusive: self.exclusive,
            ..Default::default()
        }
    }

    async fn run(
        &self,
        _args: &serde_json::Value,
        _cx: &TurnContext,
    ) -> Result<ToolOutcome, AgentError> {
        self.log
            .lock()
            .unwrap()
            .push(format!("enter {}", self.name));
        tokio::task::yield_now().await;
        self.log
            .lock()
            .unwrap()
            .push(format!("leave {}", self.name));
        Ok(self.name.into())
    }
}

/// A tool that rewrites a file from what it read cannot run beside
/// another: two edits to one file would lose one of them. Everything else
/// runs at the same time, which is what makes several subagents at once
/// work.
#[tokio::test]
async fn exclusive_tools_take_turns_and_the_rest_overlap() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let tools: Vec<Arc<dyn Tool>> = vec![
        Arc::new(ExclusiveTool {
            name: "write_a",
            log: Arc::clone(&log),
            exclusive: true,
        }),
        Arc::new(ExclusiveTool {
            name: "write_b",
            log: Arc::clone(&log),
            exclusive: true,
        }),
    ];
    let mock = MockProvider::new(vec![
        calls_response(&[("c1", "write_a"), ("c2", "write_b")]),
        text_response("done"),
    ]);
    let mut agent = Agent::new(router_with(Box::new(mock)), tools);
    run_plain(&mut agent, "go", &mut VecEventSink::default())
        .await
        .unwrap();
    assert_eq!(
        log.lock().unwrap().as_slice(),
        [
            "enter write_a",
            "leave write_a",
            "enter write_b",
            "leave write_b"
        ],
        "exclusive calls must not overlap"
    );

    let log = Arc::new(Mutex::new(Vec::new()));
    let tools: Vec<Arc<dyn Tool>> = vec![
        Arc::new(ExclusiveTool {
            name: "read_a",
            log: Arc::clone(&log),
            exclusive: false,
        }),
        Arc::new(ExclusiveTool {
            name: "read_b",
            log: Arc::clone(&log),
            exclusive: false,
        }),
    ];
    let mock = MockProvider::new(vec![
        calls_response(&[("c1", "read_a"), ("c2", "read_b")]),
        text_response("done"),
    ]);
    let mut agent = Agent::new(router_with(Box::new(mock)), tools);
    run_plain(&mut agent, "go", &mut VecEventSink::default())
        .await
        .unwrap();
    let log = log.lock().unwrap();
    assert_eq!(log.len(), 4, "{log:?}");
    assert!(
        log[0].starts_with("enter") && log[1].starts_with("enter"),
        "both calls must be in flight before either leaves: {log:?}"
    );
}

/// An exclusive call runs on its own, not just away from the other
/// exclusive ones: a file write beside a file read would otherwise read the
/// file before the write landed.
#[tokio::test]
async fn an_exclusive_call_does_not_overlap_the_others() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let tools: Vec<Arc<dyn Tool>> = vec![
        Arc::new(ExclusiveTool {
            name: "write_a",
            log: Arc::clone(&log),
            exclusive: true,
        }),
        Arc::new(ExclusiveTool {
            name: "read_a",
            log: Arc::clone(&log),
            exclusive: false,
        }),
    ];
    let mock = MockProvider::new(vec![
        calls_response(&[("c1", "write_a"), ("c2", "read_a")]),
        text_response("done"),
    ]);
    let mut agent = Agent::new(router_with(Box::new(mock)), tools);
    run_plain(&mut agent, "go", &mut VecEventSink::default())
        .await
        .unwrap();
    let log = log.lock().unwrap();
    assert_eq!(log.len(), 4, "{log:?}");
    assert!(
        log[0].starts_with("enter") && log[1].starts_with("leave"),
        "the exclusive call must be finished before the next one starts: {log:?}"
    );
    assert!(
        log[2].starts_with("enter") && log[3].starts_with("leave"),
        "the calls must not share the step: {log:?}"
    );
}

/// Calls finish in whatever order they finish, but a provider expects one
/// tool result per call in the order it asked, so the history has to put
/// them back in that order.
#[tokio::test]
async fn tool_results_keep_the_order_the_model_asked_for() {
    let signal = Arc::new(tokio::sync::Notify::new());
    let tools: Vec<Arc<dyn Tool>> = vec![
        Arc::new(PairedTool {
            name: "slow",
            signal: Arc::clone(&signal),
            waits: true,
        }),
        Arc::new(PairedTool {
            name: "fast",
            signal,
            waits: false,
        }),
    ];
    let mock = MockProvider::new(vec![
        calls_response(&[("c1", "slow"), ("c2", "fast")]),
        text_response("done"),
    ]);
    let mut agent = Agent::new(router_with(Box::new(mock)), tools);
    let mut sink = VecEventSink::default();
    run_plain(&mut agent, "go", &mut sink).await.unwrap();

    let started: Vec<ToolCallId> = sink
        .events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Tool(ToolEvent::Started { call_id, .. }) => Some(*call_id),
            _ => None,
        })
        .collect();
    let finished: Vec<ToolCallId> = sink
        .events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Tool(ToolEvent::Finished { call_id, .. }) => Some(*call_id),
            _ => None,
        })
        .collect();
    assert_eq!(started.len(), 2, "both calls started");
    assert_eq!(finished.len(), 2, "both calls finished");
    assert_eq!(finished[0], started[1], "the second call landed first");

    let results: Vec<String> = agent
        .history()
        .flat_map(|message| message.content.iter())
        .filter_map(|block| match block {
            ContentBlock::ToolResult { content, .. } => Some(
                content
                    .iter()
                    .filter_map(|block| match block {
                        ContentBlock::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<String>(),
            ),
            _ => None,
        })
        .collect();
    assert_eq!(
        results,
        ["slow last", "fast first"],
        "history keeps the order the model asked for"
    );
}

/// A call to a tool that is not mounted still owes the provider a tool
/// result, and it owes it in the order the calls were asked for. Losing it
/// would desync the provider's tool ids for the whole conversation.
#[tokio::test]
async fn an_unmounted_tool_still_gets_a_result() {
    let tools: Vec<Arc<dyn Tool>> = vec![Arc::new(PairedTool {
        name: "known",
        signal: Arc::new(tokio::sync::Notify::new()),
        waits: false,
    })];
    let mock = MockProvider::new(vec![
        calls_response(&[("c1", "known"), ("c2", "invented")]),
        text_response("done"),
    ]);
    let mut agent = Agent::new(router_with(Box::new(mock)), tools);
    let mut sink = VecEventSink::default();
    run_plain(&mut agent, "go", &mut sink).await.unwrap();
    assert_valid_event_sequence(&sink.events);
    assert!(
        sink.events.iter().any(|event| matches!(
            event,
            AgentEvent::Tool(ToolEvent::Finished {
                result: ToolResult::Rejected { reason },
                ..
            }) if reason == "unknown tool: invented"
        )),
        "an unmounted name is refused, not run"
    );

    let results: Vec<String> = agent
        .history()
        .flat_map(|message| message.content.iter())
        .filter_map(|block| match block {
            ContentBlock::ToolResult { content, .. } => Some(
                content
                    .iter()
                    .filter_map(|block| match block {
                        ContentBlock::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<String>(),
            ),
            _ => None,
        })
        .collect();
    assert_eq!(
        results,
        ["known first", "unknown tool: invented"],
        "one result per call, in the order the model asked"
    );
}

/// A name the model got wrong is answered with the tool it probably meant,
/// so the next round can call the right one.
#[tokio::test]
async fn an_unmounted_tool_suggests_the_one_it_meant() {
    let tools: Vec<Arc<dyn Tool>> = vec![Arc::new(PairedTool {
        name: "file_read",
        signal: Arc::new(tokio::sync::Notify::new()),
        waits: false,
    })];
    let mock = MockProvider::new(vec![
        calls_response(&[("c1", "file_reads")]),
        text_response("done"),
    ]);
    let mut agent = Agent::new(router_with(Box::new(mock)), tools);
    let mut sink = VecEventSink::default();
    run_plain(&mut agent, "go", &mut sink).await.unwrap();
    assert!(
        sink.events.iter().any(|event| matches!(
            event,
            AgentEvent::Tool(ToolEvent::Finished {
                result: ToolResult::Rejected { reason },
                ..
            }) if reason == "unknown tool: file_reads. Did you mean file_read?"
        )),
        "the refusal names the tool the model meant"
    );
}

/// A truncated tool-call argument (`{`) used to fail the whole turn. The call
/// is reported as a tool error instead, and any sibling call still runs.
#[tokio::test]
async fn invalid_tool_arguments_return_a_tool_error_and_the_turn_continues() {
    const NOTE_NAME: &str = "note.txt";
    const NOTE_BODY: &str = "hello from note";
    const RECOVERED: &str = "recovered";
    const BROKEN_ARGUMENTS: &str = "{";

    assert_eq!(
        ToolUse::from_raw("call_bad", "file_read", BROKEN_ARGUMENTS.to_string()).arguments(),
        Err(ToolArgumentsError::InvalidJson)
    );
    let broken = super::step::INVALID_JSON_ARGUMENTS;

    let valid_arguments = format!(r#"{{"path":"{NOTE_NAME}"}}"#);
    let provider = QueuedStreams::new(vec![
        vec![
            message_start(),
            LlmStreamEvent::ContentBlockStart {
                index: 0,
                block: ContentBlock::ToolUse(ToolUse::new(
                    "call_ok",
                    "file_read",
                    serde_json::Value::String(String::new()),
                )),
            },
            LlmStreamEvent::ContentBlockDelta {
                index: 0,
                delta: Delta::InputJsonDelta {
                    partial_json: valid_arguments,
                },
            },
            LlmStreamEvent::ContentBlockStart {
                index: 3,
                block: ContentBlock::ToolUse(ToolUse::new(
                    "call_bad",
                    "file_read",
                    serde_json::Value::String(String::new()),
                )),
            },
            LlmStreamEvent::ContentBlockDelta {
                index: 3,
                delta: Delta::InputJsonDelta {
                    partial_json: BROKEN_ARGUMENTS.into(),
                },
            },
            LlmStreamEvent::MessageDelta {
                stop_reason: Some(StopReason::ToolUse),
                usage: None,
            },
            LlmStreamEvent::MessageStop,
        ],
        vec![
            message_start(),
            LlmStreamEvent::ContentBlockStart {
                index: 0,
                block: ContentBlock::text(""),
            },
            LlmStreamEvent::ContentBlockDelta {
                index: 0,
                delta: Delta::TextDelta {
                    text: RECOVERED.into(),
                },
            },
            LlmStreamEvent::MessageStop,
        ],
    ]);

    let tools: Vec<Arc<dyn Tool>> = vec![Arc::new(StubTool::new("file_read", NOTE_BODY))];
    let mut agent = Agent::new(router_with(Box::new(provider)), tools);
    let mut sink = VecEventSink::default();
    let result = run_plain(&mut agent, "read the note", &mut sink)
        .await
        .unwrap();
    assert_eq!(result.text(), RECOVERED);
    assert_valid_event_sequence(&sink.events);
    assert!(
        sink.events.iter().any(|event| matches!(
            event,
            AgentEvent::Tool(ToolEvent::Finished {
                result: ToolResult::Failed { error, .. },
                ..
            }) if error == broken
        )),
        "broken arguments are a tool error, not a failed turn"
    );

    let results: Vec<(bool, String)> = agent
        .history()
        .flat_map(|message| message.content.iter())
        .filter_map(|block| match block {
            ContentBlock::ToolResult {
                is_error, content, ..
            } => Some((
                *is_error,
                content
                    .iter()
                    .filter_map(|block| match block {
                        ContentBlock::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(results.len(), 2, "both calls get a result: {results:?}");
    assert!(!results[0].0, "the valid call is not an error");
    assert!(
        results[0].1.contains(NOTE_BODY),
        "the valid call still ran: {}",
        results[0].1
    );
    assert!(results[1].0, "the broken call is a tool error");
    assert_eq!(
        results[1].1,
        format!("error: {broken}"),
        "the model is told the arguments failed, without the broken text"
    );
}

#[tokio::test]
async fn tool_call_markup_written_as_text_is_not_shown() {
    const MARKUP: &str = "<tool_call>\n<function=bash>\n<parameter=command>\nls\n</parameter>\n</function>\n</tool_call>";
    const RECOVERED: &str = "done";

    let (markup_head, markup_tail) = MARKUP.split_at(12);
    let provider = QueuedStreams::new(vec![
        vec![
            message_start(),
            LlmStreamEvent::ContentBlockStart {
                index: 0,
                block: ContentBlock::text(""),
            },
            LlmStreamEvent::ContentBlockDelta {
                index: 0,
                delta: Delta::TextDelta {
                    text: markup_head.into(),
                },
            },
            LlmStreamEvent::ContentBlockDelta {
                index: 0,
                delta: Delta::TextDelta {
                    text: markup_tail.into(),
                },
            },
            LlmStreamEvent::ContentBlockStart {
                index: 1,
                block: ContentBlock::ToolUse(ToolUse::new(
                    "call_bad",
                    "bash",
                    serde_json::Value::String(String::new()),
                )),
            },
            LlmStreamEvent::ContentBlockDelta {
                index: 1,
                delta: Delta::InputJsonDelta {
                    partial_json: "{".into(),
                },
            },
            LlmStreamEvent::MessageDelta {
                stop_reason: Some(StopReason::ToolUse),
                usage: None,
            },
            LlmStreamEvent::MessageStop,
        ],
        vec![
            message_start(),
            LlmStreamEvent::ContentBlockStart {
                index: 0,
                block: ContentBlock::text(""),
            },
            LlmStreamEvent::ContentBlockDelta {
                index: 0,
                delta: Delta::TextDelta {
                    text: RECOVERED.into(),
                },
            },
            LlmStreamEvent::MessageStop,
        ],
    ]);

    let tools: Vec<Arc<dyn Tool>> = vec![Arc::new(StubTool::new("bash", "listed"))];
    let mut agent = Agent::new(router_with(Box::new(provider)), tools);
    let mut sink = VecEventSink::default();
    let result = run_plain(&mut agent, "list files", &mut sink)
        .await
        .unwrap();
    assert_eq!(result.text(), RECOVERED);
    assert!(
        sink.events.iter().all(|event| !matches!(
            event,
            AgentEvent::Stream(StreamEvent::TextDelta { text }) if text.contains("<tool_call>")
        )),
        "the markup never reaches the transcript"
    );
    assert!(
        agent.history().all(|message| message.content.iter().all(
            |block| !matches!(block, ContentBlock::Text { text } if text.contains("<tool_call>"))
        )),
        "a reloaded session does not show the markup either"
    );
    let results: Vec<(bool, String)> = agent
        .history()
        .flat_map(|message| message.content.iter())
        .filter_map(|block| match block {
            ContentBlock::ToolResult {
                is_error, content, ..
            } => Some((
                *is_error,
                content
                    .iter()
                    .filter_map(|block| match block {
                        ContentBlock::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        results,
        [(
            true,
            format!("error: {}", super::step::INVALID_JSON_ARGUMENTS)
        )],
        "the call is still reported as a tool error"
    );
}

#[tokio::test]
async fn cancel_before_run_emits_cancelled() {
    let mock = MockProvider::new(vec![]);
    let mut agent = Agent::new(router_with(Box::new(mock)), Vec::new()).with_id(AgentId(1));
    let cancel = CancellationToken::new();
    cancel.cancel();
    let mut sink = VecEventSink::default();
    let ctx = TurnContext::new(TurnId::next(), cancel, agent.selection());
    let err = agent.run("hi", &ctx, &mut sink).await.unwrap_err();
    assert!(err.is_cancelled());
    assert_valid_event_sequence(&sink.events);
    assert_eq!(
        sink.events,
        vec![
            AgentEvent::Turn(TurnEvent::Started),
            AgentEvent::Turn(TurnEvent::Cancelled { duration_ms: 0 }),
        ]
    );
}

#[tokio::test]
async fn successful_turn_has_valid_lifecycle() {
    let mock = MockProvider::new(vec![text_response("ok")]);
    let mut agent = Agent::new(router_with(Box::new(mock)), Vec::new());
    let mut sink = VecEventSink::default();
    let out = run_plain(&mut agent, "hi", &mut sink).await.unwrap();
    assert_eq!(out.text(), "ok");
    assert_valid_event_sequence(&sink.events);
    assert!(matches!(
        sink.events.last(),
        Some(AgentEvent::Turn(TurnEvent::Completed { .. }))
    ));
}

#[tokio::test]
async fn completed_duration_ms_matches_history_timestamps() {
    let mock = MockProvider::new(vec![text_response("ok")]);
    let mut agent = Agent::new(router_with(Box::new(mock)), Vec::new());
    let mut sink = VecEventSink::default();
    run_plain(&mut agent, "hi", &mut sink).await.unwrap();
    let Some(AgentEvent::Turn(TurnEvent::Completed { duration_ms, .. })) = sink.events.last()
    else {
        panic!("expected Completed");
    };
    let timed: Vec<(Role, u64)> = agent
        .history_timed()
        .filter(|(m, _, _)| m.role != Role::System)
        .map(|(m, ts, _)| (m.role, ts))
        .collect();
    assert_eq!(timed.len(), 2);
    let persisted = timed[1].1.saturating_sub(timed[0].1);
    const DURATION_SLACK_MS: u64 = 5_000;
    assert!(
        *duration_ms >= persisted,
        "duration_ms={duration_ms} persisted={persisted}"
    );
    assert!(
        duration_ms.saturating_sub(persisted) < DURATION_SLACK_MS,
        "duration_ms={duration_ms} persisted={persisted}"
    );
}

#[tokio::test]
async fn stream_auth_failure_is_not_requested_again() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct AuthOnStream {
        completes: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl Provider for AuthOnStream {
        async fn complete(&self, _req: &Request, _options: &CallOptions) -> LlmResult<Response> {
            self.completes.fetch_add(1, Ordering::SeqCst);
            Err(ProviderError::Auth("bad key".into()))
        }

        async fn stream(
            &self,
            _req: &Request,
            _options: &CallOptions,
        ) -> LlmResult<BoxStream<'static, LlmResult<LlmStreamEvent>>> {
            Err(ProviderError::Auth("bad key".into()))
        }

        fn resolve_model(&self, _id: &ModelId) -> Option<&ModelInfo> {
            None
        }

        fn provider_name(&self) -> ProviderName {
            ProviderName::Custom("auth".into())
        }
    }

    let completes = Arc::new(AtomicUsize::new(0));
    let mut agent = Agent::new(
        router_with(Box::new(AuthOnStream {
            completes: Arc::clone(&completes),
        })),
        Vec::new(),
    );
    let err = run_plain(&mut agent, "hi", &mut VecEventSink::default())
        .await
        .unwrap_err();
    assert_eq!(err.message, AgentError::API_KEY_REJECTED);
    assert_eq!(completes.load(Ordering::SeqCst), 0);
    assert_eq!(agent.history().len(), 0);
}

#[tokio::test]
async fn fallback_complete_times_thinking_and_streams_it() {
    const THINKING: &str = "weighing options";
    const ANSWER: &str = "done";
    const COMPLETE_DELAY_MS: u64 = 20;
    const MIN_THINKING_MS: u64 = 1;
    let provider = SlowComplete::new(
        thinking_response(THINKING, ANSWER),
        Duration::from_millis(COMPLETE_DELAY_MS),
    );
    let mut agent = Agent::new(router_with(Box::new(provider)), Vec::new());
    let mut sink = VecEventSink::default();
    let out = run_plain(&mut agent, "hi", &mut sink).await.unwrap();
    assert_eq!(out.text(), ANSWER);
    assert_valid_event_sequence(&sink.events);
    let reported = sink.events.iter().find_map(|event| match event {
        AgentEvent::Stream(StreamEvent::ThinkingDone { duration_ms }) => Some(*duration_ms),
        _ => None,
    });
    let recorded = agent
        .history_timed()
        .filter(|(m, _, _)| m.role == Role::Assistant)
        .find_map(|(_, _, thinking)| thinking);
    assert_eq!(
        reported, recorded,
        "the transcript and the persisted thinking span must agree"
    );
    assert!(
        reported.is_some_and(|ms| ms >= MIN_THINKING_MS),
        "expected timed thinking, got {reported:?}"
    );
    let thinking_deltas: Vec<&str> = sink
        .events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Stream(StreamEvent::ThinkingDelta { text }) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(thinking_deltas, [THINKING]);
}

#[tokio::test]
async fn streamed_thinking_reports_the_same_span_as_it_persists() {
    const THINKING: &str = "weighing options";
    const ANSWER: &str = "done";
    const GAP_MS: u64 = 10;
    let provider = ScriptedStream {
        deltas: vec![
            Delta::ThinkingDelta {
                thinking: THINKING.into(),
            },
            Delta::TextDelta {
                text: ANSWER.into(),
            },
        ],
        delay: Duration::from_millis(GAP_MS),
    };
    let mut agent = Agent::new(router_with(Box::new(provider)), Vec::new());
    let mut sink = VecEventSink::default();
    let out = run_plain(&mut agent, "hi", &mut sink).await.unwrap();
    assert_eq!(out.text(), ANSWER);
    assert_valid_event_sequence(&sink.events);
    let reported = sink.events.iter().find_map(|event| match event {
        AgentEvent::Stream(StreamEvent::ThinkingDone { duration_ms }) => Some(*duration_ms),
        _ => None,
    });
    let recorded = agent
        .history_timed()
        .filter(|(m, _, _)| m.role == Role::Assistant)
        .find_map(|(_, _, thinking)| thinking);
    assert_eq!(reported, recorded);
    assert!(reported.is_some_and(|ms| ms >= GAP_MS));
}

#[tokio::test]
async fn thinking_span_closes_before_the_tool_it_led_to() {
    const THINKING: &str = "weighing options";
    let todos = json!({"todos":[{"id":"a","content":"one","status":"in_progress"}]});
    let mut call = tool_response("c1", "todo_write", todos);
    call.content.insert(0, ContentBlock::thinking(THINKING));
    let mock = MockProvider::new(vec![call, text_response("done")]);
    let mut agent = agent_with_todo_write(Box::new(mock));
    let mut sink = VecEventSink::default();
    run_plain(&mut agent, "plan it", &mut sink).await.unwrap();

    assert_valid_event_sequence(&sink.events);
    assert!(
        sink.events
            .iter()
            .any(|e| matches!(e, AgentEvent::Tool(ToolEvent::Started { .. }))),
        "the tool must have run: {:?}",
        sink.events
    );
    assert!(
        sink.events
            .iter()
            .any(|e| matches!(e, AgentEvent::Stream(StreamEvent::ThinkingDone { .. }))),
        "the reasoning phase must have been reported: {:?}",
        sink.events
    );
}

#[tokio::test]
async fn untimed_stream_emits_no_thinking_done() {
    let provider = ScriptedStream {
        deltas: vec![Delta::TextDelta {
            text: "done".into(),
        }],
        delay: Duration::ZERO,
    };
    let mut agent = Agent::new(router_with(Box::new(provider)), Vec::new());
    let mut sink = VecEventSink::default();
    run_plain(&mut agent, "hi", &mut sink).await.unwrap();
    assert_valid_event_sequence(&sink.events);
    assert!(
        !sink
            .events
            .iter()
            .any(|event| matches!(event, AgentEvent::Stream(StreamEvent::ThinkingDone { .. }))),
        "a response without thinking must not report a thinking window"
    );
}

#[tokio::test]
async fn completed_usage_is_the_last_turn_not_session_total() {
    let mock = MockProvider::new(vec![text_response("one"), text_response("two")]);
    let mut agent = Agent::new(router_with(Box::new(mock)), Vec::new());
    let mut sink = VecEventSink::default();
    let out1 = run_plain(&mut agent, "first", &mut sink).await.unwrap();
    assert_eq!(out1.usage.input_tokens, 10);

    sink.events.clear();
    let out2 = run_plain(&mut agent, "second", &mut sink).await.unwrap();
    assert_eq!(out2.usage.input_tokens, 10);
    assert_eq!(out2.usage.output_tokens, 5);
    assert_eq!(agent.last_turn_usage().input_tokens, 10);
    match sink.events.last() {
        Some(AgentEvent::Turn(TurnEvent::Completed { usage, .. })) => {
            assert_eq!(usage.input_tokens, 10);
            assert_eq!(usage.output_tokens, 5);
        }
        other => panic!("expected Completed, got {other:?}"),
    }
}

#[tokio::test]
async fn streamed_usage_breakdown_keeps_output_in_messages() {
    let usage = Usage {
        input_tokens: 400,
        output_tokens: 71,
        cache_read_tokens: Some(200),
        reasoning_tokens: 15,
    };
    let stream = QueuedStreams::new(vec![vec![
        message_start(),
        LlmStreamEvent::ContentBlockStart {
            index: 0,
            block: ContentBlock::text("done"),
        },
        LlmStreamEvent::MessageDelta {
            stop_reason: Some(StopReason::EndTurn),
            usage: Some(usage),
        },
        LlmStreamEvent::MessageStop,
    ]]);
    let mut agent =
        Agent::new(router_with(Box::new(stream)), Vec::new()).with_system("abc".repeat(300));
    run_plain(&mut agent, &"xyz".repeat(100), &mut NullSink)
        .await
        .unwrap();
    let parts = agent.context_breakdown().unwrap();
    assert_eq!(parts.tools, 0);
    assert!(parts.system > 0 && parts.messages >= usage.output_tokens);
    assert_eq!(
        parts.system + parts.messages,
        usage.input_tokens + usage.output_tokens
    );
}

#[tokio::test]
async fn usage_is_reported_as_each_response_arrives() {
    let mock = MockProvider::new(vec![
        tool_response("call_1", "file_read", json!({"path": "note.txt"})),
        text_response("done"),
    ]);
    let tools: Vec<Arc<dyn Tool>> = vec![Arc::new(StubTool::new("file_read", "hello"))];
    let mut agent = Agent::new(router_with(Box::new(mock)), tools);
    let mut sink = VecEventSink::default();
    run_plain(&mut agent, "read note.txt", &mut sink)
        .await
        .unwrap();
    assert_valid_event_sequence(&sink.events);

    let reported: Vec<Usage> = sink
        .events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Usage { usage, .. } => Some(*usage),
            _ => None,
        })
        .collect();
    assert_eq!(reported.len(), 2, "one report per provider response");
    assert!(reported.iter().all(|usage| usage.input_tokens == 10));

    let last_usage = sink
        .events
        .iter()
        .rposition(|event| matches!(event, AgentEvent::Usage { .. }));
    let completed = sink.events.iter().position(is_terminal);
    assert!(
        last_usage < completed,
        "usage must be reported before the turn completes: {last_usage:?} vs {completed:?}"
    );
}

#[tokio::test]
async fn cancelled_turn_has_one_terminal_event() {
    let mock = MockProvider::new(vec![]);
    let mut agent = Agent::new(router_with(Box::new(mock)), Vec::new());
    let cancel = CancellationToken::new();
    cancel.cancel();
    let mut sink = VecEventSink::default();
    let ctx = TurnContext::new(TurnId::next(), cancel, agent.selection());
    let err = agent.run("hi", &ctx, &mut sink).await.unwrap_err();
    assert!(err.is_cancelled());
    assert_valid_event_sequence(&sink.events);
    assert!(matches!(
        sink.events.last(),
        Some(AgentEvent::Turn(TurnEvent::Cancelled { .. }))
    ));
}

#[tokio::test]
async fn failed_turn_has_one_terminal_event() {
    let mock = MockProvider::new(vec![]);
    let mut agent = Agent::new(router_with(Box::new(mock)), Vec::new());
    let mut sink = VecEventSink::default();
    let err = run_plain(&mut agent, "hi", &mut sink).await.unwrap_err();
    assert!(!err.is_cancelled());
    assert_valid_event_sequence(&sink.events);
    assert!(matches!(
        sink.events.last(),
        Some(AgentEvent::Turn(TurnEvent::Failed { .. }))
    ));
}

fn looping_read_agent(responses: Vec<Response>) -> Agent {
    let tools: Vec<Arc<dyn Tool>> = vec![Arc::new(StubTool::new("file_read", "hello"))];
    Agent::new(router_with(Box::new(MockProvider::new(responses))), tools)
}

fn read_note(id: &str) -> Response {
    tool_response(id, "file_read", json!({"path": "note.txt"}))
}

#[tokio::test]
async fn failed_provider_request_preserves_completed_tool_steps() {
    let mut agent = looping_read_agent(vec![read_note("c1")]);
    run_plain(&mut agent, "read it", &mut NullSink)
        .await
        .unwrap_err();
    assert_eq!(agent.history().len(), 3);
    assert!(
        agent
            .history()
            .any(|message| content_has(message, "read it"))
    );
}

#[tokio::test]
async fn loop_limit_without_sender_fails() {
    let mut agent = looping_read_agent(vec![
        read_note("c1"),
        read_note("c2"),
        read_note("c3"),
        text_response("done"),
    ]);
    let mut sink = VecEventSink::default();
    let ctx = turn_ctx_with(&agent, 2);
    let err = run_with(&mut agent, "read it", &ctx, &mut sink)
        .await
        .unwrap_err();
    assert_eq!(err.message, MAX_ITERS_EXCEEDED);
    assert_valid_event_sequence(&sink.events);
    assert!(matches!(
        sink.events.last(),
        Some(AgentEvent::Turn(TurnEvent::Failed { error, .. }))
            if error.code == Code::IterationLimit
    ));
}

#[tokio::test]
async fn loop_limit_continue_runs_another_round() {
    let mut agent = looping_read_agent(vec![
        read_note("c1"),
        read_note("c2"),
        read_note("c3"),
        text_response("done"),
    ]);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let ctx = turn_ctx_with(&agent, 2).with_requests(Arc::new(tx));
    let mut sink = VecEventSink::default();
    let text = {
        let turn = agent.run("read it", &ctx, &mut sink);
        tokio::pin!(turn);

        let (id, request) = tokio::select! {
            request = rx.recv() => request.unwrap(),
            _ = &mut turn => panic!("turn completed before loop limit prompt"),
        };
        assert_eq!(id, ctx.turn_id);
        let (max_iters, responder) = loop_limit_prompt(request);
        assert_eq!(max_iters, 2);
        responder.send(LoopLimitDecision::Continue).unwrap();
        turn.await.unwrap().text()
    };
    assert_eq!(text, "done");
    assert_valid_event_sequence(&sink.events);
    assert!(matches!(
        sink.events.last(),
        Some(AgentEvent::Turn(TurnEvent::Completed { .. }))
    ));
}

#[tokio::test]
async fn loop_limit_exit_fails() {
    let mut agent = looping_read_agent(vec![
        read_note("c1"),
        read_note("c2"),
        read_note("c3"),
        text_response("done"),
    ]);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let ctx = turn_ctx_with(&agent, 2).with_requests(Arc::new(tx));
    let mut sink = VecEventSink::default();
    let err = {
        let turn = agent.run("read it", &ctx, &mut sink);
        tokio::pin!(turn);

        let (id, request) = tokio::select! {
            request = rx.recv() => request.unwrap(),
            _ = &mut turn => panic!("turn completed before loop limit prompt"),
        };
        assert_eq!(id, ctx.turn_id);
        let (_, responder) = loop_limit_prompt(request);
        responder.send(LoopLimitDecision::Exit).unwrap();
        turn.await.unwrap_err()
    };
    assert_eq!(err.message, MAX_ITERS_EXCEEDED);
    assert_valid_event_sequence(&sink.events);
    assert!(matches!(
        sink.events.last(),
        Some(AgentEvent::Turn(TurnEvent::Failed { error, .. }))
            if error.code == Code::IterationLimit
    ));
}

struct CaptureSystem {
    system: Arc<Mutex<Option<Option<String>>>>,
}

impl CaptureSystem {
    fn new() -> (Self, Arc<Mutex<Option<Option<String>>>>) {
        let system = Arc::new(Mutex::new(None));
        (
            Self {
                system: Arc::clone(&system),
            },
            system,
        )
    }
}

#[async_trait]
impl Provider for CaptureSystem {
    async fn complete(&self, req: &Request, _options: &CallOptions) -> LlmResult<Response> {
        *self.system.lock().unwrap() = Some(req.system.clone());
        Ok(text_response("ok"))
    }

    async fn stream(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> LlmResult<BoxStream<'static, LlmResult<LlmStreamEvent>>> {
        Err(ProviderError::Api {
            status: 500,
            body: "stream disabled in mock".into(),
        })
    }

    fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        ModelInfo::non_streaming(&self.provider_name(), id)
    }

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom("capture".into())
    }
}

#[tokio::test]
async fn set_system_is_reflected_in_request() {
    let (mock, seen) = CaptureSystem::new();
    let mut agent = Agent::new(router_with(Box::new(mock)), Vec::new()).with_system("hello system");
    let result = run_text(&mut agent, "hi").await;
    assert_eq!(result, "ok");
    assert_eq!(
        seen.lock().unwrap().clone(),
        Some(Some("hello system".into()))
    );
}

#[tokio::test]
async fn history_system_used_when_no_base_system() {
    let (mock, seen) = CaptureSystem::new();
    let mut agent = Agent::new(router_with(Box::new(mock)), Vec::new());
    agent.push_history(Message::system("from history"));
    let result = run_text(&mut agent, "hi").await;
    assert_eq!(result, "ok");
    assert_eq!(
        seen.lock().unwrap().clone(),
        Some(Some("from history".into()))
    );
}

struct CaptureTools {
    names: Arc<Mutex<Vec<Vec<String>>>>,
}

impl CaptureTools {
    fn new() -> (Self, Arc<Mutex<Vec<Vec<String>>>>) {
        let names = Arc::new(Mutex::new(Vec::new()));
        (
            Self {
                names: Arc::clone(&names),
            },
            names,
        )
    }
}

#[async_trait]
impl Provider for CaptureTools {
    async fn complete(&self, req: &Request, _options: &CallOptions) -> LlmResult<Response> {
        self.names
            .lock()
            .unwrap()
            .push(req.tools.iter().map(|t| t.name.clone()).collect());
        Ok(text_response("ok"))
    }

    async fn stream(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> LlmResult<BoxStream<'static, LlmResult<LlmStreamEvent>>> {
        Err(ProviderError::Api {
            status: 500,
            body: "stream disabled in mock".into(),
        })
    }

    fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        ModelInfo::non_streaming(&self.provider_name(), id)
    }

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom("capture-tools".into())
    }
}

fn checklist_policy() -> oven_js::profile::Todo {
    oven_js::profile::load(true, "")
        .unwrap()
        .checklist
        .clone()
        .unwrap()
}

fn agent_with_todo_write(provider: Box<dyn Provider>) -> Agent {
    Agent::new(router_with(provider), vec![Arc::new(TodoTool)]).with_checklist(checklist_policy())
}

fn agent_with_file_and_todo(provider: Box<dyn Provider>) -> Agent {
    Agent::new(
        router_with(provider),
        vec![
            Arc::new(StubTool::new("file_read", "hello")),
            Arc::new(TodoTool),
        ],
    )
    .with_checklist(checklist_policy())
}

#[tokio::test]
async fn default_request_omits_todo_write_tool() {
    let (mock, names) = CaptureTools::new();
    let mut agent = agent_with_todo_write(Box::new(mock));
    run_text(&mut agent, "hi").await;
    let seen = names.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    assert!(
        !seen[0].iter().any(|n| n == "todo_write"),
        "Default must hide todo_write: {:?}",
        seen[0]
    );
}

#[tokio::test]
async fn ask_request_hides_write_tools_but_keeps_bash() {
    let (mock, names) = CaptureTools::new();
    let mut agent = Agent::new(
        router_with(Box::new(mock)),
        vec![
            Arc::new(StubTool::new("file_read", "read")),
            Arc::new(StubTool::new("file_edit", "edited").with_permission(ToolPermission::Write)),
            Arc::new(StubTool::new("file_write", "written").with_permission(ToolPermission::Write)),
            Arc::new(StubTool::new("bash", "ran").with_permission(ToolPermission::Execute)),
            Arc::new(TodoTool),
        ],
    );
    agent.legacy_fixture();
    agent.set_mode(AgentMode::Ask);
    run_text(&mut agent, "hi").await;
    let names = names.lock().unwrap().clone();
    assert_eq!(names.len(), 1);
    assert!(names[0].iter().any(|name| name == "file_read"));
    assert!(names[0].iter().any(|name| name == "bash"));
    assert!(!names[0].iter().any(|name| name == "file_edit"));
    assert!(!names[0].iter().any(|name| name == "file_write"));
    assert!(!names[0].iter().any(|name| name == "todo_write"));
}

#[tokio::test]
async fn plan_request_includes_todo_write_tool() {
    let (mock, names) = CaptureTools::new();
    let mut agent = agent_with_todo_write(Box::new(mock));
    agent.set_mode(AgentMode::Plan);
    run_text(&mut agent, "hi").await;
    let seen = names.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    assert!(
        seen[0].iter().any(|n| n == "todo_write"),
        "Plan must include todo_write: {:?}",
        seen[0]
    );
}

#[tokio::test]
async fn todo_write_updates_sot_and_emits_todo_updated() {
    let todos = json!({"todos":[{"id":"a","content":"one","status":"in_progress"}]});
    let mock = MockProvider::new(vec![
        tool_response("c1", "todo_write", todos.clone()),
        text_response("done"),
    ]);
    let mut agent = agent_with_todo_write(Box::new(mock));
    agent.set_mode(AgentMode::Plan);
    let mut sink = VecEventSink::default();
    let result = run_plain(&mut agent, "plan it", &mut sink).await.unwrap();
    assert_eq!(result.text(), "done");
    assert_eq!(agent.todos().items.len(), 1);
    assert_eq!(agent.todos().items[0].id, "a");
    assert!(agent.todo_written_this_turn());

    let events = sink.events;
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::TodosChanged { todos } if todos.items[0].id == "a"
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::Tool(ToolEvent::Finished {
            result: ToolResult::Success { output },
            ..
        }) if output.contains("1 todos")
    )));
}

#[tokio::test]
async fn todo_write_error_leaves_sot_unchanged() {
    let mock = MockProvider::new(vec![
        tool_response(
            "c1",
            "todo_write",
            json!({"todos":[
                {"id":"a","content":"one","status":"in_progress"},
                {"id":"b","content":"two","status":"in_progress"}
            ]}),
        ),
        text_response("done"),
    ]);
    let mut agent = agent_with_todo_write(Box::new(mock));
    agent.set_mode(AgentMode::Plan);
    agent.set_todos(oven_proto::TodoList {
        items: vec![oven_proto::TodoItem {
            id: "keep".into(),
            content: "old".into(),
            status: oven_proto::TodoStatus::Pending,
        }],
    });
    let mut sink = VecEventSink::default();
    run_plain(&mut agent, "bad write", &mut sink).await.unwrap();
    assert_eq!(agent.todos().items[0].id, "keep");
    assert!(!agent.todo_written_this_turn());

    let events = sink.events;
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::Tool(ToolEvent::Finished {
            result: ToolResult::Failed { output: Some(output), .. },
            ..
        }) if output.starts_with("Tool todo_write failed:")
    )));
}

struct CaptureRequests {
    seen: Arc<Mutex<Vec<Request>>>,
    responses: Mutex<VecDeque<Response>>,
    entered: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    release: Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
}

impl CaptureRequests {
    fn new(responses: Vec<Response>) -> (Self, Arc<Mutex<Vec<Request>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        (
            Self {
                seen: Arc::clone(&seen),
                responses: Mutex::new(responses.into()),
                entered: Mutex::new(None),
                release: Mutex::new(None),
            },
            seen,
        )
    }
}

#[async_trait]
impl Provider for CaptureRequests {
    async fn complete(&self, req: &Request, _options: &CallOptions) -> LlmResult<Response> {
        self.seen.lock().unwrap().push(req.clone());
        if let Some(tx) = self.entered.lock().unwrap().take() {
            let _ = tx.send(());
        }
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
    ) -> LlmResult<BoxStream<'static, LlmResult<LlmStreamEvent>>> {
        Err(ProviderError::Api {
            status: 500,
            body: "stream disabled in mock".into(),
        })
    }

    fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        if id.wire_id() == "vision" {
            static VISION: std::sync::OnceLock<ModelInfo> = std::sync::OnceLock::new();
            return Some(VISION.get_or_init(|| {
                let mut info = ModelInfo::minimal("vision", self.provider_name());
                info.capabilities.supports_vision = true;
                info
            }));
        }
        ModelInfo::non_streaming(&self.provider_name(), id)
    }

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom("capture-requests".into())
    }
}

#[tokio::test]
async fn screenshot_rechecks_model_before_capture_and_delivery() {
    let (mock, seen) = CaptureRequests::new(vec![text_response("done")]);
    let mut agent = Agent::new(router_with(Box::new(mock)), vec![]).with_model("vision");
    let (tx, updates) = tokio::sync::watch::channel(agent.selection());
    let mut ctx = turn_ctx(&agent).with_selection_updates(updates);
    ctx.images.router = Some(agent.router_handle());
    assert!(ctx.supports_vision());
    tx.send_modify(|s| s.set_model("text".into()));
    assert!(ctx.attach_png("during approval".into()).is_err());
    ctx.refresh().unwrap();
    assert!(!ctx.supports_vision());
    tx.send_modify(|s| s.set_model("vision".into()));
    ctx.refresh().unwrap();
    ctx.attach_png("before switch".into()).unwrap();
    tx.send_modify(|s| s.set_model("text".into()));
    let mut sink = VecEventSink::default();
    agent.step(&mut sink, &ctx, 1).await.unwrap();
    assert!(!ctx.has_pending_image());
    assert!(sink.events.iter().any(|event| matches!(event,
        AgentEvent::Turn(TurnEvent::NoticeAppended { text }) if text.contains("Screenshot not sent")
    )));
    assert!(
        seen.lock().unwrap()[0]
            .messages
            .iter()
            .flat_map(|m| &m.content)
            .all(|block| !matches!(block, ContentBlock::Image { .. }))
    );
}

fn system_of(req: &Request) -> &str {
    req.system.as_deref().unwrap_or("")
}

fn has_plan_reminder(req: &Request) -> bool {
    req.messages
        .last()
        .is_some_and(|message| message.role == Role::User && content_has(message, "<reminder>"))
}

fn has_todo_list(req: &Request) -> bool {
    req.messages
        .iter()
        .any(|message| message.role == Role::User && content_has(message, TODO_LIST_HEADING))
}

fn tool_names(req: &Request) -> Vec<&str> {
    req.tools.iter().map(|t| t.name.as_str()).collect()
}

fn pending_item() -> oven_proto::TodoItem {
    oven_proto::TodoItem {
        id: "a".into(),
        content: "one".into(),
        status: oven_proto::TodoStatus::Pending,
    }
}

fn completed_item() -> oven_proto::TodoItem {
    oven_proto::TodoItem {
        id: "a".into(),
        content: "one".into(),
        status: oven_proto::TodoStatus::Completed,
    }
}

#[derive(Debug, Default)]
struct ParkedPrompts {
    texts: Mutex<Vec<PendingInput>>,
}

impl PendingInbox for ParkedPrompts {
    fn take(&self) -> Vec<PendingInput> {
        std::mem::take(&mut self.texts.lock().unwrap())
    }
}

fn parked(texts: Vec<PendingInput>) -> Arc<ParkedPrompts> {
    Arc::new(ParkedPrompts {
        texts: Mutex::new(texts),
    })
}

#[tokio::test]
async fn queued_prompts_are_appended_after_tool_results() {
    const FIRST: &str = "also check the tests";
    const SECOND: &str = "and the docs";
    let (mock, seen) = CaptureRequests::new(vec![
        tool_response("c1", "file_read", json!({"path": "note.txt"})),
        text_response("done"),
    ]);
    let mut agent = Agent::new(
        router_with(Box::new(mock)),
        vec![Arc::new(StubTool::new("file_read", "hello"))],
    );
    let ctx = turn_ctx(&agent).with_inbox(parked(vec![
        PendingInput::User {
            id: InputId(1),
            text: FIRST.into(),
        },
        PendingInput::User {
            id: InputId(2),
            text: SECOND.into(),
        },
    ]));
    let mut sink = VecEventSink::default();
    run_with(&mut agent, "read it", &ctx, &mut sink)
        .await
        .unwrap();

    let reqs = seen.lock().unwrap().clone();
    assert_eq!(reqs.len(), 2, "the follow-up rides the tool-result upload");
    let uploaded = &reqs[1].messages;
    let tool_at = uploaded
        .iter()
        .rposition(|message| message.role == Role::Tool)
        .expect("tool result");
    assert_eq!(uploaded[tool_at + 1].role, Role::User);
    assert!(content_has(&uploaded[tool_at + 1], FIRST));
    assert_eq!(uploaded[tool_at + 2].role, Role::User);
    assert!(content_has(&uploaded[tool_at + 2], SECOND));
    let appended: Vec<&str> = sink
        .events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Turn(TurnEvent::UserAppended { text, .. }) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(appended, [FIRST, SECOND]);
}

#[tokio::test]
async fn queued_prompt_stays_parked_when_the_turn_calls_no_tools() {
    let prompts = parked(vec![PendingInput::User {
        id: InputId(3),
        text: "later".into(),
    }]);
    let mock = MockProvider::new(vec![text_response("done")]);
    let mut agent = Agent::new(router_with(Box::new(mock)), Vec::new());
    let ctx = turn_ctx(&agent).with_inbox(Arc::clone(&prompts) as Arc<dyn PendingInbox>);
    run_with(&mut agent, "hi", &ctx, &mut VecEventSink::default())
        .await
        .unwrap();

    assert_eq!(
        prompts.texts.lock().unwrap().as_slice(),
        [PendingInput::User {
            id: InputId(3),
            text: "later".into()
        }]
    );
    assert_eq!(
        agent
            .history()
            .filter(|message| message.role == Role::User)
            .count(),
        1
    );
}

#[tokio::test]
async fn a_subagent_notice_rides_the_tool_result_upload_marked() {
    const NOTICE: &str = "explore#1: done · 3 steps, 6 tool calls · 1540 tokens · 32.4s";
    let (mock, seen) = CaptureRequests::new(vec![
        tool_response("c1", "file_read", json!({"path": "note.txt"})),
        text_response("done"),
    ]);
    let mut agent = Agent::new(
        router_with(Box::new(mock)),
        vec![Arc::new(StubTool::new("file_read", "hello"))],
    );
    let ctx = turn_ctx(&agent);
    let ctx = ctx.with_inbox(parked(vec![PendingInput::Notice {
        text: NOTICE.into(),
    }]));
    let mut sink = VecEventSink::default();
    run_with(&mut agent, "read it", &ctx, &mut sink)
        .await
        .unwrap();

    let reqs = seen.lock().unwrap().clone();
    let uploaded = &reqs[1].messages;
    let notice_at = uploaded
        .iter()
        .rposition(|message| content_has(message, NOTICE))
        .expect("the notice is uploaded");
    assert!(content_has(&uploaded[notice_at], NOTICE_MARK));
    assert_eq!(uploaded[notice_at].role, Role::User);
    assert_eq!(
        agent
            .history()
            .filter(|message| content_has(message, NOTICE_MARK))
            .count(),
        1,
        "the mark is what a reloaded transcript reads the notice back from"
    );
    let appended: Vec<&str> = sink
        .events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Turn(TurnEvent::NoticeAppended { text }) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(appended, [NOTICE]);
}

#[tokio::test]
async fn a_notice_that_outlived_its_turn_is_still_told() {
    const NOTICE: &str = "explore#1: done · 1 steps, 2 tool calls · 40 tokens · 1.0s";
    let mock = MockProvider::new(vec![
        tool_response("c1", "file_read", json!({"path": "note.txt"})),
        text_response("done"),
    ]);
    let mut agent = Agent::new(
        router_with(Box::new(mock)),
        vec![Arc::new(StubTool::new("file_read", "hello"))],
    );
    let ctx = turn_ctx(&agent).with_inbox(parked(vec![PendingInput::Notice {
        text: NOTICE.into(),
    }]));
    let mut sink = VecEventSink::default();
    run_with(&mut agent, "read it", &ctx, &mut sink)
        .await
        .unwrap();

    assert!(
        agent.history().any(|message| content_has(message, NOTICE)),
        "a subagent that finished after its turn ended still reports"
    );
    assert!(
        sink.events
            .iter()
            .any(|event| matches!(event, AgentEvent::Turn(TurnEvent::NoticeAppended { .. }))),
        "the notice is drawn as well as uploaded"
    );
}

#[tokio::test]
async fn a_resumed_turn_opens_with_what_was_waiting() {
    const NOTICE: &str = "explore#1: done · 1 steps, 2 tool calls · 40 tokens · 1.0s";
    let (mock, seen) = CaptureRequests::new(vec![text_response("it found the bug")]);
    let mut agent = Agent::new(router_with(Box::new(mock)), Vec::new());
    let ctx = turn_ctx(&agent).with_inbox(parked(vec![PendingInput::Notice {
        text: NOTICE.into(),
    }]));
    let mut sink = VecEventSink::default();
    let output = agent.resume(&ctx, &mut sink).await.unwrap();

    assert_eq!(output.response.text(), "it found the bug");
    let reqs = seen.lock().unwrap().clone();
    let last = reqs.last().unwrap().messages.last().unwrap();
    assert_eq!(last.role, Role::User);
    assert!(content_has(last, NOTICE_MARK) && content_has(last, NOTICE));
    assert!(matches!(
        sink.events.as_slice(),
        [
            AgentEvent::Turn(TurnEvent::Started),
            AgentEvent::Turn(TurnEvent::NoticeAppended { .. }),
            ..
        ]
    ));
}

#[tokio::test]
async fn resuming_with_nothing_waiting_asks_the_provider_nothing() {
    let (mock, seen) = CaptureRequests::new(vec![text_response("unused")]);
    let mut agent = Agent::new(router_with(Box::new(mock)), Vec::new());
    let ctx = turn_ctx(&agent).with_inbox(parked(Vec::new()));
    let error = agent
        .resume(&ctx, &mut VecEventSink::default())
        .await
        .unwrap_err();

    assert_eq!(error.message, super::step::NOTHING_TO_RESUME);
    assert!(seen.lock().unwrap().is_empty());
    assert_eq!(agent.history().len(), 0);
}

#[tokio::test]
async fn rewind_past_a_notice_returns_the_prompt_it_followed() {
    const NOTICE: &str = "explore#1: done · 1 steps, 2 tool calls · 40 tokens · 1.0s";
    let mock = MockProvider::new(vec![
        tool_response("c1", "file_read", json!({"path": "note.txt"})),
        text_response("done"),
    ]);
    let mut agent = Agent::new(
        router_with(Box::new(mock)),
        vec![Arc::new(StubTool::new("file_read", "hello"))],
    );
    let ctx = turn_ctx(&agent).with_inbox(parked(vec![PendingInput::Notice {
        text: NOTICE.into(),
    }]));
    run_with(&mut agent, "read it", &ctx, &mut VecEventSink::default())
        .await
        .unwrap();

    let removed = agent.rewind_last_turn().expect("the turn to rewind");
    assert!(
        content_has(&removed, "read it"),
        "the prompt the user typed comes back, not the notice"
    );
    assert!(
        !agent.history().any(|message| content_has(message, NOTICE)),
        "the notice goes with the turn it followed"
    );
}

#[tokio::test]
async fn answer_models_survive_reload_without_entering_provider_requests() {
    let mut first = text_response("first");
    first.model = "resolved-model-2026".into();
    let mut second = text_response("second");
    second.model.clear();
    let (mock, seen) = CaptureRequests::new(vec![first, second]);
    let mut agent = Agent::new(router_with(Box::new(mock)), vec![]);
    let selected = agent.model().to_string();
    run_text(&mut agent, "one").await;
    run_text(&mut agent, "two").await;
    let records = agent.history_records();
    agent.restore_history(records);
    let entries = agent.history_snapshot();
    assert!(entries[0].model.is_none());
    assert_eq!(entries[1].model.as_deref(), Some("resolved-model-2026"));
    assert!(entries[2].model.is_none());
    assert_eq!(entries[3].model.as_deref(), Some(selected.as_str()));
    let requests = seen.lock().unwrap();
    let messages = serde_json::to_string(&requests[1].messages).unwrap();
    assert!(!messages.contains("resolved-model-2026"));
}

#[tokio::test]
async fn plan_first_request_has_plan_prompt_and_todo_write() {
    let (mock, seen) = CaptureRequests::new(vec![text_response("ok")]);
    let mut agent = agent_with_todo_write(Box::new(mock)).with_system("base");
    agent.set_mode(AgentMode::Plan);
    run_text(&mut agent, "hi").await;
    let reqs = seen.lock().unwrap().clone();
    assert_eq!(reqs.len(), 1);
    assert!(system_of(&reqs[0]).contains("# Plan Mode"));
    assert!(system_of(&reqs[0]).contains("base"));
    assert!(!system_of(&reqs[0]).contains(TODO_LIST_HEADING));
    assert!(tool_names(&reqs[0]).contains(&"todo_write"));
}

#[tokio::test]
async fn default_request_omits_plan_section_and_todo_write() {
    let (mock, seen) = CaptureRequests::new(vec![text_response("ok")]);
    let mut agent = agent_with_todo_write(Box::new(mock)).with_system("base");
    run_text(&mut agent, "hi").await;
    let reqs = seen.lock().unwrap().clone();
    assert_eq!(reqs.len(), 1);
    assert!(!system_of(&reqs[0]).contains("# Plan Mode"));
    assert!(!has_plan_reminder(&reqs[0]));
    assert!(!tool_names(&reqs[0]).contains(&"todo_write"));
}

#[test]
fn set_todos_shows_checklist_without_todo_write() {
    let mut agent = Agent::new(
        router_with(Box::new(MockProvider::new(Vec::new()))),
        Vec::new(),
    )
    .with_checklist(checklist_policy());
    agent.set_todos(oven_proto::TodoList {
        items: vec![pending_item()],
    });
    let req = agent.build_request();
    let last = req.messages.last().unwrap();
    assert_eq!(last.role, Role::User);
    assert!(content_has(last, TODO_LIST_HEADING));
    assert!(!agent.history().any(|m| content_has(m, TODO_LIST_HEADING)));

    agent.set_todos(oven_proto::TodoList::default());
    let req = agent.build_request();
    assert!(!has_todo_list(&req));
}

#[test]
fn the_request_aliases_the_historys_messages() {
    let mut agent = Agent::new(
        router_with(Box::new(MockProvider::new(Vec::new()))),
        Vec::new(),
    );
    agent.push_history(Message::user_text("hi"));
    let req = agent.build_request();
    let stored = agent.shared_history();
    assert_eq!(req.messages.len(), stored.len());
    assert!(
        Arc::ptr_eq(&req.messages[0], &stored[0]),
        "the request must alias the history's messages, not copy them"
    );
}

#[tokio::test]
async fn compact_reshows_todo_list_on_the_next_request_only() {
    let (mock, _) = CaptureRequests::new(vec![text_response("the summary"), text_response("ok")]);
    let mut agent =
        Agent::new(router_with(Box::new(mock)), Vec::new()).with_checklist(checklist_policy());
    agent.push_history(Message::user_text("do the thing"));
    agent.set_todos(oven_proto::TodoList {
        items: vec![pending_item()],
    });
    agent.compact(&CancellationToken::new()).await.unwrap();

    let req = agent.build_request();
    let last = req.messages.last().unwrap();
    assert_eq!(last.role, Role::User);
    assert!(content_has(last, TODO_LIST_HEADING));

    let ctx = turn_ctx(&agent);
    agent.step(&mut NullSink, &ctx, 1).await.unwrap();
    assert!(!has_todo_list(&agent.build_request()));
}

#[tokio::test]
async fn next_turn_clears_finished_todos() {
    let (mock, seen) = CaptureRequests::new(vec![text_response("ok")]);
    let mut agent = agent_with_todo_write(Box::new(mock));
    agent.set_todos(oven_proto::TodoList {
        items: vec![completed_item()],
    });
    let mut sink = VecEventSink::default();
    run_plain(&mut agent, "next", &mut sink).await.unwrap();
    assert!(agent.todos().is_empty());
    assert!(agent.todo_written_this_turn());
    assert!(sink.events.iter().any(|e| matches!(
        e,
        AgentEvent::TodosChanged { todos } if todos.is_empty()
    )));
    let reqs = seen.lock().unwrap().clone();
    assert!(!has_todo_list(&reqs[0]));
    assert!(!system_of(&reqs[0]).contains(TODO_LIST_HEADING));
}

#[tokio::test]
async fn next_turn_keeps_open_todos() {
    let (mock, seen) = CaptureRequests::new(vec![text_response("ok")]);
    let mut agent = agent_with_todo_write(Box::new(mock));
    agent.set_todos(oven_proto::TodoList {
        items: vec![pending_item()],
    });
    run_text(&mut agent, "next").await;
    assert_eq!(agent.todos().items[0].id, "a");
    assert!(!agent.todo_written_this_turn());
    let reqs = seen.lock().unwrap().clone();
    assert!(has_todo_list(&reqs[0]));
    assert!(!system_of(&reqs[0]).contains(TODO_LIST_HEADING));
}

#[tokio::test]
async fn completing_turn_keeps_finished_list() {
    let todos = json!({"todos":[{"id":"a","content":"one","status":"completed"}]});
    let mock = MockProvider::new(vec![
        tool_response("c1", "todo_write", todos),
        text_response("done"),
    ]);
    let mut agent = agent_with_todo_write(Box::new(mock));
    agent.set_mode(AgentMode::Plan);
    run_text(&mut agent, "plan it").await;
    assert_eq!(agent.todos().items.len(), 1);
    assert_eq!(
        agent.todos().items[0].status,
        oven_proto::TodoStatus::Completed
    );
}

#[tokio::test]
async fn in_flight_set_mode_applies_to_next_step() {
    let tmp = tmp_dir();
    std::fs::write(tmp.path().join("note.txt"), "hello").unwrap();

    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let (mock, seen) = CaptureRequests::new(vec![
        tool_response("c1", "file_read", json!({"path": "note.txt"})),
        text_response("done"),
    ]);
    *mock.entered.lock().unwrap() = Some(entered_tx);
    *mock.release.lock().unwrap() = Some(release_rx);

    let mut agent = agent_with_file_and_todo(Box::new(mock));
    assert_eq!(agent.mode(), AgentMode::Agent);

    let mut sink = NullSink;
    let (tx, updates) = tokio::sync::watch::channel(agent.selection());
    let ctx = turn_ctx(&agent).with_selection_updates(updates);
    let run = agent.run("read it", &ctx, &mut sink);
    tokio::pin!(run);
    tokio::select! {
        _ = entered_rx => {}
        _ = &mut run => panic!("turn finished before first complete awaited"),
    }
    tx.send_modify(|selection| selection.set_mode(AgentMode::Plan));
    drop(release_tx);
    assert_eq!(run.await.unwrap().text(), "done");

    let reqs = seen.lock().unwrap().clone();
    assert_eq!(reqs.len(), 2);
    assert!(!system_of(&reqs[0]).contains("# Plan Mode"));
    assert!(!tool_names(&reqs[0]).contains(&"todo_write"));
    assert!(system_of(&reqs[1]).contains("# Plan Mode"));
    assert!(tool_names(&reqs[1]).contains(&"todo_write"));
}

#[tokio::test]
async fn one_tool_round_without_todo_write_does_not_remind() {
    let tmp = tmp_dir();
    std::fs::write(tmp.path().join("note.txt"), "hello").unwrap();

    let (mock, seen) = CaptureRequests::new(vec![
        tool_response("c1", "file_read", json!({"path": "note.txt"})),
        text_response("done"),
    ]);
    let mut agent = agent_with_file_and_todo(Box::new(mock));
    agent.set_mode(AgentMode::Plan);
    agent.set_todos(oven_proto::TodoList {
        items: vec![pending_item()],
    });
    run_text(&mut agent, "read it").await;

    let reqs = seen.lock().unwrap().clone();
    assert_eq!(reqs.len(), 2);
    assert!(system_of(&reqs[0]).contains("# Plan Mode"));
    assert!(!has_plan_reminder(&reqs[0]));
    assert!(has_todo_list(&reqs[0]));
    assert!(!has_plan_reminder(&reqs[1]));
    assert!(!has_todo_list(&reqs[1]));
    assert!(!system_of(&reqs[1]).contains("<reminder>"));
    assert!(!system_of(&reqs[1]).contains(TODO_LIST_HEADING));
    assert!(!agent.history().any(|m| content_has(m, "<reminder>")));
    assert!(!agent.history().any(|m| content_has(m, TODO_LIST_HEADING)));
}

#[tokio::test]
async fn reminder_clears_after_successful_todo_write() {
    let tmp = tmp_dir();
    std::fs::write(tmp.path().join("note.txt"), "hello").unwrap();

    let todos = json!({"todos":[{"id":"a","content":"one","status":"completed"}]});
    let (mock, seen) = CaptureRequests::new(vec![
        tool_response("c1", "file_read", json!({"path": "note.txt"})),
        tool_response("c2", "todo_write", todos),
        text_response("done"),
    ]);
    let mut agent = agent_with_file_and_todo(Box::new(mock));
    agent.set_mode(AgentMode::Plan);
    agent.set_todos(oven_proto::TodoList {
        items: vec![pending_item()],
    });
    run_text(&mut agent, "do it").await;

    let reqs = seen.lock().unwrap().clone();
    assert_eq!(reqs.len(), 3);
    assert!(!has_plan_reminder(&reqs[0]));
    assert!(has_todo_list(&reqs[0]));
    assert!(!has_plan_reminder(&reqs[1]));
    assert!(!has_todo_list(&reqs[1]));
    assert!(!has_plan_reminder(&reqs[2]));
    assert!(has_todo_list(&reqs[2]));
    assert!(content_has(reqs[2].messages.last().unwrap(), "completed"));
    assert!(!system_of(&reqs[2]).contains(TODO_LIST_HEADING));
}

#[tokio::test]
async fn plan_uses_history_system_when_no_base_system() {
    let (mock, seen) = CaptureRequests::new(vec![text_response("ok")]);
    let mut agent = agent_with_todo_write(Box::new(mock));
    agent.push_history(Message::system("from history"));
    agent.set_mode(AgentMode::Plan);
    run_text(&mut agent, "hi").await;
    let reqs = seen.lock().unwrap().clone();
    assert_eq!(reqs.len(), 1);
    assert!(system_of(&reqs[0]).contains("from history"));
    assert!(system_of(&reqs[0]).contains("# Plan Mode"));
    assert!(tool_names(&reqs[0]).contains(&"todo_write"));
}

#[tokio::test]
async fn leaving_plan_keeps_list_drops_prompt_and_reminder() {
    let tmp = tmp_dir();
    std::fs::write(tmp.path().join("note.txt"), "hello").unwrap();

    let (mock, seen) = CaptureRequests::new(vec![
        tool_response("c1", "file_read", json!({"path": "note.txt"})),
        text_response("done"),
        text_response("later"),
    ]);
    let mut agent = agent_with_file_and_todo(Box::new(mock));
    agent.set_mode(AgentMode::Plan);
    agent.set_todos(oven_proto::TodoList {
        items: vec![pending_item()],
    });
    run_text(&mut agent, "read it").await;
    agent.set_mode(AgentMode::Agent);
    run_text(&mut agent, "next").await;

    let reqs = seen.lock().unwrap().clone();
    assert_eq!(reqs.len(), 3);
    assert!(!has_plan_reminder(&reqs[1]));
    assert!(!has_todo_list(&reqs[2]));
    assert_eq!(agent.todos().items[0].id, "a");
    assert!(!system_of(&reqs[2]).contains("# Plan Mode"));
    assert!(!has_plan_reminder(&reqs[2]));
    assert!(!tool_names(&reqs[2]).contains(&"todo_write"));
}

#[tokio::test]
async fn rewind_clears_todo_notice() {
    let tmp = tmp_dir();
    std::fs::write(tmp.path().join("note.txt"), "hello").unwrap();

    let (mock, seen) = CaptureRequests::new(vec![
        tool_response("c1", "file_read", json!({"path": "note.txt"})),
        text_response("done"),
        text_response("again"),
    ]);
    let mut agent = agent_with_file_and_todo(Box::new(mock));
    agent.set_mode(AgentMode::Plan);
    agent.set_todos(oven_proto::TodoList {
        items: vec![pending_item()],
    });
    run_text(&mut agent, "read it").await;
    assert!(agent.rewind_last_turn().is_some());
    run_text(&mut agent, "again").await;

    let reqs = seen.lock().unwrap().clone();
    assert_eq!(reqs.len(), 3);
    assert!(!has_plan_reminder(&reqs[1]));
    assert!(!has_plan_reminder(&reqs[2]));
    assert!(!has_todo_list(&reqs[2]));
    assert!(system_of(&reqs[2]).contains("# Plan Mode"));
}

#[tokio::test]
async fn clear_history_clears_todo_misses() {
    let tmp = tmp_dir();
    std::fs::write(tmp.path().join("note.txt"), "hello").unwrap();

    let (mock, seen) = CaptureRequests::new(vec![
        tool_response("c1", "file_read", json!({"path": "note.txt"})),
        text_response("done"),
        text_response("fresh"),
    ]);
    let mut agent = agent_with_file_and_todo(Box::new(mock));
    agent.set_mode(AgentMode::Plan);
    agent.set_todos(oven_proto::TodoList {
        items: vec![pending_item()],
    });
    run_text(&mut agent, "read it").await;
    agent.clear_history();
    agent.set_todos(oven_proto::TodoList {
        items: vec![pending_item()],
    });
    run_text(&mut agent, "fresh").await;

    let reqs = seen.lock().unwrap().clone();
    assert_eq!(reqs.len(), 3);
    assert!(!has_plan_reminder(&reqs[1]));
    assert!(!has_plan_reminder(&reqs[2]));
}

#[tokio::test]
async fn todo_list_is_sent_only_after_it_changes() {
    let tmp = tmp_dir();
    std::fs::write(tmp.path().join("note.txt"), "hello").unwrap();
    let first = json!({"todos":[{"id":"a","content":"one","status":"pending"}]});
    let second = json!({"todos":[{"id":"a","content":"one","status":"completed"}]});
    let (mock, seen) = CaptureRequests::new(vec![
        tool_response("c1", "todo_write", first),
        tool_response("c2", "file_read", json!({"path": "note.txt"})),
        tool_response("c3", "todo_write", second),
        text_response("done"),
    ]);
    let mut agent = agent_with_file_and_todo(Box::new(mock));
    agent.set_mode(AgentMode::Plan);
    run_text(&mut agent, "plan it").await;

    let reqs = seen.lock().unwrap().clone();
    assert_eq!(reqs.len(), 4);
    assert!(!has_todo_list(&reqs[0]));
    assert!(has_todo_list(&reqs[1]));
    assert!(content_has(reqs[1].messages.last().unwrap(), "[pending]"));
    assert!(!has_plan_reminder(&reqs[1]));
    assert!(!has_todo_list(&reqs[2]));
    assert!(!has_plan_reminder(&reqs[2]));
    assert!(has_todo_list(&reqs[3]));
    assert!(content_has(reqs[3].messages.last().unwrap(), "[completed]"));
    assert!(!has_plan_reminder(&reqs[3]));
    assert!(!agent.history().any(|m| content_has(m, TODO_LIST_HEADING)));
}

#[tokio::test]
async fn reminder_waits_for_the_miss_threshold() {
    let misses = usize::from(checklist_policy().after);
    let tmp = tmp_dir();
    std::fs::write(tmp.path().join("note.txt"), "hello").unwrap();
    let mut responses = file_read_rounds(misses + 1);
    responses.push(text_response("done"));
    let (mock, seen) = CaptureRequests::new(responses);
    let mut agent = agent_with_file_and_todo(Box::new(mock));
    agent.set_mode(AgentMode::Plan);
    agent.set_todos(oven_proto::TodoList {
        items: vec![pending_item()],
    });
    run_text(&mut agent, "read it").await;

    let reqs = seen.lock().unwrap().clone();
    assert_eq!(reqs.len(), misses + 2);
    for req in &reqs[..misses] {
        assert!(!has_plan_reminder(req));
    }
    assert!(has_plan_reminder(&reqs[misses]));
    assert!(!has_plan_reminder(&reqs[misses + 1]));
    assert!(!system_of(&reqs[misses]).contains("<reminder>"));
    assert!(!agent.history().any(|m| content_has(m, "<reminder>")));
}

#[tokio::test]
async fn todo_write_resets_the_reminder_streak() {
    let misses = usize::from(checklist_policy().after);
    let tmp = tmp_dir();
    std::fs::write(tmp.path().join("note.txt"), "hello").unwrap();
    let todos = json!({"todos":[{"id":"a","content":"one","status":"in_progress"}]});
    let mut responses = file_read_rounds(misses - 1);
    responses.push(tool_response("w", "todo_write", todos));
    responses.push(tool_response(
        "c-after",
        "file_read",
        json!({"path": "note.txt"}),
    ));
    responses.push(text_response("done"));
    let (mock, seen) = CaptureRequests::new(responses);
    let mut agent = agent_with_file_and_todo(Box::new(mock));
    agent.set_mode(AgentMode::Plan);
    agent.set_todos(oven_proto::TodoList {
        items: vec![pending_item()],
    });
    run_text(&mut agent, "read it").await;

    let reqs = seen.lock().unwrap().clone();
    assert_eq!(reqs.len(), misses + 2);
    assert!(reqs.iter().all(|req| !has_plan_reminder(req)));
    assert!(has_todo_list(&reqs[misses]));
}

#[tokio::test]
async fn rewind_clears_a_reminder_streak() {
    let misses = usize::from(checklist_policy().after);
    let tmp = tmp_dir();
    std::fs::write(tmp.path().join("note.txt"), "hello").unwrap();
    let mut responses = file_read_rounds(misses - 1);
    responses.push(text_response("done"));
    responses.push(tool_response(
        "c-again",
        "file_read",
        json!({"path": "note.txt"}),
    ));
    responses.push(text_response("again"));
    let (mock, seen) = CaptureRequests::new(responses);
    let mut agent = agent_with_file_and_todo(Box::new(mock));
    agent.set_mode(AgentMode::Plan);
    agent.set_todos(oven_proto::TodoList {
        items: vec![pending_item()],
    });
    run_text(&mut agent, "read it").await;
    assert!(agent.rewind_last_turn().is_some());
    run_text(&mut agent, "again").await;

    let reqs = seen.lock().unwrap().clone();
    assert_eq!(reqs.len(), misses + 2);
    assert!(reqs.iter().all(|req| !has_plan_reminder(req)));
}

#[tokio::test]
async fn a_reply_with_no_answer_fails_the_turn() {
    let mut agent = Agent::new(
        router_with(Box::new(MockProvider::new(vec![empty_response()]))),
        Vec::new(),
    );
    let mut sink = VecEventSink::default();

    let error = run_plain(&mut agent, "hi", &mut sink).await.unwrap_err();

    assert_eq!(error.message, REPLY_EMPTY);
    assert!(
        matches!(
            sink.events.last(),
            Some(AgentEvent::Turn(TurnEvent::Failed { .. }))
        ),
        "the turn must say it failed: {:?}",
        sink.events
    );
    assert_eq!(
        agent.history().len(),
        1,
        "a reply with no answer stays out of the conversation"
    );
}

#[tokio::test]
async fn a_reply_cut_off_by_the_token_limit_fails_the_turn() {
    let mut agent = Agent::new(
        router_with(Box::new(MockProvider::new(vec![cut_off_response(
            "half a sen",
        )]))),
        Vec::new(),
    );
    let mut sink = VecEventSink::default();

    let error = run_plain(&mut agent, "hi", &mut sink).await.unwrap_err();

    assert_eq!(error.message, REPLY_CUT_OFF);
    assert!(
        matches!(
            sink.events.last(),
            Some(AgentEvent::Turn(TurnEvent::Failed { .. }))
        ),
        "the turn must say it failed: {:?}",
        sink.events
    );
}

#[tokio::test]
async fn a_rejected_reply_says_what_the_provider_sent() {
    let mut response = empty_response();
    response.content = vec![ContentBlock::thinking("the model thinks")];
    response.usage = Some(Usage {
        input_tokens: 1200,
        output_tokens: 653,
        cache_read_tokens: None,
        reasoning_tokens: 653,
    });
    let mut agent = Agent::new(
        router_with(Box::new(MockProvider::new(vec![response]))),
        Vec::new(),
    );
    let mut sink = VecEventSink::default();

    run_plain(&mut agent, "hi", &mut sink).await.unwrap_err();

    let rejected = sink
        .events
        .iter()
        .find_map(|event| match event {
            AgentEvent::Turn(TurnEvent::StepRejected {
                index,
                error,
                stop_reason,
                blocks,
                usage,
                ..
            }) => Some((*index, error.clone(), *stop_reason, *blocks, *usage)),
            _ => None,
        })
        .expect("the turn says the reply was rejected");
    assert_eq!(rejected.0, 1, "the rejection names its step");
    assert_eq!(rejected.1.message, REPLY_EMPTY);
    assert_eq!(rejected.2, Some(StopReason::EndTurn));
    assert_eq!(rejected.3, 1, "the provider sent one block");
    assert_eq!(rejected.4.map(|usage| usage.output_tokens), Some(653));
}

/// Fails the first call with a rate limit, then answers.
struct FlakyOnce {
    calls: AtomicU32,
    answer: Response,
    /// How long the answering attempt takes.
    delay: Duration,
}

#[async_trait]
impl Provider for FlakyOnce {
    async fn complete(&self, _req: &Request, _options: &CallOptions) -> LlmResult<Response> {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            return Err(ProviderError::Api {
                status: 429,
                body: "slow down".into(),
            });
        }
        tokio::time::sleep(self.delay).await;
        Ok(self.answer.clone())
    }

    async fn stream(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> LlmResult<BoxStream<'static, LlmResult<LlmStreamEvent>>> {
        Err(ProviderError::Api {
            status: 500,
            body: "stream disabled in mock".into(),
        })
    }

    fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        ModelInfo::non_streaming(&self.provider_name(), id)
    }

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom("flaky".into())
    }
}

/// The retries a turn reported, in the order it reported them.
fn reported_retries(sink: &VecEventSink) -> Vec<(u32, u64, Option<u16>)> {
    sink.events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Turn(TurnEvent::ProviderRetried {
                retry,
                waited_ms,
                status,
            }) => Some((*retry, *waited_ms, *status)),
            _ => None,
        })
        .collect()
}

/// A sink that keeps the moment every event was stamped with.
#[derive(Default)]
struct TimedSink {
    stamped: Vec<(u64, AgentEvent)>,
}

impl EventSink for TimedSink {
    fn emit(&mut self, event: AgentEvent) {
        self.stamped.push((oven_host::monotonic_ms(), event));
    }

    fn emit_at(&mut self, elapsed_ms: u64, event: AgentEvent) {
        self.stamped.push((elapsed_ms, event));
    }
}

fn router_retrying(provider: Box<dyn Provider>) -> Router {
    let mut router = Router::new();
    router.register(provider);
    router.with_retry_policy(
        RetryPolicy::new()
            .with_retries(1)
            .with_base_backoff(Duration::from_millis(2)),
    );
    router
}

#[tokio::test]
async fn a_retried_call_is_reported() {
    let mut agent = Agent::new(
        router_retrying(Box::new(FlakyOnce {
            calls: AtomicU32::new(0),
            answer: text_response("done"),
            delay: Duration::ZERO,
        })),
        Vec::new(),
    );
    let mut sink = VecEventSink::default();

    run_plain(&mut agent, "go", &mut sink).await.unwrap();

    assert_eq!(
        reported_retries(&sink),
        vec![(1, 2, Some(429))],
        "the turn says what the retry cost"
    );
}

#[tokio::test]
async fn a_call_that_was_not_retried_is_not_reported() {
    let mut agent = Agent::new(
        router_retrying(Box::new(MockProvider::new(vec![text_response("done")]))),
        Vec::new(),
    );
    let mut sink = VecEventSink::default();

    run_plain(&mut agent, "go", &mut sink).await.unwrap();

    assert!(
        reported_retries(&sink).is_empty(),
        "nothing was retried, so nothing is reported"
    );
}

#[tokio::test]
async fn a_retry_is_stamped_where_the_wait_happened() {
    let mut agent = Agent::new(
        router_retrying(Box::new(FlakyOnce {
            calls: AtomicU32::new(0),
            answer: text_response("done"),
            delay: Duration::from_millis(50),
        })),
        Vec::new(),
    );
    let mut sink = TimedSink::default();

    run_plain(&mut agent, "go", &mut sink).await.unwrap();

    let (moment, _) = sink
        .stamped
        .iter()
        .find(|(_, event)| matches!(event, AgentEvent::Turn(TurnEvent::ProviderRetried { .. })))
        .expect("the turn reports the retry");
    let last = sink.stamped.last().expect("the turn reported something").0;
    assert!(
        last - moment >= 40,
        "the retry is stamped where the wait was, not where the call ended: {moment} vs {last}"
    );
}

#[derive(Debug)]
struct ReviewHook {
    cancel_at: Option<usize>,
}

#[async_trait]
impl crate::TurnHooks for ReviewHook {
    async fn before_turn(&self, _: &TurnContext) -> String {
        String::new()
    }
    async fn context(&self, _: &TurnContext, _: usize) -> Result<crate::StepOptions, String> {
        Ok(Default::default())
    }
    async fn before_tool(
        &self,
        _: &TurnContext,
        _: &str,
        _: &serde_json::Value,
    ) -> Result<(), String> {
        Ok(())
    }
    async fn after_step(&self, _: &TurnContext, _: usize, _: &crate::Step) {}
    async fn finish(
        &self,
        ctx: &TurnContext,
        index: usize,
        _: &crate::Step,
    ) -> crate::FinishDecision {
        if self.cancel_at == Some(index) {
            ctx.cancellation.cancel();
            return std::future::pending().await;
        }
        if index == 1 {
            crate::FinishDecision::Continue("review".into(), Vec::new())
        } else {
            crate::FinishDecision::Accept
        }
    }
}

#[tokio::test]
async fn review_hook_cancellation_discards_only_the_pending_candidate() {
    for index in [1, 2] {
        let mut agent = looping_read_agent(vec![text_response("first"), text_response("second")]);
        let mut ctx = turn_ctx(&agent);
        ctx.hooks = Some(Arc::new(ReviewHook {
            cancel_at: Some(index),
        }));
        let mut sink = VecEventSink::default();
        let result =
            tokio::time::timeout(Duration::from_secs(2), agent.run("review", &ctx, &mut sink))
                .await
                .unwrap();
        assert!(result.unwrap_err().is_cancelled());
        assert_valid_event_sequence(&sink.events);
        assert!(
            matches!(&sink.events[sink.events.len()-2],AgentEvent::Turn(TurnEvent::StepFinished{stop: StepStop::CandidateDiscarded,index: i,..}) if *i==index)
        );
        let answers: Vec<_> = agent
            .history()
            .filter(|m| m.role == Role::Assistant)
            .map(|m| m.text())
            .collect();
        assert_eq!(answers.len(), index - 1);
        if index == 2 {
            assert_eq!(answers[0], "first");
        }
    }
}

#[tokio::test]
async fn review_hook_continuation_respects_the_loop_limit() {
    for decision in [LoopLimitDecision::Continue, LoopLimitDecision::Exit] {
        let mut agent = looping_read_agent(vec![text_response("first"), text_response("second")]);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut ctx = turn_ctx_with(&agent, 1).with_requests(Arc::new(tx));
        ctx.hooks = Some(Arc::new(ReviewHook { cancel_at: None }));
        let mut sink = VecEventSink::default();
        let result = {
            let turn = agent.run("review", &ctx, &mut sink);
            tokio::pin!(turn);
            let (_, request) = tokio::select! {
                request=rx.recv()=>request.unwrap(),
                _=&mut turn=>panic!("review bypassed user budget")
            };
            let (limit, respond) = loop_limit_prompt(request);
            assert_eq!(limit, 1);
            respond.send(decision).unwrap();
            turn.await
        };
        match decision {
            LoopLimitDecision::Continue => assert_eq!(result.unwrap().text(), "second"),
            LoopLimitDecision::Exit => assert_eq!(result.unwrap_err().message, MAX_ITERS_EXCEEDED),
        }
        assert_valid_event_sequence(&sink.events);
    }
}

#[path = "discovery/replay.rs"]
mod discovery_replay;
