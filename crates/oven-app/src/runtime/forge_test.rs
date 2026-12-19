use super::*;
use crate::{FileReadTool, FileWriteTool};
use serde_json::json;

fn install(root: &Path) {
    fn copy_tree(src: &Path, dest: &Path) {
        std::fs::create_dir_all(dest).unwrap();
        for entry in std::fs::read_dir(src).unwrap() {
            let entry = entry.unwrap();
            let target = dest.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &target)
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }
    copy_tree(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/plugins/forge"),
        &root.join("plugins/forge"),
    );
    std::fs::write(root.join("README.md"), "example").unwrap();
}

async fn open(root: &Path, responses: Vec<Response>) -> (App, Arc<Mutex<Vec<Request>>>) {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let mut provider = WindowedProvider::new(100000, responses);
    provider.image_requests = Some(captured.clone());
    let mut router = Router::new();
    router.register(Box::new(provider));
    let agent = Agent::new(
        router,
        vec![
            Arc::new(FileReadTool::new(root)),
            Arc::new(FileWriteTool::new(root)),
        ],
    );
    (plugin_app(root, root, agents_from(agent)).await, captured)
}
fn scan() -> Response {
    tool_response("scan", "forge_scan", json!({}))
}
fn plan() -> Response {
    tool_response(
        "plan",
        "forge_plan",
        json!({"tasks":[{"id":"readme","title":"Inspect README","check":"Read file"}]}),
    )
}
fn change(id: &str, action: &str) -> Response {
    tool_response(
        id,
        "forge_checkpoint",
        json!({"action":action,"note":format!("{action} README.md")}),
    )
}

#[tokio::test]
async fn forge_local_commands_and_complete_workflow() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    install(root);
    let (app, requests) = open(
        root,
        vec![
            scan(),
            plan(),
            change("ready", "verify"),
            tool_response("check", "file_read", json!({"path":"README.md"})),
            change("report", "evidence"),
            change("review", "accept"),
            change("done", "finish"),
            text_response("verified"),
            text_response("audit"),
            text_response("ordinary"),
        ],
    )
    .await;
    let plugin = &app.state().plugins[0];
    assert_eq!(plugin.commands.len(), 1);
    assert!(
        plugin
            .subcommands
            .iter()
            .any(|(name, _)| name == "forge status")
    );
    for command in [
        "/forge",
        "/forge status",
        "/forge help",
        "/forge config retries 1",
        "/forge history",
    ] {
        app.prompt(command).await.unwrap();
        assert!(app.state().plugin_review.unwrap().display_only);
    }
    assert!(app.state().history.is_empty());
    assert!(requests.lock().unwrap().is_empty());
    assert_eq!(
        app.prompt("/forge run review the README").await.unwrap(),
        "verified"
    );
    let history = app.prompt("/forge history 1").await.unwrap();
    assert!(
        history.contains("completed") && history.contains("evidence README.md"),
        "{history}"
    );
    assert!(
        history.contains("7 tool calls") && history.contains("0 unsuccessful"),
        "{history}"
    );
    assert_eq!(app.prompt("/forge review").await.unwrap(), "audit");
    assert_eq!(app.prompt("hello").await.unwrap(), "ordinary");
    assert!(app.state().plugin_review.is_none());
    {
        let reqs = requests.lock().unwrap();
        let has = |i: usize, name: &str| reqs[i].tools.iter().any(|t| t.name == name);
        assert_eq!(reqs.len(), 10);
        assert!(has(0, "forge_scan") && has(1, "forge_plan"));
        assert!(has(2, "file_write") && has(9, "file_write"));
        for i in [0, 1, 3, 4, 5, 6, 7, 8] {
            assert!(!has(i, "file_write"));
        }
        assert!(reqs[7].tools.is_empty());
        assert!(!has(8, "forge_checkpoint"));
        assert!(reqs[9].tools.iter().all(|t| !t.name.starts_with("forge_")));
    }
    app.shutdown().await;
}

#[tokio::test]
async fn forge_blocks_retries_and_recovers_in_a_new_instance() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    install(root);
    let (app, _) = open(
        root,
        vec![
            scan(),
            plan(),
            change("a", "verify"),
            change("b", "issue"),
            text_response("blocked"),
        ],
    )
    .await;
    app.prompt("/forge config retries 0").await.unwrap();
    assert_eq!(app.prompt("/forge check example").await.unwrap(), "blocked");
    assert!(
        app.prompt("/forge status")
            .await
            .unwrap()
            .contains("Retry limit")
    );
    assert!(app.prompt("/forge resume").await.is_err());
    assert!(app.prompt("/forge new goal").await.is_err());
    app.shutdown().await;

    let (app, _) = open(
        root,
        vec![scan(), change("a", "block"), text_response("paused")],
    )
    .await;
    assert!(app.prompt("/forge config").await.unwrap().contains(": 0"));
    assert_eq!(app.prompt("/forge retry").await.unwrap(), "paused");
    assert!(
        app.prompt("/forge status")
            .await
            .unwrap()
            .contains("block README.md")
    );
    app.prompt("/forge cancel").await.unwrap();
    assert!(
        app.prompt("/forge history")
            .await
            .unwrap()
            .contains("cancelled")
    );
    app.shutdown().await;
}

#[tokio::test]
async fn forge_resume_scans_again_and_rejects_missing_evidence() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    install(root);
    let app = spawn_runtime(
        AppId::next(),
        agent_from(Box::new(MockProvider::new(vec![scan(), plan()]))),
        None,
        root.into(),
        AppConfig {
            max_iters: 2,
            ..Default::default()
        },
        Some(root.join("config.toml")),
    )
    .ready()
    .await
    .unwrap();
    let digest = app.state().plugins[0].digest.clone();
    app.prompt(format!("/plugins enable forge {}", &digest[..12]))
        .await
        .unwrap();
    let error = app.prompt("/forge inspect README").await.unwrap_err();
    assert!(error.to_string().contains(MAX_ITERS_EXCEEDED), "{error}");
    let paused = app.prompt("/forge pause").await.unwrap();
    assert!(paused.contains("paused · implement"), "{paused}");
    app.shutdown().await;
    std::fs::write(root.join("Cargo.toml"), "").unwrap();
    let (app, requests) = open(
        root,
        vec![
            scan(),
            change("a", "verify"),
            change("b", "evidence"),
            change("c", "block"),
            text_response("blocked"),
        ],
    )
    .await;
    assert_eq!(app.prompt("/forge resume").await.unwrap(), "blocked");
    let status = app.prompt("/forge status").await.unwrap();
    assert!(
        status.contains("Cargo.toml")
            && status.contains("blocked · verify")
            && status.contains("1 unsuccessful"),
        "{status}"
    );
    assert!(format!("{:?}", requests.lock().unwrap()[3].messages).contains("successful check"));
    app.shutdown().await;
}

#[tokio::test]
async fn forge_orders_dependencies_and_reopens_dependants_after_final_review() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    install(root);
    let mut steps = vec![
        scan(),
        tool_response(
            "cycle",
            "forge_plan",
            json!({"tasks":[{"id":"a","title":"a","check":"check","depends":["a"]}]}),
        ),
        tool_response(
            "plan",
            "forge_plan",
            json!({"tasks":[
                {"id":"b","title":"second","check":"inspect","depends":["a"]},
                {"id":"a","title":"first","check":"inspect"}
            ]}),
        ),
    ];
    for id in ["a", "b"] {
        steps.extend([
            change(&format!("ready{id}"), "verify"),
            tool_response(
                &format!("read{id}"),
                "file_read",
                json!({"path":"README.md"}),
            ),
            change(&format!("evidence{id}"), "evidence"),
            change(&format!("accept{id}"), "accept"),
        ]);
    }
    steps.extend([
        tool_response(
            "finding",
            "forge_checkpoint",
            json!({"action":"issue","task":"a","note":"incomplete coverage"}),
        ),
        change("stop", "block"),
        text_response("stopped"),
    ]);
    let (app, requests) = open(root, steps).await;
    assert_eq!(
        app.prompt("/forge run test dependency order")
            .await
            .unwrap(),
        "stopped"
    );
    assert!(format!("{:?}", requests.lock().unwrap()[2].messages).contains("cycle in plan"));
    let status = app.prompt("/forge").await.unwrap();
    assert!(
        status.contains("0/2")
            && status.contains("→ a  first")
            && status.contains("incomplete coverage"),
        "{status}"
    );
    assert!(!status.contains("Agent evidence:"), "{status}");
    app.shutdown().await;
}

#[tokio::test]
async fn forge_stops_after_two_premature_drafts() {
    let tmp = tempfile::tempdir().unwrap();
    install(tmp.path());
    let (app, requests) = open(
        tmp.path(),
        vec![
            text_response("premature"),
            text_response("still premature"),
            text_response("blocked"),
        ],
    )
    .await;
    app.prompt("/forge run test stall detection").await.unwrap();
    let status = app.prompt("/forge").await.unwrap();
    assert!(status.contains("No phase transition"), "{status}");
    assert!(requests.lock().unwrap()[2].tools.is_empty());
    app.shutdown().await;
}
