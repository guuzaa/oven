use super::{records, run, window};
use anyhow::{Result, ensure};
use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::sse::{Event, Sse},
    routing::{get, post},
};
use futures::{Stream, StreamExt, stream};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    convert::Infallible,
    fmt::Write,
    fs,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    time::Duration,
};

const NOTE: &str = "Check correctness and test coverage. Cite file and line numbers.";
const PROMPT: &str = "首次对话测试";

#[derive(Default)]
struct Model {
    rejected: AtomicUsize,
    turns: AtomicUsize,
}

fn authorized(headers: &HeaderMap) -> bool {
    headers
        .get("authorization")
        .is_some_and(|h| h == "Bearer corrected")
}

async fn models(
    State(model): State<Arc<Model>>,
    headers: HeaderMap,
) -> Result<([(&'static str, &'static str); 1], &'static str), StatusCode> {
    if !authorized(&headers) {
        model.rejected.fetch_add(1, Relaxed);
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok((
        [("content-type", "application/json")],
        r#"{"data":[{"id":"first"},{"id":"second"}]}"#,
    ))
}

async fn reply(
    State(model): State<Arc<Model>>,
    headers: HeaderMap,
    body: String,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, StatusCode> {
    let request: Value = serde_json::from_str(&body).map_err(|_| StatusCode::BAD_REQUEST)?;
    let messages = request["messages"]
        .as_array()
        .ok_or(StatusCode::BAD_REQUEST)?;
    let users: Vec<_> = messages.iter().filter(|m| m["role"] == "user").collect();
    let text = request["messages"].to_string();
    let last = messages.last().ok_or(StatusCode::BAD_REQUEST)?;
    if !authorized(&headers)
        || request["model"] != "second"
        || request["stream"] != true
        || users.len() != 1
        || !users[0]["content"].to_string().contains(PROMPT)
        || text.matches(PROMPT).count() != 1
        || text.contains("/review 首次对话测试")
        || text.matches(NOTE).count() != 1
        || last["role"] != "system"
        || !last["content"].to_string().contains(NOTE)
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    model.turns.fetch_add(1, Relaxed);
    let chunks = stream::iter(["流式", "回复", "", "[DONE]"]).then(|part| async move {
        // Leave time for the driver to observe an incomplete response.
        if part == "回复" {
            tokio::time::sleep(Duration::from_millis(800)).await;
        }
        if part == "[DONE]" {
            return Ok(Event::default().data(part));
        }
        let chunk = json!({
            "id": "reply",
            "model": "second",
            "choices": [{
                "index": 0,
                "delta": {"content": part},
                "finish_reason": part.is_empty().then_some("stop")
            }]
        });
        Ok(Event::default().data(chunk.to_string()))
    });
    Ok(Sse::new(chunks))
}

pub async fn first_chat(exe: &Path) -> Result<()> {
    // Given an approved review plugin and a loopback model.
    let dir = tempfile::Builder::new().prefix("oven-chat-").tempdir()?;
    let home = dir.path();
    fs::write(home.join(".first-chat-test"), "")?;
    let project = home.join("首次 对话");
    let plugin = project.join(".oven/plugins/review.js");
    fs::create_dir_all(plugin.parent().unwrap())?;
    let source = include_bytes!("../../../../examples/plugins/review.js");
    fs::write(&plugin, source)?;
    let digest = Sha256::new()
        .chain_update(b"\0js\0")
        .chain_update(plugin.canonicalize()?.to_string_lossy().as_bytes())
        .chain_update([0])
        .chain_update(source)
        .finalize();
    let grants = home.join(".oven/plugin-grants");
    fs::create_dir_all(&grants)?;
    let mut grant = String::with_capacity(64);
    for byte in digest {
        write!(grant, "{byte:02x}")?;
    }
    fs::write(grants.join(grant), "approved\n")?;

    let model = Arc::new(Model::default());
    let router = Router::new()
        .route("/v1/models", get(models))
        .route("/v1/chat/completions", post(reply))
        .with_state(model.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let server = tokio::spawn(axum::serve(listener, router).into_future());

    // When the user configures the provider, sends a prompt and branches.
    let result = run(
        window(exe, home, &project)
            .arg("--first-chat")
            .env("OVEN_TEST_PORT", port.to_string()),
        40,
        0,
    )
    .await;
    server.abort();
    result?;

    // Then there is one turn and only the user-visible prompt is saved.
    ensure!(
        model.rejected.load(Relaxed) == 1 && model.turns.load(Relaxed) == 1,
        "expected one rejection and one reply"
    );
    let mut saved = false;
    for path in records(&home.join(".oven/sessions"))? {
        let data = fs::read_to_string(path)?;
        ensure!(
            !data.contains(NOTE) && !data.contains("/review 首次对话测试"),
            "plugin instructions persisted"
        );
        saved |= data.contains("流式回复") && data.contains(PROMPT);
    }
    ensure!(saved, "first chat not saved");
    Ok(())
}
