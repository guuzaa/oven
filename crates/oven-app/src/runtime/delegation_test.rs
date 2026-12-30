use super::{
    App, AppBuilder, AppConfig, ChildRequest, MAX_ITERS_EXCEEDED, NodeStatus, Response,
    SplitProvider, has_text, parallel_tool_response, settle_timeout, spawn_app, text_response,
    tool_response, wait_state,
};
use oven_proto::AgentMode;
use serde_json::json;
use std::{fs, path::Path, sync::Arc};
use tokio::{
    sync::{Notify, mpsc},
    time::timeout,
};

const ROLES: [&str; 2] = ["developer", "tester"];
const PROMPT: &str = "Add the regression fixture";
const REPORT: &str = "Verified the fixture";
const FOLLOW_UP: &str = "Review the result again";
const FIXTURE: &str = "regression.txt";

fn task(role: &str, long: bool) -> Response {
    tool_response(
        "delegate",
        "task",
        json!({"role":role,"prompt":PROMPT,"description":"verify","long_running":long}),
    )
}

fn write_fixture(role: &str) -> Response {
    tool_response(
        "write",
        "file_write",
        json!({"path":FIXTURE,"content":role}),
    )
}

async fn launch(root: &Path, provider: SplitProvider) -> App {
    let mut config = AppConfig::default();
    config.subagents.max_iters = 1;
    config.subagents.long_max_iters = Some(3);
    config.subagents.wake_on_finish = false;
    let builder = AppBuilder::new(root).with_config(config).await;
    spawn_app(&builder, Box::new(provider)).await
}

async fn child_request(rx: &mut mpsc::UnboundedReceiver<ChildRequest>) -> Vec<String> {
    timeout(settle_timeout(), rx.recv())
        .await
        .unwrap()
        .unwrap()
        .0
}

#[tokio::test]
async fn long_tasks_return_before_the_child_and_finish_after_multiple_steps() {
    for role in ROLES {
        let temp = tempfile::tempdir().unwrap();
        let gate = Arc::new(Notify::new());
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut provider = SplitProvider::new(
            vec![task(role, true), text_response("started")],
            vec![
                write_fixture(role),
                tool_response("read", "file_read", json!({"path":FIXTURE})),
                text_response(REPORT),
            ],
            Some(gate.clone()),
        );
        provider.captured = Some(tx);
        let app = launch(temp.path(), provider).await;
        assert_eq!(
            timeout(settle_timeout(), app.prompt("start"))
                .await
                .unwrap()
                .unwrap(),
            "started"
        );
        assert_eq!(child_request(&mut rx).await, [PROMPT]);
        let child = &app.subagents()[0];
        assert_eq!(child.role, role);
        assert!(child.background && child.status.is_active());
        assert!(has_text(&app, |s| s.contains(&child.name)));
        assert!(!temp.path().join(FIXTURE).exists());
        gate.notify_one();
        child_request(&mut rx).await;
        assert_eq!(fs::read_to_string(temp.path().join(FIXTURE)).unwrap(), role);
        gate.notify_one();
        child_request(&mut rx).await;
        gate.notify_one();
        wait_state(&app, |s| !s.levels.subagents[0].status.is_active()).await;
        let finished = &app.subagents()[0];
        assert_eq!(finished.id, child.id);
        assert_eq!(finished.status, NodeStatus::Completed);
        assert_eq!((finished.steps, finished.tool_calls), (3, 2));
        assert_eq!(&*finished.dialog.exchanges[0].answer, REPORT);
        app.shutdown().await;
    }
}

#[tokio::test]
async fn ordinary_tasks_keep_their_iteration_limit_and_can_be_followed_up() {
    for role in ROLES {
        let temp = tempfile::tempdir().unwrap();
        let provider = SplitProvider::new(
            vec![
                task(role, false),
                text_response("stopped"),
                tool_response(
                    "extend",
                    "task",
                    json!({"name":format!("{role}#1"),"prompt":FOLLOW_UP,"long_running":true}),
                ),
                text_response("resumed"),
            ],
            vec![
                write_fixture(role),
                tool_response("inspect", "file_read", json!({"path":FIXTURE})),
                text_response(REPORT),
                tool_response("recheck", "file_read", json!({"path":FIXTURE})),
            ],
            None,
        );
        let app = launch(temp.path(), provider).await;
        assert_eq!(app.prompt("start").await.unwrap(), "stopped");
        let child = &app.subagents()[0];
        assert_eq!(child.role, role);
        assert!(!child.background);
        assert_eq!((child.steps, child.tool_calls), (1, 1));
        assert!(
            matches!(&child.status, NodeStatus::Failed { error } if error == MAX_ITERS_EXCEEDED)
        );
        assert_eq!(fs::read_to_string(temp.path().join(FIXTURE)).unwrap(), role);
        assert_eq!(app.prompt("continue").await.unwrap(), "resumed");
        wait_state(&app, |s| {
            s.levels.subagents[0].status == NodeStatus::Completed
        })
        .await;
        let resumed = &app.subagents()[0];
        assert_eq!(resumed.id, child.id);
        assert!(resumed.background);
        assert_eq!(resumed.steps, 2);
        assert_eq!(&*resumed.dialog.exchanges[1].answer, REPORT);
        app.follow_up_subagent(child.id, "One more check".into(), false)
            .await
            .unwrap();
        wait_state(&app, |s| {
            let node = &s.levels.subagents[0];
            node.dialog.exchanges.len() == 3 && !node.status.is_active()
        })
        .await;
        let ordinary = &app.subagents()[0];
        assert_eq!(ordinary.steps, 1);
        assert_eq!(ordinary.status, child.status);
        assert!(ordinary.dialog.exchanges[2].from_user);
        app.shutdown().await;
    }
}

#[tokio::test]
async fn stopping_a_background_task_cancels_its_queued_follow_up() {
    for (role, long) in [("developer", false), ("tester", true)] {
        let temp = tempfile::tempdir().unwrap();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut provider = SplitProvider::new(
            vec![
                tool_response(
                    "start",
                    "task",
                    json!({"role":role,"prompt":PROMPT,"description":"verify","long_running":long,"background":true}),
                ),
                text_response("started"),
            ],
            vec![],
            Some(Arc::new(Notify::new())),
        );
        provider.captured = Some(tx);
        let app = launch(temp.path(), provider).await;
        assert_eq!(
            timeout(settle_timeout(), app.prompt("start"))
                .await
                .unwrap()
                .unwrap(),
            "started"
        );
        assert_eq!(child_request(&mut rx).await, [PROMPT]);
        let id = app.subagents()[0].id;
        app.follow_up_subagent(id, FOLLOW_UP.into(), false)
            .await
            .unwrap();
        assert_eq!(app.subagents()[0].dialog.queued, 1);
        app.stop_subagent(id);
        wait_state(&app, |s| {
            s.levels.subagents[0].status == NodeStatus::Cancelled
        })
        .await;
        let stopped = &app.subagents()[0];
        assert_eq!(stopped.dialog.queued, 0);
        assert_eq!(stopped.dialog.exchanges.len(), 1);
        assert!(rx.is_empty());
        app.shutdown().await;
    }
}

#[tokio::test]
async fn plan_and_read_only_reject_write_roles_even_for_long_tasks() {
    for plan in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let provider = SplitProvider::new(
            vec![
                parallel_tool_response(&ROLES.map(|role| {
                    (role, "task", json!({"role":role,"prompt":PROMPT,"description":"verify","long_running":true}))
                })),
                text_response("done"),
            ],
            vec![],
            None,
        );
        let app = launch(temp.path(), provider).await;
        if plan {
            app.set_mode(AgentMode::Plan).await.unwrap();
        } else {
            app.submit(app.classify("/permissions read-only"))
                .await
                .unwrap();
        }
        assert_eq!(app.prompt("delegate").await.unwrap(), "done");
        assert!(app.subagents().is_empty());
        app.shutdown().await;
    }
}
