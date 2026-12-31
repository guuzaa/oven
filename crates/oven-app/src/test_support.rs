use crate::{App, AppBuilder, runtime::spawn_runtime};
use async_trait::async_trait;
use futures::stream::BoxStream;
use oven_llm::{
    CallOptions, ContentBlock, ModelId, ModelInfo, Provider, ProviderError, ProviderName, Request,
    Response, Result as LlmResult, Role, StopReason, StreamEvent, ToolUse, Usage,
};
use oven_proto::{
    AgentEvent, AppId, AppState, ApprovalSpec, SESSION_FORMAT_VERSION, SessionMeta, ToolEvent,
    ToolView, UserRequestId,
};
use std::{collections::VecDeque, fs, path::Path, sync::Mutex};

pub(crate) fn sleep_command(seconds: u64) -> String {
    if cfg!(windows) {
        format!("Start-Sleep -Seconds {seconds}")
    } else {
        format!("sleep {seconds}")
    }
}

pub(crate) const READ_MARKER: &str = if cfg!(windows) {
    "Get-Content -Raw marker.txt"
} else {
    "cat marker.txt"
};

/// Tests that only script complete() share the same non-streaming model and stream fallback.
pub(crate) trait Completion: Send + Sync + Sized + 'static {
    const STREAM_ERROR: &'static str = "stream disabled in mock";

    fn complete(
        &self,
        req: &Request,
        options: &CallOptions,
    ) -> impl Future<Output = LlmResult<Response>> + Send;

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom("mock".into())
    }

    fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        ModelInfo::non_streaming(&self.provider_name(), id)
    }

    fn boxed(self) -> Box<dyn Provider> {
        Box::new(NonStreaming(self))
    }
}

struct NonStreaming<T>(T);

pub(crate) fn scripted(replies: Vec<Response>) -> Box<dyn Provider> {
    Mutex::new(VecDeque::from(replies)).boxed()
}

impl Completion for Mutex<VecDeque<Response>> {
    async fn complete(&self, _req: &Request, _options: &CallOptions) -> LlmResult<Response> {
        self.lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| ProviderError::Api {
                status: 500,
                body: "no more mock responses".into(),
            })
    }
}

#[async_trait]
impl<T: Completion> Provider for NonStreaming<T> {
    async fn complete(&self, req: &Request, options: &CallOptions) -> LlmResult<Response> {
        self.0.complete(req, options).await
    }

    async fn stream(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> LlmResult<BoxStream<'static, LlmResult<StreamEvent>>> {
        Err(ProviderError::Api {
            status: 500,
            body: T::STREAM_ERROR.into(),
        })
    }

    fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        self.0.resolve_model(id)
    }

    fn provider_name(&self) -> ProviderName {
        self.0.provider_name()
    }
}

pub(crate) fn pending_approval(state: &AppState) -> (UserRequestId, ToolView, ApprovalSpec) {
    let Some((
        _,
        AgentEvent::Tool(ToolEvent::ApprovalRequested {
            request_id,
            view,
            spec: Some(spec),
            ..
        }),
    )) = &state.pending_request
    else {
        panic!("expected a pending approval with a scope");
    };
    (*request_id, view.clone(), spec.clone())
}

pub(crate) fn test_meta(root: impl Into<String>, working_dir: Option<String>) -> SessionMeta {
    SessionMeta {
        archive: None,
        title: None,
        root: root.into(),
        working_dir,
        created_at: 1,
        format_version: SESSION_FORMAT_VERSION,
    }
}

pub(crate) const fn usage(input_tokens: u32, output_tokens: u32) -> Usage {
    Usage {
        input_tokens,
        output_tokens,
        cache_read_tokens: None,
        reasoning_tokens: 0,
    }
}

/// A response that reports its own token usage, so a test can tell whose
/// usage reached published state.
pub(crate) fn text_reply(text: &str, usage: Usage) -> Response {
    Response {
        id: "resp".into(),
        model: "mock".into(),
        role: Role::Assistant,
        content: vec![ContentBlock::text(text)],
        stop_reason: Some(StopReason::EndTurn),
        usage: Some(usage),
    }
}

pub(crate) fn tool_reply(id: &str, name: &str, input: serde_json::Value, usage: Usage) -> Response {
    Response {
        id: "resp".into(),
        model: "mock".into(),
        role: Role::Assistant,
        content: vec![ContentBlock::ToolUse(ToolUse::new(id, name, input))],
        stop_reason: Some(StopReason::ToolUse),
        usage: Some(usage),
    }
}

pub(crate) async fn spawn_app(app: &AppBuilder, provider: Box<dyn Provider>) -> App {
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

pub(crate) fn write_fixture(root: &Path, name: &str, contents: impl AsRef<[u8]>) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}
