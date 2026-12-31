use crate::test_support::MockProvider;
use async_trait::async_trait;

use mockall::mock;
use oven_llm::{
    ContentBlock as LlmContentBlock, Provider, Response, Role, StopReason, ToolUse, Usage,
};

use crate::AppBuilder;
use crate::capabilities::mcp::{McpRegistry, client::*};
use crate::core::config::AppConfig;
use crate::runtime::spawn_runtime;
use oven_proto::AppId;

#[test]
fn tool_name_sanitizes_server_id() {
    assert_eq!(
        mcp_tool_name("my.server", "read_file"),
        "my_server_read_file"
    );
    assert_eq!(
        mcp_tool_name("filesystem", "read_file"),
        "filesystem_read_file"
    );
}

#[test]
fn tool_name_is_capped() {
    let long = "x".repeat(100);
    let name = mcp_tool_name("server", &long);
    assert_eq!(name.len(), MAX_TOOL_NAME);
    assert!(name.starts_with("server_"));
}

#[test]
fn tool_name_keeps_multibyte_tool_names_valid() {
    let name = mcp_tool_name("s", "工具");
    assert_eq!(name, "s_工具");
}

#[test]
fn formats_error_results() {
    let mut result = CallToolResult::success(vec![ContentBlock::text("boom")]);
    result.is_error = Some(true);
    assert_eq!(format_result(&result), "[mcp error] boom");
}

mock! {
    pub Caller {}
    #[async_trait]
    impl McpCaller for Caller {
        async fn call_tool(&self, params: CallToolRequestParams) -> Result<CallToolResult, String>;
    }
}

mock! {
    pub Connector {}
    #[async_trait]
    impl McpConnector for Connector {
        async fn connect(&self, registry: &McpRegistry, _root: &std::path::Path)
            -> Result<Vec<McpTool>, String>;
    }
}

fn usage(input: u32, output: u32) -> Usage {
    Usage {
        input_tokens: input,
        output_tokens: output,
        cache_read_tokens: None,
        reasoning_tokens: 0,
    }
}

fn text_response(text: &str) -> Response {
    Response {
        id: "resp".into(),
        model: "mock".into(),
        role: Role::Assistant,
        content: vec![LlmContentBlock::text(text)],
        stop_reason: Some(StopReason::EndTurn),
        usage: Some(usage(1, 1)),
    }
}

async fn spawn_app(app: &AppBuilder, provider: Box<dyn Provider>) -> crate::App {
    let agent = app.build_agent_with_provider(provider).await.unwrap();
    spawn_runtime(
        AppId::next(),
        agent,
        None,
        app.root().to_path_buf(),
        app.config().clone(),
        None,
    )
}

fn tool_context() -> TurnContext {
    use oven_agent::{CancellationToken, Selection};
    use oven_llm::ModelId;
    use oven_proto::{AgentMode, TurnId};
    TurnContext::new(
        TurnId::next(),
        CancellationToken::new(),
        Selection::new(AgentMode::Agent, ModelId::from("test"), None),
    )
}

struct SilentCaller;

#[async_trait]
impl McpCaller for SilentCaller {
    async fn call_tool(&self, _: CallToolRequestParams) -> Result<CallToolResult, String> {
        std::future::pending().await
    }
}

#[tokio::test(start_paused = true)]
async fn silent_server_times_out_only_its_call() {
    let cx = tool_context();
    let tool = McpTool::new(
        "local",
        "echo",
        "",
        Arc::new(serde_json::json!({})),
        Arc::new(SilentCaller),
    );
    let start = tokio::time::Instant::now();
    let error = tokio::time::timeout(
        CALL_TIMEOUT + Duration::from_secs(1),
        tool.run(&serde_json::json!({}), &cx),
    )
    .await
    .unwrap()
    .unwrap_err();
    assert!(error.message.contains("timed out"), "{error}");
    assert!(start.elapsed() >= CALL_TIMEOUT);
    assert!(!cx.cancellation.is_cancelled());
}

#[tokio::test]
async fn remote_error_is_a_failed_tool_result() {
    let mut caller = MockCaller::new();
    caller.expect_call_tool().times(1).returning(|_| {
        Ok(CallToolResult::error(vec![ContentBlock::text(
            "unavailable",
        )]))
    });
    let tool = McpTool::new(
        "local",
        "echo",
        "",
        Arc::new(serde_json::json!({})),
        Arc::new(caller),
    );
    let error = tool
        .run(&serde_json::json!({}), &tool_context())
        .await
        .unwrap_err();
    assert!(error.message.contains("unavailable"));
}

#[tokio::test]
async fn non_object_arguments_never_reach_the_server() {
    let cx = tool_context();
    let tool = McpTool::new(
        "local",
        "echo",
        "",
        Arc::new(serde_json::json!({})),
        Arc::new(MockCaller::new()),
    );
    let err = tool.run(&Value::Null, &cx).await.unwrap_err();
    assert!(
        err.message
            .contains("mcp:local: arguments must be an object")
    );
}

#[tokio::test]
async fn unusable_transports_fail_before_discovery() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = McpServerConfig {
        command: dir.path().join("missing").to_string_lossy().into_owned(),
        url: Some("  ".into()),
        ..Default::default()
    };
    assert!(
        matches!(connect_stdio("test", &cfg, dir.path()).await, Err(e) if e.starts_with("spawn:"))
    );
    assert!(matches!(connect_http("test", &cfg).await, Err(e) if e == "missing url"));
    // A successful spawn does not imply the child speaks MCP.
    cfg.command = std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    cfg.args = vec!["--help".into()];
    assert!(
        matches!(connect_stdio("test", &cfg, dir.path()).await, Err(e) if e.starts_with("handshake:"))
    );
    cfg.url = Some("http://127.0.0.1/".into());
    cfg.headers
        .insert("authorization".into(), "secret\nvalue".into());
    let error = connect_http("test", &cfg).await.err().unwrap();
    assert!(error.contains("invalid header value for 'authorization'"));
    assert!(!error.contains("secret"));
}

#[tokio::test]
async fn failed_http_handshake_is_distinct_from_a_missing_server_command() {
    let server = wiremock::MockServer::start().await;
    let cfg = McpServerConfig {
        url: Some(server.uri()),
        ..Default::default()
    };
    let error = connect_http("test", &cfg).await.err().unwrap();
    assert!(error.starts_with("handshake:"), "{error}");
}

#[tokio::test]
async fn mcp_tools_mounted_on_agent() {
    let mut connector = MockConnector::new();
    connector.expect_connect().times(1).returning(|_, _| {
        let mut caller = MockCaller::new();
        caller.expect_call_tool().times(1).returning(|_| {
            Ok(CallToolResult::success(vec![ContentBlock::text(
                "echo: hi",
            )]))
        });
        Ok(vec![McpTool::new(
            "test",
            "echo",
            "Echo the given text back",
            Arc::new(serde_json::json!({"type": "object"})),
            Arc::new(caller),
        )])
    });

    let tmp = tempdir::TempDir::new("mcp-agent").unwrap();
    let mut cfg = AppConfig::default();
    cfg.mcps.insert(
        "test".to_string(),
        crate::McpServerConfig {
            command: "ignored".into(),
            args: vec![],
            env: Default::default(),
            ..Default::default()
        },
    );
    let app = AppBuilder::legacy_fixture(tmp.path())
        .with_config(cfg)
        .await
        .with_mcp_connector(Arc::new(connector));

    let mock = MockProvider::new(vec![
        Response {
            id: "r1".into(),
            model: "mock".into(),
            role: Role::Assistant,
            content: vec![LlmContentBlock::ToolUse(ToolUse::new(
                "call-1",
                "test_echo",
                serde_json::json!({"text": "hi"}),
            ))],
            stop_reason: Some(StopReason::ToolUse),
            usage: Some(usage(2, 1)),
        },
        text_response("done"),
    ]);

    let handle = spawn_app(&app, Box::new(mock)).await;
    let out = handle.prompt("use the echo tool").await.unwrap();
    handle.shutdown().await;
    assert_eq!(out, "done");
}

#[tokio::test]
async fn mcp_http_server_mounted_on_agent() {
    use oven_agent::CancellationToken;
    use rmcp::model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ListToolsResult,
        PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
    };
    use rmcp::service::{RequestContext, RoleServer};
    use rmcp::transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    };
    use rmcp::{ErrorData as McpError, ServerHandler};

    #[derive(Clone, Default)]
    struct HttpTestServer;

    impl ServerHandler for HttpTestServer {
        fn get_info(&self) -> ServerConfig {
            ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
        }

        async fn list_tools(
            &self,
            _request: Option<PaginatedRequestParams>,
            _context: RequestContext<RoleServer>,
        ) -> Result<ListToolsResult, McpError> {
            Ok(ListToolsResult::with_all_items(vec![Tool::new(
                "echo",
                "Echo the given text back",
                rmcp::model::object(serde_json::json!({
                    "type": "object",
                    "properties": {
                        "text": { "type": "string", "description": "text to echo" }
                    },
                    "required": ["text"]
                })),
            )]))
        }

        async fn call_tool(
            &self,
            request: CallToolRequestParams,
            _context: RequestContext<RoleServer>,
        ) -> Result<CallToolResponse, McpError> {
            let text = request
                .arguments
                .as_ref()
                .and_then(|a| a.get("text"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if text.is_empty() {
                return Err(McpError::invalid_params("missing text", None));
            }
            Ok(CallToolResponse::Complete(CallToolResult::success(vec![
                ContentBlock::text(format!("echo: {text}")),
            ])))
        }
    }

    let ct = CancellationToken::new();
    let service: StreamableHttpService<HttpTestServer, LocalSessionManager> =
        StreamableHttpService::new(|| Ok(HttpTestServer), Default::default(), {
            let mut cfg = StreamableHttpServerConfig::default();
            cfg.legacy_session_mode = true;
            cfg.cancellation_token = ct.child_token();
            cfg
        });
    let router = axum::Router::new().nest_service("/mcp", service);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn({
        let ct = ct.clone();
        async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move { ct.cancelled_owned().await })
                .await;
        }
    });

    let tmp = tempdir::TempDir::new("mcp-http").unwrap();
    let cfg: AppConfig = toml::from_str(&format!(
        r#"
[mcps.test]
url = "http://{addr}/mcp"
"#
    ))
    .unwrap();
    let tools = connect_http("test", &cfg.mcps["test"]).await.unwrap();
    let error = tools[0]
        .caller
        .call_tool(CallToolRequestParams::new("echo"))
        .await
        .unwrap_err();
    assert!(error.contains("missing text"), "{error}");
    drop(tools);
    let app = AppBuilder::legacy_fixture(tmp.path())
        .with_config(cfg)
        .await;

    let mock = MockProvider::new(vec![
        Response {
            id: "r1".into(),
            model: "mock".into(),
            role: Role::Assistant,
            content: vec![LlmContentBlock::ToolUse(ToolUse::new(
                "call-1",
                "test_echo",
                serde_json::json!({"text": "hi"}),
            ))],
            stop_reason: Some(StopReason::ToolUse),
            usage: Some(usage(2, 1)),
        },
        text_response("done"),
    ]);

    let handle = spawn_app(&app, Box::new(mock)).await;
    let out = handle.prompt("use the echo tool").await.unwrap();
    handle.shutdown().await;
    assert_eq!(out, "done");

    ct.cancel();
    server.await.unwrap();
}

#[tokio::test]
async fn discovery_mcp_list_changes_invalidate_old_handles() {
    use rmcp::{
        ServerHandler, ServiceExt,
        model::{ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig},
        service::{RequestContext, RoleServer},
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Changing(AtomicUsize);
    impl ServerHandler for Changing {
        fn get_info(&self) -> ServerConfig {
            ServerConfig::new(
                ServerCapabilities::builder()
                    .enable_tools()
                    .enable_tool_list_changed()
                    .build(),
            )
        }
        async fn list_tools(
            &self,
            _: Option<PaginatedRequestParams>,
            _: RequestContext<RoleServer>,
        ) -> Result<ListToolsResult, rmcp::ErrorData> {
            let n = self.0.fetch_add(1, Ordering::SeqCst);
            Ok(ListToolsResult::with_all_items(vec![
                rmcp::model::Tool::new(
                    format!("echo{n}"),
                    "Echo",
                    rmcp::model::object(serde_json::json!({"type":"object"})),
                ),
            ]))
        }
    }
    let (a, b) = tokio::io::duplex(8192);
    let (server, client) = tokio::join!(
        Changing(AtomicUsize::new(0)).serve(a),
        Listings::default().serve(b)
    );
    let server = server.unwrap();
    let client = Arc::new(client.unwrap());
    let tools = collect_tools("test", client.clone()).await.unwrap();
    assert_eq!(tools[0].name(), "test_echo0");
    assert!(tools[0].available());
    server.peer().notify_tool_list_changed().await.unwrap();
    let next = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Some(new) = tools[0].group_update()
                && !new.is_empty()
            {
                break new;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(!tools[0].available());
    assert_eq!(next[0].name(), "test_echo1");
    assert!(next[0].available());
    server.cancel().await.unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while next[0].available() {
            tokio::task::yield_now().await
        }
    })
    .await
    .unwrap();
}

#[test]
fn image_result_keeps_text_and_skips_bad_or_excess_images() {
    let picture = images::from_rgba(2, 3, vec![100; 24]).unwrap();
    let data = STANDARD.encode(picture.read().unwrap());
    let mixed = CallToolResult::success(vec![
        ContentBlock::text("results"),
        ContentBlock::image("not base64", "image/png"),
        ContentBlock::image(&data, "image/jpeg"),
        ContentBlock::image(&data, "image/png"),
        ContentBlock::image(&data, "image/png"),
        ContentBlock::image(&data, "image/png"),
        ContentBlock::text("end"),
    ]);
    let result = image_result(mixed, None);
    assert_eq!(result.images, [picture.clone(), picture.clone()]);
    assert_eq!(result.output.matches("image unavailable").count(), 2);
    assert!(result.output.contains("image count limit"));
    assert!(
        result
            .output
            .contains(&format!("![Image 2](asset:{})", picture.id))
    );
    assert!(result.output.starts_with("results"));
    assert!(result.output.ends_with("end"));
    assert!(!result.output.contains(&data));
    assert!(import_image("AAAA", "image/svg+xml").is_none());
}

#[test]
fn mcp_image_reference_survives_truncation_and_storage_failure_keeps_text() {
    let image = images::from_rgba(1, 1, vec![42; 4]).unwrap();
    let data = STANDARD.encode(image.read().unwrap());
    let text = "x".repeat(ToolOutcome::MAX_OUTPUT_BYTES);
    let result = CallToolResult::success(vec![
        ContentBlock::text(&text),
        ContentBlock::image(&data, "image/png"),
        ContentBlock::text(&text),
    ]);
    let valid = image_result(result.clone(), None);
    assert!(
        valid
            .output
            .starts_with(&format!("![Image 1](asset:{})", image.id))
    );
    let dir = tempfile::tempdir().unwrap();
    let failed = image_result(result, Some(&dir.path().join("missing/session.jsonl")));
    assert!(failed.images.is_empty());
    assert!(failed.output.contains("attachment storage failed"));
    assert!(!failed.output.contains("asset:"));
    assert!(failed.output.starts_with(&text) && failed.output.ends_with(&text));
}
