use super::*;
use serde_json::json;

async fn next_child(
    rx: &mut mpsc::UnboundedReceiver<ChildRequest>,
    prompt: &str,
    model: &str,
    expected: ReasoningEffort,
) {
    let (messages, observed, effort) = tokio::time::timeout(settle_timeout(), rx.recv())
        .await
        .expect("the child did not receive a follow-up")
        .expect("the provider was dropped");
    assert_eq!(messages.last().map(String::as_str), Some(prompt));
    assert_eq!(observed.as_str(), model);
    assert_eq!(effort, Some(expected));
}

#[tokio::test]
async fn queued_default_keeps_the_child_model_and_qualified_default_can_redirect() {
    let tmp = tempfile::tempdir().unwrap();
    let gate = Arc::new(Notify::new());
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut provider = SplitProvider::new(
        vec![
            tool_response(
                "start",
                "task",
                json!({
                    "description":"read note", "role":"explore", "prompt":"initial",
                    "background":true, "model":"split/child-b","reasoning_effort":"low"
                }),
            ),
            text_response("started"),
            tool_response(
                "queue",
                "task",
                json!({
                    "name":"explore#1", "prompt":"queued", "background":true, "model":" default ","reasoning_effort":"default"
                }),
            ),
            text_response("queued"),
            tool_response(
                "redirect",
                "task",
                json!({
                    "name":"explore#1", "prompt":"redirected", "interrupt":true,
                    "background":true, "model":"split/default"
                }),
            ),
            text_response("redirected"),
            tool_response(
                "stop",
                "task",
                json!({
                    "name":"explore#1", "interrupt":true, "model":"default"
                }),
            ),
            text_response("stopped"),
        ],
        vec![text_response("first response")],
        Some(gate.clone()),
    );
    provider.captured = Some(tx);
    let mut config = AppConfig::default();
    config.subagents.wake_on_finish = false;
    let app = spawn_split(tmp.path(), provider, config).await;
    app.prompt("/model split/parent-a").await.unwrap();
    assert_eq!(app.state().levels.model, "split/parent-a");
    assert_eq!(app.prompt("start").await.unwrap(), "started");
    next_child(&mut rx, "initial", "split/child-b", ReasoningEffort::Low).await;
    let id = app.subagents()[0].id;
    app.prompt("/model split/parent-c").await.unwrap();
    assert_eq!(app.state().levels.model, "split/parent-c");
    assert_eq!(app.prompt("queue").await.unwrap(), "queued");
    assert_eq!(app.subagents()[0].dialog.queued, 1);
    assert!(rx.is_empty());
    gate.notify_one();
    next_child(&mut rx, "queued", "split/child-b", ReasoningEffort::Default).await;
    assert_eq!(app.prompt("redirect").await.unwrap(), "redirected");
    next_child(
        &mut rx,
        "redirected",
        "split/default",
        ReasoningEffort::Default,
    )
    .await;
    assert_eq!(app.prompt("stop").await.unwrap(), "stopped");
    assert!(has_text(&app, |s| s.contains("Stopping explore#1")));
    wait_state(&app, |s| {
        s.levels.subagents[0].status == NodeStatus::Cancelled
    })
    .await;
    let nodes = app.subagents();
    assert_eq!(nodes[0].id, id);
    assert_eq!(nodes[0].dialog.queued, 0);
    assert_eq!(nodes[0].dialog.exchanges.len(), 3);
    assert!(rx.is_empty());
    app.shutdown().await;
}
