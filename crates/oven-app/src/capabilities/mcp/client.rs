//! Client-side MCP over stdio via rmcp: spawn each declared server, negotiate
//! the protocol, list its tools, and bridge them into the agent as [`Tool`]s.
//!
//! The protocol work sits behind two small traits so tests can mock the
//! server side with mockall instead of spawning a real process:
//! [`McpCaller`] covers a single `tools/call`, [`McpConnector`] covers
//! connecting a configured server and listing its tools.

use std::fmt::Write;
use std::path::Path;
use std::str::FromStr;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::STANDARD};
use http::{HeaderName, HeaderValue};
use oven_agent::{Tool, ToolCaps, ToolOutcome, TurnContext};
use oven_llm::ImageRef;
use oven_proto::{AgentError, ToolPermission};
use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock, ResourceContents};
use rmcp::service::{RoleClient, RunningService, serve_client};
use rmcp::transport::TokioChildProcess;
use rmcp::transport::streamable_http_client::{
    StreamableHttpClientTransport, StreamableHttpClientTransportConfig,
};
use serde_json::Value;
use tokio::process::Command;

use super::registry::McpRegistry;
use crate::core::config::McpServerConfig;
use crate::images;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const CALL_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_TOOL_NAME: usize = 64;

/// One `tools/call` on a connected MCP server.
#[async_trait]
pub trait McpCaller: Send + Sync {
    async fn call_tool(&self, params: CallToolRequestParams) -> Result<CallToolResult, String>;
}

/// Connects the configured MCP servers and returns their bridged tools.
#[async_trait]
pub trait McpConnector: Send + Sync {
    async fn connect(&self, registry: &McpRegistry, root: &Path) -> Result<Vec<McpTool>, String>;
}

/// One list revision per client. Keep the list independent of the service handle.
#[derive(Default)]
struct Listings {
    // Invalidate old executors before waiting for the replacement schemas.
    current: RwLock<(u64, Vec<rmcp::model::Tool>)>,
}

impl rmcp::ClientHandler for Listings {
    async fn on_tool_list_changed(&self, context: rmcp::service::NotificationContext<RoleClient>) {
        let generation = {
            let mut state = self.current.write().unwrap();
            state.0 += 1;
            state.1.clear();
            state.0
        };
        match tokio::time::timeout(CONNECT_TIMEOUT, context.peer.list_all_tools()).await {
            Ok(Ok(tools)) => {
                let mut state = self.current.write().unwrap();
                if state.0 == generation {
                    state.1 = tools;
                }
            }
            _ => tracing::warn!("MCP tool list refresh failed"),
        }
    }
}

type Client = Arc<RunningService<RoleClient, Listings>>;
/// rmcp-backed [`McpCaller`] over an established session.
struct RmcpCaller {
    client: Client,
}

#[async_trait]
impl McpCaller for RmcpCaller {
    async fn call_tool(&self, params: CallToolRequestParams) -> Result<CallToolResult, String> {
        self.client
            .call_tool(params)
            .await
            .map_err(|e| e.to_string())
    }
}

/// Default connector: connects every server by its config — stdio via a
/// spawned child process, HTTP via the server's streamable HTTP endpoint.
/// Fails fast on the first server that cannot be connected or negotiated.
#[derive(Default)]
pub struct DefaultMcpConnector;

#[async_trait]
impl McpConnector for DefaultMcpConnector {
    async fn connect(&self, registry: &McpRegistry, root: &Path) -> Result<Vec<McpTool>, String> {
        let mut tools = vec![];
        for (id, cfg) in registry.iter() {
            let has_url = cfg.url.as_deref().is_some_and(|u| !u.trim().is_empty());
            let kind = if has_url { "http" } else { "stdio" };
            let connected = if has_url {
                connect_http(id, cfg).await
            } else {
                connect_stdio(id, cfg, root).await
            };
            match connected {
                Ok(connected) => {
                    tracing::info!(id, kind, tool_count = connected.len(), "mcp connected");
                    tools.extend(connected);
                }
                Err(e) => {
                    tracing::warn!(id, kind, error = %e, "mcp connect failed");
                    return Err(format!("mcp '{id}': {e}"));
                }
            }
        }
        Ok(tools)
    }
}

/// A tool hosted by a remote MCP server, exposed to the model under
/// `<server_id>_<tool_name>` so tools from different servers cannot collide.
pub struct McpTool {
    listing: Option<(Client, u64)>,
    server_id: String,
    remote_name: String,
    name: String,
    description: String,
    /// Immutable for one remote listing.
    schema: Arc<Value>,
    caller: Arc<dyn McpCaller>,
}

impl McpTool {
    pub fn new(
        server_id: impl Into<String>,
        remote_name: impl Into<String>,
        description: impl Into<String>,
        schema: Arc<Value>,
        caller: Arc<dyn McpCaller>,
    ) -> Self {
        let server_id = server_id.into();
        let remote_name = remote_name.into();
        let name = mcp_tool_name(&server_id, &remote_name);
        let mut description = format!("[mcp:{server_id}] {}", description.into());
        let trimmed = description.trim_end().len();
        description.truncate(trimmed);
        Self {
            listing: None,
            server_id,
            remote_name,
            name,
            description,
            schema,
            caller,
        }
    }
}

async fn connect_stdio(
    server_id: &str,
    cfg: &McpServerConfig,
    root: &Path,
) -> Result<Vec<McpTool>, String> {
    let mut cmd = Command::new(&cfg.command);
    oven_host::environment::configure(&mut cmd);
    cmd.args(&cfg.args);
    for (key, value) in &cfg.env {
        cmd.env(key, value);
    }
    cmd.current_dir(root);

    let transport = TokioChildProcess::new(cmd).map_err(|e| format!("spawn: {e}"))?;
    let client = tokio::time::timeout(
        CONNECT_TIMEOUT,
        serve_client(Listings::default(), transport),
    )
    .await
    .map_err(|_| "connect timed out".to_string())?
    .map_err(|e| format!("handshake: {e}"))?;
    collect_tools(server_id, Arc::new(client)).await
}

async fn connect_http(server_id: &str, cfg: &McpServerConfig) -> Result<Vec<McpTool>, String> {
    let url = cfg
        .url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .ok_or_else(|| "missing url".to_string())?;

    let mut config = StreamableHttpClientTransportConfig::with_uri(url);
    if !cfg.headers.is_empty() {
        let mut headers = std::collections::HashMap::new();
        for (name, value) in &cfg.headers {
            let name =
                HeaderName::from_str(name).map_err(|e| format!("invalid header '{name}': {e}"))?;
            let value = HeaderValue::from_str(value)
                .map_err(|e| format!("invalid header value for '{name}': {e}"))?;
            headers.insert(name, value);
        }
        config = config.custom_headers(headers);
    }

    let transport = if let Some((rules, exclude)) = oven_host::environment::proxies() {
        let client = session_client(rules, exclude.as_deref())?;
        StreamableHttpClientTransport::with_client(client, config)
    } else {
        StreamableHttpClientTransport::from_config(config)
    };
    let client = tokio::time::timeout(
        CONNECT_TIMEOUT,
        serve_client(Listings::default(), transport),
    )
    .await
    .map_err(|_| "connect timed out".to_string())?
    .map_err(|e| format!("handshake: {e}"))?;
    collect_tools(server_id, Arc::new(client)).await
}

fn session_client(
    rules: Vec<(&str, String)>,
    exclude: Option<&str>,
) -> Result<reqwest_mcp::Client, String> {
    use reqwest_mcp::{Client, NoProxy, Proxy, redirect::Policy};
    // Keep rmcp's restrictions on forwarding bodies and custom headers.
    let redirects = Policy::custom(|attempt| {
        if matches!(attempt.status().as_u16(), 307 | 308)
            && attempt.previous().len() <= 5
            && attempt
                .previous()
                .first()
                .is_some_and(|u| u.origin() == attempt.url().origin())
        {
            attempt.follow()
        } else {
            attempt.stop()
        }
    });
    let mut builder = Client::builder()
        .no_proxy()
        .pool_max_idle_per_host(0)
        .redirect(redirects);
    for (key, url) in rules {
        let proxy = match key {
            "HTTPS_PROXY" => Proxy::https(url.as_str()),
            "HTTP_PROXY" => Proxy::http(url.as_str()),
            _ => Proxy::all(url.as_str()),
        };
        if let Ok(proxy) = proxy {
            builder = builder.proxy(proxy.no_proxy(exclude.and_then(NoProxy::from_string)));
        }
    }
    builder.build().map_err(|e| e.to_string())
}

async fn collect_tools(server_id: &str, client: Client) -> Result<Vec<McpTool>, String> {
    let remote_tools = tokio::time::timeout(CONNECT_TIMEOUT, client.peer().list_all_tools())
        .await
        .map_err(|_| "list_tools timed out".to_string())?
        .map_err(|e| format!("list_tools: {e}"))?;

    Ok(bridge(server_id, client, 0, &remote_tools))
}

fn bridge(
    server_id: &str,
    client: Client,
    generation: u64,
    remote_tools: &[rmcp::model::Tool],
) -> Vec<McpTool> {
    let mut tools = Vec::with_capacity(remote_tools.len());
    let caller: Arc<dyn McpCaller> = Arc::new(RmcpCaller {
        client: client.clone(),
    });
    for remote in remote_tools {
        let remote_name = remote.name.clone().into_owned();
        let schema = Arc::new(remote.schema_as_json_value());
        let description = remote
            .description
            .as_deref()
            .map(str::to_string)
            .unwrap_or_default();
        let mut tool = McpTool::new(
            server_id,
            remote_name,
            description,
            schema,
            Arc::clone(&caller),
        );
        tool.listing = Some((client.clone(), generation));
        tools.push(tool);
    }
    if tools.is_empty() && generation == 0 {
        let mut source = McpTool::new(server_id, "", "", Arc::new(Value::Null), caller);
        source.listing = Some((client, generation));
        tools.push(source);
    }
    tools
}

/// `<server_id>_<tool_name>` with non-alphanumerics replaced by `_` and a
/// hard cap so the result stays a valid, short provider tool id.
fn mcp_tool_name(server_id: &str, tool_name: &str) -> String {
    let id: String = server_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut name = format!("{id}_{tool_name}");
    let end = name.floor_char_boundary(MAX_TOOL_NAME);
    name.truncate(end);
    name
}

#[async_trait]
impl Tool for McpTool {
    fn available(&self) -> bool {
        self.listing.as_ref().is_none_or(|(client, version)| {
            !self.remote_name.is_empty()
                && !client.is_closed()
                && !client.peer().is_transport_closed()
                && client.service().current.read().unwrap().0 == *version
        })
    }

    fn group_update(&self) -> Option<Vec<Arc<dyn Tool>>> {
        let (client, version) = self.listing.as_ref()?;
        if client.is_closed() || client.peer().is_transport_closed() {
            return None;
        }
        let state = client.service().current.read().unwrap();
        (state.0 != *version).then(|| {
            bridge(&self.server_id, client.clone(), state.0, &state.1)
                .into_iter()
                .map(|t| Arc::new(t) as Arc<dyn Tool>)
                .collect()
        })
    }
    fn group(&self) -> String {
        format!("mcp:{}", self.server_id)
    }
    fn name(&self) -> &str {
        &self.name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn schema(&self) -> Arc<Value> {
        Arc::clone(&self.schema)
    }

    fn caps(&self) -> ToolCaps {
        ToolCaps {
            permission: ToolPermission::External,
            ..Default::default()
        }
    }

    async fn run(&self, args: &Value, cx: &TurnContext) -> Result<ToolOutcome, AgentError> {
        let arguments = args.as_object().cloned().ok_or_else(|| {
            AgentError::from(format!(
                "mcp:{}: arguments must be an object",
                self.server_id
            ))
        })?;
        let request =
            CallToolRequestParams::new(self.remote_name.clone()).with_arguments(arguments);

        let result = tokio::select! {
            biased;
            () = cx.cancellation.cancelled() => return Err(AgentError::cancelled()),
            res = self.caller.call_tool(request) => res,
            () = tokio::time::sleep(CALL_TIMEOUT) => Err(format!(
                "timed out after {}s. Remote completion is unknown. Check before retrying.",
                CALL_TIMEOUT.as_secs()
            )),
        };
        let result = result.map_err(|e| {
            AgentError::from(format!(
                "mcp:{} tool {}: {}",
                self.server_id, self.remote_name, e
            ))
        })?;
        if result.is_error == Some(true) {
            return Err(AgentError::from(format_result(&result)));
        }
        if !result
            .content
            .iter()
            .any(|b| matches!(b, ContentBlock::Image(_)))
            || (cx.session_id.is_some() && cx.session_file.is_none())
        {
            return Ok(format_result(&result).into());
        }
        let path = cx.session_file.clone();
        tokio::task::spawn_blocking(move || image_result(result, path.as_deref()))
            .await
            .map_err(|_| AgentError::from("MCP image processing failed"))
    }
}

fn import_image(data: &str, mime: &str) -> Option<ImageRef> {
    const ENCODED_LIMIT: usize = images::MAX_BYTES.div_ceil(3) * 4;
    if !matches!(mime, "image/png" | "image/jpeg") || data.len() > ENCODED_LIMIT {
        return None;
    }
    let image = images::from_bytes(&STANDARD.decode(data).ok()?).ok()?;
    (image.media_type == mime).then_some(image)
}

// Preserve text and structured data even when an individual image is unusable.
fn image_result(mut result: CallToolResult, path: Option<&Path>) -> ToolOutcome {
    let mut images = Vec::new();
    let mut seen = 0;
    for block in &mut result.content {
        let ContentBlock::Image(img) = block else {
            continue;
        };
        seen += 1;
        if seen > images::MAX_IMAGES {
            *block = ContentBlock::text("[image omitted: image count limit]");
            continue;
        }
        let Some(image) = import_image(&img.data, &img.mime_type) else {
            *block = ContentBlock::text("[image unavailable: invalid, unsupported or oversized]");
            continue;
        };
        images.push(image);
        if images::validate(&images).is_err() {
            images.pop();
            *block = ContentBlock::text("[image omitted: total size limit]");
            continue;
        }
        let index = images.len() - 1;
        if let Some(path) = path
            && images::save(path, &mut images[index..]).is_err()
        {
            images.pop();
            *block = ContentBlock::text("[image unavailable: attachment storage failed]");
            continue;
        }
        *block = ContentBlock::text(format!(
            "![Image {}](asset:{})",
            index + 1,
            images[index].id
        ));
    }
    let mut output = format_result(&result);
    // The tool driver drops the middle of long results. Keep every reference
    // available even when the surrounding text is too long.
    if !images.is_empty() && output.len() > ToolOutcome::MAX_OUTPUT_BYTES {
        let mut prefix = String::new();
        for (index, image) in images.iter().enumerate() {
            let _ = writeln!(prefix, "![Image {}](asset:{})", index + 1, image.id);
        }
        output.insert_str(0, &prefix);
    }
    ToolOutcome {
        output,
        images,
        ..Default::default()
    }
}

/// Render an MCP tool result to plain text, summarizing non-text blocks.
fn format_result(result: &CallToolResult) -> String {
    let mut text = String::new();
    for block in &result.content {
        if !text.is_empty() {
            text.push('\n');
        }
        match block {
            ContentBlock::Text(t) => text.push_str(&t.text),
            ContentBlock::Image(img) => {
                let _ = write!(text, "[image: {}]", img.mime_type);
            }
            ContentBlock::Audio(a) => {
                let _ = write!(text, "[audio: {}]", a.mime_type);
            }
            ContentBlock::Resource(r) => {
                let uri = match &r.resource {
                    ResourceContents::TextResourceContents { uri, .. }
                    | ResourceContents::BlobResourceContents { uri, .. } => uri.as_str(),
                    _ => "(unknown)",
                };
                let _ = write!(text, "[resource: {uri}]");
            }
            ContentBlock::ResourceLink(_) => text.push_str("[resource_link]"),
            _ => text.push_str("[content]"),
        }
    }
    if let Some(structured) = &result.structured_content {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(
            &serde_json::to_string_pretty(structured).unwrap_or_else(|_| structured.to_string()),
        );
    }
    if text.is_empty() {
        text.push_str("(no output)");
    }
    if result.is_error == Some(true) {
        text = format!("[mcp error] {text}");
    }
    text
}

#[cfg(test)]
#[path = "client_test.rs"]
mod tests;
