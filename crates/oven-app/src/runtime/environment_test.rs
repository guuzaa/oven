use super::*;
use crate::trust::{Environment, Project};
use oven_proto::PermissionProfile;

async fn turn(app: &App, text: &str) {
    let mut events = app.subscribe();
    app.submit(app.classify(text)).await.unwrap();
    tokio::time::timeout(settle_timeout(), async {
        while let Some(event) = events.recv().await {
            if is_turn_completed(&event) {
                return;
            }
        }
        panic!("session exited before completion");
    })
    .await
    .unwrap();
    wait_state(app, |s| s.levels.phase.is_idle()).await;
}

const ALIAS: &str = r#"
[runtime]
js='oven.registerTool({name:"read_copy",execute:oven.fs.read})'
"#;

fn read(id: &str, path: &str) -> Response {
    tool_response(id, "read_copy", serde_json::json!({"path":path}))
}

async fn fixture(
    root: &Path,
    config: &str,
    replies: Vec<Response>,
) -> (App, Arc<Mutex<Vec<Request>>>) {
    let mut builder = AppBuilder::interactive(root, Environment::Native)
        .with_config(toml::from_str(config).unwrap())
        .await;
    builder.load_memory().await;
    let requests = Arc::new(Mutex::new(Vec::new()));
    let mut provider = WindowedProvider::new(100_000, replies);
    provider.image_requests = Some(requests.clone());
    let app = spawn_app(&builder, Box::new(provider)).await;
    assert_eq!(
        app.state().levels.permissions.settings.profile,
        PermissionProfile::Native
    );
    (app, requests)
}

#[tokio::test]
async fn native_alias_and_web_declarations_follow_live_policy() {
    // Use the real decision store, isolated from both the invoking user and
    // tests running in parallel. No process-wide environment mutation.
    const CHILD: &str = "OVEN_TEST_NATIVE_ALIAS_HOME";
    let Some(home) = std::env::var_os(CHILD) else {
        let home = tempfile::tempdir().unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "runtime::tests::environment::native_alias_and_web_declarations_follow_live_policy",
                "--nocapture",
            ])
            .env(CHILD, home.path())
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env_remove("OVEN_NO_PLUGINS")
            .output()
            .unwrap();
        assert!(
            output.status.success()
                && String::from_utf8_lossy(&output.stdout).contains("NATIVE_ALIAS_VERIFIED"),
            "{output:?}"
        );
        return;
    };
    let home = PathBuf::from(home);
    assert_eq!(std::env::home_dir().as_deref(), Some(home.as_path()));
    assert!(!home.join(".oven").exists());
    let root = home.join("project");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("AGENTS.md"), "PROJECT_GUIDANCE").unwrap();
    std::fs::write(root.join("first"), "NATIVE_READ_OK").unwrap();
    std::fs::write(root.join("second"), "ASK_READ_OK").unwrap();
    std::fs::write(root.join("hidden"), "STALE_ALIAS_RAN").unwrap();
    Project::open(&root)
        .unwrap()
        .remember(Environment::Native)
        .unwrap();
    verify_policy_changes(&root).await;
    verify_disabled_binding(&root).await;
    verify_native_approval_after_revocation(&root).await;
    println!("NATIVE_ALIAS_VERIFIED");
}

fn declares(req: &Request, name: &str) -> bool {
    req.tools.iter().any(|t| t.name == name)
}

async fn verify_policy_changes(root: &Path) {
    let (app, requests) = fixture(
        root,
        ALIAS,
        vec![
            read("native", "first"),
            text_response("read"),
            read("ask", "second"),
            text_response("reviewed"),
            read("stale", "hidden"),
            text_response("rejected"),
            text_response("limited"),
        ],
    )
    .await;
    turn(&app, "inspect").await;
    app.submit(app.classify("/ask on")).await.unwrap();
    turn(&app, "review").await;
    app.submit(app.classify("/ask off")).await.unwrap();
    app.submit(app.classify("/permissions workspace"))
        .await
        .unwrap();
    turn(&app, "sandbox").await;
    app.submit(app.classify("/permissions read-only"))
        .await
        .unwrap();
    turn(&app, "read only").await;
    app.shutdown().await;
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 7);
    assert!(
        requests[0]
            .system
            .as_deref()
            .unwrap()
            .contains("PROJECT_GUIDANCE")
    );
    assert!(declares(&requests[0], "web_fetch"));
    assert!(format!("{:?}", requests[1].messages).contains("NATIVE_READ_OK"));
    assert!(declares(&requests[2], "read_copy"));
    assert!(!declares(&requests[2], "file_write") && !declares(&requests[2], "web_fetch"));
    assert!(format!("{:?}", requests[3].messages).contains("ASK_READ_OK"));
    assert!(declares(&requests[4], "file_read") && declares(&requests[4], "web_fetch"));
    for name in [
        "read_copy",
        "skill_read",
        "memory_list",
        "memory_read",
        "memory_search",
        "memory_write",
        "memory_forget",
    ] {
        assert!(declares(&requests[0], name), "{name}");
        if name != "read_copy" {
            assert!(!declares(&requests[2], name), "{name}");
        }
        assert!(
            requests[4..].iter().all(|request| !declares(request, name)),
            "{name}"
        );
    }
    assert!(!format!("{:?}", requests[5].messages).contains("STALE_ALIAS_RAN"));
    assert!(declares(&requests[6], "file_read"));
    for name in ["bash", "file_write", "web_fetch"] {
        assert!(!declares(&requests[6], name), "{name}");
    }
}

async fn verify_disabled_binding(root: &Path) {
    let config = format!("{ALIAS}\n[tools]\ndisable=['file_read']");
    let (app, requests) = fixture(
        root,
        &config,
        vec![read("disabled", "hidden"), text_response("denied")],
    )
    .await;
    turn(&app, "disabled alias").await;
    app.shutdown().await;
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert!(!declares(&requests[0], "read_copy") && !declares(&requests[0], "file_read"));
    assert!(!format!("{:?}", requests[1].messages).contains("STALE_ALIAS_RAN"));
}

async fn verify_native_approval_after_revocation(root: &Path) {
    let output = root.join(APPROVED_FILE);
    for stale in [true, false] {
        let command = write_approved_command();
        let call = tool_response("host", "bash", serde_json::json!({"command":command}));
        let (app, _) = fixture(root, "", vec![call, text_response("done")]).await;
        app.set_mode(AgentMode::Ask).await.unwrap();
        app.submit(app.classify("request a command")).await.unwrap();
        wait_state(&app, |s| s.pending_request.is_some()).await;
        let Some((
            _,
            AgentEvent::Tool(ToolEvent::ApprovalRequested {
                request_id,
                view,
                spec: Some(spec),
                ..
            }),
        )) = app.state().pending_request
        else {
            panic!("expected a command approval")
        };
        assert_eq!(spec.scope, oven_proto::ApprovalScope::Once);
        assert!(
            view.summary.contains(command)
                || view
                    .detail
                    .as_deref()
                    .is_some_and(|text| text.contains(command))
        );
        assert!(!output.exists());
        if stale {
            // A separate window revokes and then grants the same access again.
            let other = Project::open(root).unwrap();
            other.remember(Environment::ReadOnly).unwrap();
            other.remember(Environment::Native).unwrap();
        }
        let yes = UserResponse::Approval(ApprovalDecision::Approved);
        assert_eq!(app.respond(request_id, yes.clone()).await, !stale);
        wait_state(&app, |s| s.levels.phase.is_idle()).await;
        assert!(!app.respond(request_id, yes).await);
        app.shutdown().await;
        assert_eq!(output.exists(), !stale);
    }
    assert_eq!(std::fs::read_to_string(output).unwrap(), APPROVED_CONTENT);
}
