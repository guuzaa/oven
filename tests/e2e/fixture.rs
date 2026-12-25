//! One isolated conversation per test. Check both sides of the provider
//! boundary and the session file after the frontend exits.
use anyhow::{Context, Result, ensure};
use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    sync::{Arc, Mutex},
};

// One step per HTTP request, including requests initiated by the runtime.
pub type Script = &'static [Step];
#[derive(Clone, Copy)]
pub enum Step {
    Chat(&'static str, &'static str),
    Busy(&'static str),
    RateLimited(&'static str),
    ReadMissing(&'static str),
    ToolReply(&'static str),
    AtLimit(&'static str, &'static str),
    Summarize(&'static str),
}

const CALL: &str = "read-missing";
const FILE: &str = "missing.txt";

#[derive(Clone)]
pub struct Model {
    script: Script,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Model {
    pub async fn start(home: &Path, script: Script) -> Result<Self> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let settings = home.join(".oven");
        fs::create_dir_all(&settings)?;
        let retries = u32::from(script.iter().any(|s| matches!(s, Step::RateLimited(_))));
        fs::write(
            settings.join("config.toml"),
            format!(
                r#"active = "fixture"
max_retries = {retries}
base_backoff_ms = 1
compact_threshold = 0.8
[providers.fixture]
model = "local"
api_key = "test-only"
base_url = "http://{addr}/v1"
[providers.fixture.models.local]
context_window = 100000
"#
            ),
        )?;
        let model = Self {
            script,
            requests: Default::default(),
        };
        let router = Router::new()
            .route("/v1/chat/completions", post(reply))
            .with_state(model.clone());
        tokio::spawn(axum::serve(listener, router).into_future());
        Ok(model)
    }

    pub fn verify(&self, home: &Path) -> Result<()> {
        let requests = self.requests.lock().unwrap();
        ensure!(
            requests.len() == self.script.len(),
            "expected {} sends, got {}",
            self.script.len(),
            requests.len()
        );
        let path = session_file(home)?;
        let mut history = Vec::new();
        for (i, (body, &step)) in requests.iter().zip(self.script).enumerate() {
            let request: Value = serde_json::from_str(body)?;
            ensure!(
                request["model"] == "local" && request["stream"] == true,
                "wrong model or stream flag"
            );
            let mut wire = request["messages"]
                .as_array()
                .context("missing messages")?
                .iter()
                .filter(|m| m["role"] != "system")
                .collect::<Vec<_>>();
            match step {
                Step::Chat(question, _)
                | Step::AtLimit(question, _)
                | Step::ReadMissing(question)
                | Step::RateLimited(question)
                | Step::Busy(question) => history.push(Message::Text("user", question)),
                Step::ToolReply(_) => {}
                Step::Summarize(_) => {
                    let last = wire.pop().context("missing summary prompt")?;
                    ensure!(
                        last["role"] == "user"
                            && last["content"]
                                .to_string()
                                .contains("Summarize this conversation"),
                        "unexpected summary request: {last}"
                    );
                    ensure!(
                        request["tools"].as_array().is_none_or(Vec::is_empty),
                        "tools enabled while summarizing"
                    );
                }
            }
            verify_messages(&wire, &history).with_context(|| format!("request {}", i + 1))?;
            match step {
                Step::Chat(_, answer) | Step::AtLimit(_, answer) | Step::ToolReply(answer) => {
                    history.push(Message::Text("assistant", answer))
                }
                Step::Busy(_) | Step::RateLimited(_) => {
                    history.pop();
                }
                Step::ReadMissing(_) => history.extend([Message::Read, Message::FailedRead]),
                Step::Summarize(summary) => {
                    verify_file(
                        &path.with_extension("assets").join("contexts/1/0"),
                        &history,
                    )?;
                    history = vec![Message::Summary(summary)];
                }
            }
        }
        verify_file(&path, &history)
    }
}

fn session_file(home: &Path) -> Result<std::path::PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(home.join(".oven/sessions"))? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "jsonl") {
            files.push(path);
        }
    }
    ensure!(
        files.len() == 1,
        "expected one saved session, got {files:?}"
    );
    Ok(files.remove(0))
}

enum Message {
    Text(&'static str, &'static str),
    Summary(&'static str),
    Read,
    FailedRead,
}

fn verify_file(path: &Path, history: &[Message]) -> Result<()> {
    let records = fs::read_to_string(path)
        .with_context(|| format!("read {path:?}"))?
        .lines()
        .map(serde_json::from_str)
        .collect::<serde_json::Result<Vec<Value>>>()?;
    let saved = records
        .iter()
        .filter(|r| r["type"] == "message")
        .collect::<Vec<_>>();
    verify_messages(&saved, history).with_context(|| format!("saved session {path:?}"))
}

fn verify_messages(rows: &[&Value], expected: &[Message]) -> Result<()> {
    ensure!(
        rows.len() == expected.len(),
        "expected {} messages, got {rows:?}",
        expected.len()
    );
    for (row, want) in rows.iter().zip(expected) {
        let part = &row["content"][0];
        match *want {
            Message::Text(role, text) => ensure!(
                message(row)? == (role, text),
                "expected {role} {text:?}, got {row}"
            ),
            Message::Summary(summary) => {
                let (role, text) = message(row)?;
                ensure!(
                    role == "user" && text.ends_with(summary),
                    "missing summary: {row}"
                );
            }
            Message::Read => {
                let valid = if row["type"] == "message" {
                    part["type"] == "tool_use"
                        && part["id"] == CALL
                        && part["name"] == "file_read"
                        && part["input"]["path"] == FILE
                } else {
                    let call = &row["tool_calls"][0];
                    call["id"] == CALL
                        && call["function"]["name"] == "file_read"
                        && serde_json::from_str::<Value>(
                            call["function"]["arguments"]
                                .as_str()
                                .context("missing file_read arguments")?,
                        )?["path"]
                            == FILE
                };
                ensure!(
                    row["role"] == "assistant" && valid,
                    "wrong tool call: {row}"
                );
            }
            Message::FailedRead => {
                let valid = if row["type"] == "message" {
                    part["type"] == "tool_result"
                        && part["tool_use_id"] == CALL
                        && part["is_error"] == true
                } else {
                    row["tool_call_id"] == CALL && row["content"].to_string().contains(FILE)
                };
                ensure!(
                    row["role"] == "tool" && valid,
                    "expected failed tool: {row}"
                );
            }
        }
    }
    Ok(())
}

fn message(row: &Value) -> Result<(&str, &str)> {
    let role = row["role"].as_str().context("missing role")?;
    let content = &row["content"];
    let text = match content.as_array().map(Vec::as_slice) {
        Some([part]) if part["type"] == "text" => part["text"].as_str(),
        _ => content.as_str(),
    };
    Ok((
        role,
        text.with_context(|| format!("expected one text part, got {content}"))?,
    ))
}

async fn reply(State(model): State<Model>, headers: HeaderMap, body: String) -> Response {
    if !headers
        .get("authorization")
        .is_some_and(|h| h == "Bearer test-only")
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let index = {
        let mut requests = model.requests.lock().unwrap();
        requests.push(body);
        requests.len() - 1
    };
    let Some(&turn) = model.script.get(index) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let answer = match turn {
        Step::Chat(_, answer)
        | Step::AtLimit(_, answer)
        | Step::ToolReply(answer)
        | Step::Summarize(answer) => answer,
        Step::Busy(_) => return provider_error(StatusCode::SERVICE_UNAVAILABLE, "server_error"),
        Step::RateLimited(_) => {
            return provider_error(StatusCode::TOO_MANY_REQUESTS, "rate_limit_error");
        }
        Step::ReadMissing(_) => {
            let event = json!({"id":"tool","model":"local","choices":[{
                "index":0, "finish_reason":"tool_calls", "delta":{"tool_calls":[{
                    "index":0,"id":CALL,"type":"function",
                    "function":{"name":"file_read","arguments":json!({"path":FILE}).to_string()}
                }]}
            }]});
            return stream(format!("data: {event}\n\n"));
        }
    };
    let mut data = String::new();
    for part in [answer, ""] {
        let mut event = json!({"id":"reply","model":"local","choices":[{
            "index":0, "delta":{"content":part}, "finish_reason":part.is_empty().then_some("stop")
        }]});
        if part.is_empty() && matches!(turn, Step::AtLimit(..) | Step::Summarize(_)) {
            event["usage"] =
                json!({"prompt_tokens":90000,"completion_tokens":5,"total_tokens":90005});
        }
        data.push_str(&format!("data: {event}\n\n"));
    }
    stream(data)
}

fn provider_error(status: StatusCode, kind: &str) -> Response {
    (
        status,
        [("content-type", "application/json")],
        json!({"error":{"message":"fixture busy","type":kind}}).to_string(),
    )
        .into_response()
}

fn stream(mut data: String) -> Response {
    data.push_str("data: [DONE]\n\n");
    ([("content-type", "text/event-stream")], data).into_response()
}
