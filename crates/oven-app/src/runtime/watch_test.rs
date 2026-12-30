use super::{
    App, AppBuilder, AppConfig, AppEvent, AppPhase, ContentBlock, GatedProvider, MockProvider,
    Response,
    environment::{fixture, isolated_test, turn},
    has_text, history, notification, settle_timeout, spawn_app, text_response, tool_response,
    wait_state, wait_woken_turn,
};
use crate::trust::{Environment, Project};
use oven_proto::{Input, WatchEvent};
use serde_json::json;
use std::{fs, path::Path, sync::Arc, time::Duration};
use tokio::{
    sync::{Notify, mpsc},
    time::timeout,
};

const FILE: &str = "result.txt";
const CONTENT: &str = "PRIVATE_FILE_CONTENT";
const CHANGED: &str = "Watch #1 · changed · result.txt";
const MODEL_NOTICE: &str = "[watch notice] Watch #1 · changed";
const FILE_POLL_BUDGET: Duration = Duration::from_secs(4);

async fn launch(root: &Path, responses: Vec<Response>) -> App {
    spawn_app(
        &AppBuilder::new(root),
        Box::new(MockProvider::new(responses)),
    )
    .await
}

async fn slash(app: &App, line: &str) {
    let input = app.classify(line);
    assert!(matches!(input, Input::Slash { .. }), "{line}");
    timeout(settle_timeout(), app.submit(input))
        .await
        .expect("a slash command blocked on another turn")
        .unwrap();
}

async fn ready(app: &App, count: usize) {
    wait_state(app, |s| {
        s.levels.watches.len() == count && s.levels.watches.iter().all(|job| job.ready)
    })
    .await;
}

async fn notice(events: &mut mpsc::UnboundedReceiver<Arc<AppEvent>>) -> String {
    timeout(FILE_POLL_BUDGET + settle_timeout(), async {
        while let Some(event) = events.recv().await {
            if let Some(text) = notification(&event) {
                return text.to_owned();
            }
        }
        panic!("the session exited before the watch reported");
    })
    .await
    .expect("missing watch notification")
}

fn watch_file() -> Response {
    tool_response("watch-file", "watch", json!({"event":"change","path":FILE}))
}

fn rejected(app: &App, id: &str) -> bool {
    history(app).iter().any(|message| message.content.iter().any(|block| {
        matches!(block, ContentBlock::ToolResult { tool_use_id, is_error: true, .. } if tool_use_id == id)
    }))
}

#[tokio::test]
async fn user_file_watches_report_once_without_consuming_a_model_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join(FILE), "before").unwrap();
    fs::write(root.join("old.txt"), "old").unwrap();
    let app = launch(root, vec![text_response("still listening")]).await;
    slash(&app, "/watch change result.txt").await;
    slash(&app, "/watch create new.txt").await;
    slash(&app, "/watch remove old.txt").await;
    ready(&app, 3).await;
    let state = app.state();
    assert!(state.levels.phase.is_idle() && state.queued_inputs.is_empty());
    assert!(state.history.is_empty());
    let jobs: Vec<_> = state
        .levels
        .watches
        .iter()
        .map(|w| (w.id, w.event, w.path.as_deref()))
        .collect();
    assert_eq!(
        jobs,
        [
            (1, WatchEvent::Change, Some(FILE)),
            (2, WatchEvent::Create, Some("new.txt")),
            (3, WatchEvent::Remove, Some("old.txt")),
        ]
    );
    turn(&app, "Keep talking").await;
    assert!(has_text(&app, |s| s == "still listening"));
    let mut events = app.subscribe();
    fs::write(root.join(FILE), CONTENT).unwrap();
    fs::write(root.join("new.txt"), CONTENT).unwrap();
    fs::remove_file(root.join("old.txt")).unwrap();
    let mut messages = Vec::new();
    for _ in jobs {
        messages.push(notice(&mut events).await);
    }
    messages.sort();
    assert_eq!(
        messages,
        [
            CHANGED,
            "Watch #2 · created · new.txt",
            "Watch #3 · removed · old.txt"
        ]
    );
    ready(&app, 0).await;
    assert!(app.state().levels.phase.is_idle());
    assert_eq!(history(&app).len(), 2);
    assert!(!has_text(&app, |s| s.contains("Watch #") || s.contains(CONTENT)));
    app.shutdown().await;
}

#[tokio::test]
async fn a_user_timer_can_start_and_expire_during_a_running_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let gate = Arc::new(Notify::new());
    let provider = GatedProvider::new(Arc::clone(&gate), vec![text_response("continued")]);
    let app = spawn_app(&AppBuilder::new(tmp.path()), Box::new(provider)).await;
    app.submit(Input::Chat("working".into())).await.unwrap();
    wait_state(&app, |s| matches!(s.levels.phase, AppPhase::Running { .. })).await;
    slash(&app, "/watch after 1s").await;
    ready(&app, 1).await;
    let mut events = app.subscribe();
    assert_eq!(notice(&mut events).await, "Watch #1 · timer elapsed");
    assert_eq!(app.state().levels.last_manual_watch, Some(1));
    assert!(matches!(app.state().levels.phase, AppPhase::Running { .. }));
    assert!(app.state().queued_inputs.is_empty());
    ready(&app, 0).await;
    gate.notify_one();
    wait_state(&app, |s| s.levels.phase.is_idle()).await;
    assert!(has_text(&app, |s| s == "continued"));
    assert_eq!(history(&app).len(), 2);
    slash(&app, "/clear").await;
    wait_state(&app, |s| s.levels.last_manual_watch.is_none()).await;
    app.shutdown().await;
}

#[tokio::test]
async fn list_stop_and_clear_manage_only_live_watches() {
    let tmp = tempfile::tempdir().unwrap();
    let app = launch(tmp.path(), vec![]).await;
    slash(&app, "/watch after 1h").await;
    slash(&app, "/watch create new.txt").await;
    ready(&app, 2).await;
    let mut events = app.subscribe();
    slash(&app, "/watch list").await;
    let list = notice(&mut events).await;
    assert!(list.contains("Watch #1") && list.contains("Watch #2") && list.contains("new.txt"));
    slash(&app, "/watch stop 1").await;
    assert_eq!(notice(&mut events).await, "Watch #1 · stopped");
    assert_eq!(app.state().levels.last_manual_watch, None);
    ready(&app, 1).await;
    assert_eq!(app.state().levels.watches[0].id, 2);
    slash(&app, "/watch stop all").await;
    ready(&app, 0).await;
    slash(&app, "/watch after 1h").await;
    ready(&app, 1).await;
    slash(&app, "/clear").await;
    ready(&app, 0).await;
    assert!(history(&app).is_empty());
    app.shutdown().await;
}

#[tokio::test]
async fn an_idle_wake_reports_only_the_event_and_cannot_rearm_itself() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join(FILE);
    fs::write(&path, "before").unwrap();
    let mut config = AppConfig::default();
    config.subagents.wake_on_finish = false;
    let builder = AppBuilder::new(tmp.path()).with_config(config).await;
    let app = spawn_app(
        &builder,
        Box::new(MockProvider::new(vec![
            watch_file(),
            text_response("watching"),
            tool_response("repeat", "watch", json!({"event":"after","seconds":60})),
            text_response("notified"),
        ])),
    )
    .await;
    turn(&app, "Watch for a change").await;
    ready(&app, 1).await;
    let mut notifications = app.subscribe();
    let mut turns = app.subscribe();
    fs::write(&path, CONTENT).unwrap();
    assert_eq!(notice(&mut notifications).await, CHANGED);
    wait_woken_turn(&mut turns, app.agent_id()).await;
    wait_state(&app, |s| s.levels.phase.is_idle()).await;
    assert!(has_text(&app, |s| s == MODEL_NOTICE));
    assert!(!has_text(&app, |s| s.contains(CONTENT)));
    assert!(has_text(&app, |s| s == "notified"));
    assert_eq!(app.state().levels.last_manual_watch, None);
    assert!(rejected(&app, "repeat"));
    assert!(has_text(&app, |s| s.contains("interactive turn")));
    assert!(app.state().levels.watches.is_empty());
    app.shutdown().await;
}

#[tokio::test]
async fn headless_tool_calls_cannot_start_a_watch() {
    let tmp = tempfile::tempdir().unwrap();
    let app = launch(tmp.path(), vec![watch_file(), text_response("done")]).await;
    assert!(app.prompt("/watch after 1h").await.is_err());
    assert_eq!(app.prompt("Watch this").await.unwrap(), "done");
    assert!(app.state().levels.watches.is_empty());
    assert!(rejected(&app, "watch-file"));
    assert!(has_text(&app, |s| s.contains("interactive turn")));
    app.shutdown().await;
}

#[tokio::test]
async fn a_model_cannot_inspect_or_stop_user_watches() {
    let tmp = tempfile::tempdir().unwrap();
    let app = launch(
        tmp.path(),
        vec![
            tool_response("list", "watch", json!({"action":"list"})),
            tool_response("stop", "watch", json!({"action":"stop","id":1})),
            text_response("done"),
        ],
    )
    .await;
    slash(&app, "/watch create private-name.txt").await;
    ready(&app, 1).await;
    turn(&app, "Inspect your active watches").await;
    assert!(!has_text(&app, |s| s.contains("private-name.txt")));
    assert!(!rejected(&app, "list"));
    assert!(rejected(&app, "stop"));
    assert_eq!(app.state().levels.watches.len(), 1);
    slash(&app, "/permissions read-only").await;
    ready(&app, 0).await;
    app.shutdown().await;
}

#[tokio::test]
async fn disabling_watch_blocks_manual_and_stale_tool_requests() {
    let tmp = tempfile::tempdir().unwrap();
    let mut config = AppConfig::default();
    config.runtime.disable_tools.push("watch".into());
    let builder = AppBuilder::new(tmp.path()).with_config(config).await;
    let provider = MockProvider::new(vec![watch_file(), text_response("done")]);
    let app = spawn_app(&builder, Box::new(provider)).await;
    assert!(!app.slash_commands().iter().any(|(name, _)| name == "watch"));
    let stale = app.classify("/watch after 1h");
    assert!(matches!(stale, Input::Slash { .. }));
    assert!(app.submit(stale).await.is_err());
    turn(&app, "Watch this").await;
    assert!(rejected(&app, "watch-file"));
    assert!(app.state().levels.watches.is_empty());
    app.shutdown().await;
}

#[tokio::test]
async fn native_model_notice_waits_for_the_next_user_turn() {
    let Some(root) = isolated_test("watch::native_model_notice_waits_for_the_next_user_turn")
    else {
        return;
    };
    Project::open(&root)
        .unwrap()
        .remember(Environment::Native)
        .unwrap();
    let path = root.join(FILE);
    fs::write(&path, "before").unwrap();
    let (app, requests) = fixture(
        &root,
        "",
        vec![
            watch_file(),
            text_response("watching"),
            text_response("after user input"),
        ],
    )
    .await;
    turn(&app, "Watch for a change").await;
    ready(&app, 1).await;
    let mut events = app.subscribe();
    fs::write(&path, CONTENT).unwrap();
    assert_eq!(notice(&mut events).await, CHANGED);
    ready(&app, 0).await;
    assert!(app.state().levels.phase.is_idle());
    assert_eq!(requests.lock().unwrap().len(), 2);
    assert!(!has_text(&app, |s| s.contains(MODEL_NOTICE)));
    turn(&app, "Continue").await;
    assert!(has_text(&app, |s| s == MODEL_NOTICE));
    assert!(has_text(&app, |s| s == "after user input"));
    {
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert!(requests[2].messages.iter().any(|message| {
            message
                .content
                .iter()
                .any(|block| matches!(block, ContentBlock::Text { text } if text == MODEL_NOTICE))
        }));
    }
    app.shutdown().await;
    println!("ENVIRONMENT_VERIFIED");
}
