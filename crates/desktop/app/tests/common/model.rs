use super::{launch, records, test_home, window};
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
    path::PathBuf,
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
    home: PathBuf,
    with_stylesheet: bool,
    rejected: AtomicUsize,
    requests: std::sync::Mutex<Vec<Value>>,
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
    if !authorized(&headers) || request["stream"] != true {
        return Err(StatusCode::BAD_REQUEST);
    }
    let wire_model = request["model"].clone();
    let turn = {
        let mut requests = model.requests.lock().unwrap();
        requests.push(request);
        requests.len()
    };
    // The reviewer requests the saved file through Oven's real workspace tool.
    if turn == 3 && model.with_stylesheet {
        let call = json!({
            "id": "review", "model": wire_model,
            "choices": [{"index":0, "finish_reason":"tool_calls", "delta":{"tool_calls":[{
                "index":0, "id":"read-css", "type":"function",
                "function":{"name":"file_read","arguments":json!({"path":"button.css"}).to_string()}
            }]}}]
        });
        return Ok(Sse::new(
            stream::iter([call.to_string(), "[DONE]".into()])
                .map(|part| Ok(Event::default().data(part)))
                .boxed(),
        ));
    }
    let parts = match (turn, wire_model.as_str()) {
        (1, Some("first")) => ["按钮文字", "对比度太低", "", "[DONE]"],
        (1, _) => ["流式", "回复", "", "[DONE]"],
        (2, Some("second")) => ["后续", "生成完成", "", "[DONE]"],
        (2, _) => ["把文字颜色", "改成 #222222", "", "[DONE]"],
        (3, _) => ["追发", "已收到", "", "[DONE]"],
        _ => [
            "button.css 已使用 #222222，",
            "建议补充按钮对比度回归测试",
            "",
            "[DONE]",
        ],
    };
    let chunks = stream::iter(parts).then(move |part| {
        let wire_model = wire_model.clone();
        let model = model.clone();
        async move {
            // Keep the reply in flight until the child has exercised the UI.
            let wait_for = match part {
                "回复" => Some(super::PARTIAL_SEEN),
                "生成完成" => Some(super::BRANCH_OPENED),
                _ => None,
            };
            if let Some(marker) = wait_for {
                let path = model.home.join(marker);
                while !path.is_file() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }
            if part == "[DONE]" {
                return Ok(Event::default().data(part));
            }
            let chunk = json!({
                "id": "reply",
                "model": wire_model,
                "choices": [{
                    "index": 0,
                    "delta": {"content": part},
                    "finish_reason": part.is_empty().then_some("stop")
                }]
            });
            Ok(Event::default().data(chunk.to_string()))
        }
    });
    Ok(Sse::new(chunks.boxed()))
}

pub async fn first_session(test: &str) -> Result<()> {
    let (dir, model) = run_session(test, false).await?;
    let home = dir.path();
    let requests = model.requests.lock().unwrap();
    ensure!(
        model.rejected.load(Relaxed) == 1 && requests.len() == 4,
        "expected one rejection and four replies"
    );
    let edited = requests[3]["messages"].to_string();
    ensure!(
        edited.contains("修改后的输入") && !edited.contains(PROMPT) && !edited.contains("流式回复")
    );
    let follow_up = requests[2]["messages"].to_string();
    ensure!(follow_up.contains("后续生成完成") && follow_up.matches("补充要求").count() == 1);
    let request = &requests[0];
    let messages = request["messages"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("missing messages"))?;
    let users: Vec<_> = messages.iter().filter(|m| m["role"] == "user").collect();
    let text = request["messages"].to_string();
    let last = messages
        .last()
        .ok_or_else(|| anyhow::anyhow!("missing messages"))?;
    if request["model"] != "second"
        || request["stream"] != true
        || users.len() != 1
        || !users[0]["content"].to_string().contains(PROMPT)
        || text.matches(PROMPT).count() != 1
        || text.contains("/review 首次对话测试")
        || text.matches(NOTE).count() != 1
        || last["role"] != "system"
        || !last["content"].to_string().contains(NOTE)
    {
        anyhow::bail!("unexpected review request: {messages:?}");
    }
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

async fn run_session(test: &str, with_stylesheet: bool) -> Result<(tempfile::TempDir, Arc<Model>)> {
    // Given an approved review plugin and a loopback model.
    let dir = test_home(".first-chat-test")?;
    let home = dir.path();
    let project = home.join("首次 对话");
    let plugin = project.join(".oven/plugins/review.js");
    fs::create_dir_all(plugin.parent().unwrap())?;
    if with_stylesheet {
        fs::write(
            project.join("button.css"),
            ".save { background: #e6e6e6; color: #dedede; }\n",
        )?;
    }
    let source = include_bytes!("../../../../../examples/plugins/review.js");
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

    let model = Arc::new(Model {
        home: home.to_owned(),
        with_stylesheet,
        ..Default::default()
    });
    let router = Router::new()
        .route("/v1/models", get(models))
        .route("/v1/chat/completions", post(reply))
        .with_state(model.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let server = tokio::spawn(axum::serve(listener, router).into_future());

    // When the desktop runs the requested conversation.
    let mut cmd = window(test, home, &project)?;
    cmd.env("OVEN_TEST_PORT", port.to_string());
    let result = launch(&mut cmd, home, false).await;
    server.abort();
    result?;

    Ok((dir, model))
}

pub async fn image_review(test: &str) -> Result<()> {
    let (_dir, model) = run_session(test, true).await?;
    let requests = model.requests.lock().unwrap();
    assert_eq!(requests.len(), 4);
    let conversation = |index: usize| {
        requests[index]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] != "system")
            .collect::<Vec<_>>()
    };

    // Then the first model sees the question and one embedded PNG.
    assert_eq!(requests[0]["model"], "first");
    let first = conversation(0);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0]["role"], "user");
    let parts = first[0]["content"].as_array().unwrap();
    assert_eq!(parts.len(), 2);
    assert!(
        parts
            .iter()
            .any(|p| p["type"] == "text" && p["text"] == "保存按钮上的字几乎看不见，是什么原因？")
    );
    assert!(parts.iter().any(|p| {
        p["type"] == "image_url"
            && p["image_url"]["url"]
                .as_str()
                .unwrap()
                .starts_with("data:image/png;base64,")
    }));
    assert!(!requests[0]["messages"].to_string().contains(NOTE));

    // The follow-up relies on the screenshot without attaching it again.
    assert_eq!(requests[1]["model"], "first");
    let second = conversation(1);
    assert_eq!(second.len(), 3);
    assert_eq!(second[0], first[0]);
    assert_eq!(second[1]["role"], "assistant");
    assert!(
        second[1]["content"]
            .to_string()
            .contains("按钮文字对比度太低")
    );
    assert_eq!(second[2]["role"], "user");
    assert_eq!(second[2]["content"], "背景色要保留，文字换成什么颜色？");
    assert!(!requests[1]["messages"].to_string().contains(NOTE));

    // Switching models preserves both exchanges and invokes the plugin once.
    assert_eq!(requests[2]["model"], "second");
    let review = conversation(2);
    assert_eq!(review.len(), 5);
    assert_eq!(review[..3], second);
    assert_eq!(review[3]["role"], "assistant");
    assert!(review[3]["content"].to_string().contains("#222222"));
    assert_eq!(review[4]["role"], "user");
    assert_eq!(
        review[4]["content"],
        "我改了 button.css，帮我检查保存按钮的颜色和测试覆盖"
    );
    let messages = &requests[2]["messages"];
    let instructions = messages.as_array().unwrap().last().unwrap();
    assert_eq!(instructions["role"], "system");
    assert!(instructions["content"].to_string().contains(NOTE));
    assert_eq!(messages.to_string().matches(NOTE).count(), 1);

    // The tool result must contain the edited file, not the original CSS.
    assert_eq!(requests[3]["model"], "second");
    let result = conversation(3)
        .into_iter()
        .find(|m| m["role"] == "tool")
        .unwrap();
    assert_eq!(result["tool_call_id"], "read-css");
    assert!(
        result["content"]
            .to_string()
            .contains("background: #e6e6e6; color: #222222"),
        "{result}"
    );
    Ok(())
}

pub async fn onboarding(test: &str) -> Result<()> {
    let dir = test_home(".first-chat-test")?;
    let home = dir.path();
    fs::write(home.join(".guide-test"), "")?;
    let project = home.join("首次 设置");
    fs::create_dir_all(&project)?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let check = |headers: HeaderMap, body: String| async move {
        let request: Value = serde_json::from_str(&body).map_err(|_| StatusCode::BAD_REQUEST)?;
        if !authorized(&headers) {
            return Err(StatusCode::UNAUTHORIZED);
        }
        if request["model"] != "first" || request["stream"] == true {
            return Err(StatusCode::BAD_REQUEST);
        }
        Ok(([("content-type", "application/json")], json!({
            "id":"test", "model":"first", "object":"chat.completion", "created":123,
            "choices":[{"index":0,"finish_reason":"stop","message":{"role":"assistant","content":"ok"}}],
            "usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}
        }).to_string()))
    };
    let router = Router::new().route("/v1/chat/completions", post(check));
    let server = tokio::spawn(axum::serve(listener, router).into_future());
    let mut cmd = window(test, home, &project)?;
    cmd.env("OVEN_TEST_PORT", port.to_string());
    launch(&mut cmd, home, false).await?;
    let layout = fs::read_to_string(home.join(".oven/desktop-layout.toml"))?;
    ensure!(layout.contains("onboarding = \"done\"") && !layout.contains("corrected"));
    launch(&mut cmd, home, true).await?;
    server.abort();
    Ok(())
}
