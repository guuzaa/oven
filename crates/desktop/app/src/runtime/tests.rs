use super::*;
use serde_json::json;
use std::sync::Arc;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
};
use tokio::sync::broadcast;

// Isolate the actual app's global config, session directory and recent index.
// Set HOME on the child process before Tokio starts any threads.
fn isolated(test: &str, run: impl Future<Output = ()>) {
    if std::env::var_os("OVEN_TEST_CHILD").is_some() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            tokio::time::timeout(Duration::from_secs(15), run)
                .await
                .unwrap()
        });
        return;
    }
    let home = tempdir::TempDir::new("oven-desktop").unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env_remove("OVEN_API_KEY")
        .env_remove("OVEN_MODEL")
        .env_remove("OVEN_BASE_URL")
        .env("OVEN_TEST_CHILD", "1")
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("NO_PROXY", "127.0.0.1")
        .current_dir(home.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{test} child exited with {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn desktop_defaults() {
    isolated("runtime::tests::desktop_defaults", async {
        use preferences::{Appearance, General};
        let home = oven_app::dirs::config_home().unwrap();
        assert_eq!(startup_project().await, None);
        assert!(!home.join("Workspace").exists());
        let missing = home.join("missing");
        projects::update_recent(missing.clone(), true)
            .await
            .unwrap();
        assert_eq!(startup_project().await, None);
        assert!(!missing.exists());
        let project = std::env::current_dir().unwrap().join("recent");
        std::fs::create_dir(&project).unwrap();
        // Exercise normalization on every platform, including verbatim Windows paths.
        let alias = project.join("..").join("recent");
        projects::update_recent(alias, true).await.unwrap();
        projects::update_recent(missing, true).await.unwrap();
        assert_eq!(
            startup_project().await,
            Some(project.canonicalize().unwrap())
        );
        let settings = General {
            mode: Some(AgentMode::Ask),
            appearance: Appearance::Dark,
            font_size: 18,
            all_replies: true,
            expand_steps: true,
        };
        preferences::save(None, Some(settings)).await.unwrap();
        assert_eq!(preferences::load().1, settings);
    });
}

#[test]
fn recent_sessions_skip_missing_and_invalid_ids() {
    isolated(
        "runtime::tests::recent_sessions_skip_missing_and_invalid_ids",
        async {
            let dir = dirs::sessions_dir().unwrap();
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("valid.jsonl"), "").unwrap();
            std::fs::write(dir.parent().unwrap().join("other.jsonl"), "").unwrap();
            let index = json!({"project": "valid", "gone": "missing", "invalid": "../other"});
            std::fs::write(dir.join("cwd_latest.json"), index.to_string()).unwrap();
            assert_eq!(recent().await, vec![PathBuf::from("project")]);
            for i in 0..12 {
                projects::update_recent(PathBuf::from(format!("desktop-{i}")), true)
                    .await
                    .unwrap();
            }
            let roots = recent().await;
            assert_eq!(roots.len(), 12);
            assert_eq!(roots[0], PathBuf::from("desktop-11"));
            assert_eq!(roots[11], PathBuf::from("desktop-0"));
        },
    );
}

#[test]
fn desktop_preferences_migrate_once_and_preserve_config() {
    isolated(
        "runtime::tests::desktop_preferences_migrate_once_and_preserve_config",
        async {
            use crate::i18n::Locale;
            use preferences::{Appearance, General};
            let dir = dirs::config_home().unwrap();
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("config.toml");
            let original = "max_iters = 17 # keep\n[providers.example]\napi_key = 'fixture'\n";
            std::fs::write(&path, original).unwrap();
            let legacy = dir.join("desktop-settings.json");
            let language = dir.join("desktop-language");
            std::fs::write(
                &legacy,
                r#"{"mode":"ask","appearance":"Light","font_size":17}"#,
            )
            .unwrap();
            std::fs::write(&language, "zh-CN").unwrap();
            let (lang, general) = preferences::load();
            assert_eq!(lang, Locale::Zh);
            assert_eq!(general.appearance, Appearance::Light);
            assert_eq!(general.mode, Some(AgentMode::Ask));
            assert_eq!(general.font_size, 17);
            let source = std::fs::read_to_string(&path).unwrap();
            assert!(source.starts_with(original));
            assert!(source.contains("[desktop]"));
            assert!(source.contains("language = \"zh-CN\""));
            assert!(source.contains("appearance = \"light\""));
            let source = source.replace("font_size = 17", "font_size = 16 # size");
            std::fs::write(&path, format!("{source}future_option = true\n")).unwrap();
            assert_eq!(preferences::load().1.font_size, 16);
            let next = General {
                font_size: 19,
                ..General::default()
            };
            preferences::save(None, Some(next)).await.unwrap();
            preferences::save(Some(Locale::Ko), None).await.unwrap();
            let saved = std::fs::read_to_string(&path).unwrap();
            assert!(saved.starts_with(original));
            assert!(saved.contains("font_size = 19 # size"));
            assert!(saved.contains("future_option = true"));
            assert!(!saved.contains("mode ="));
            assert_eq!(preferences::load(), (Locale::Ko, next));
            assert_eq!(std::fs::read_to_string(&language).unwrap(), "zh-CN");
            assert_eq!(
                serde_json::from_slice::<General>(&std::fs::read(legacy).unwrap()).unwrap(),
                general
            );
            std::fs::write(&path, "[desktop").unwrap();
            assert!(preferences::save(Some(lang), None).await.is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "[desktop");
        },
    );
}

#[test]
fn restore_project_during_window_creation() {
    isolated(
        "runtime::tests::restore_project_during_window_creation",
        async {
            let project = std::env::current_dir().unwrap();
            projects::update_recent(project.clone(), true)
                .await
                .unwrap();
            tokio::task::spawn_blocking(move || {
                let workers = Workers::new(tokio::runtime::Runtime::new().unwrap());
                let (configured, signal) = tokio::sync::oneshot::channel();
                let startup = workers.startup(None, signal);
                // Sidebar reads can finish even while config migration holds the session.
                assert_eq!(
                    startup.recent.blocking_recv().unwrap(),
                    std::slice::from_ref(&project)
                );
                let history = startup.history.blocking_recv().unwrap().unwrap();
                assert!(history.contains_key(&project));
                configured.send(()).unwrap();
                let opening = startup.opening.blocking_recv().unwrap().unwrap();
                assert_eq!(opening.root, project.canonicalize().unwrap());
                let connection = opening.ready.blocking_recv().unwrap().unwrap();
                drop(connection);
                opening.done.blocking_recv().unwrap();
                workers.shutdown();
            })
            .await
            .unwrap();
        },
    );
}

#[test]
fn startup_without_memory_tools() {
    isolated("runtime::tests::startup_without_memory_tools", async {
        let root = std::env::current_dir().unwrap().join("project");
        let home = dirs::config_home().unwrap();
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            home.join("config.toml"),
            "tools = ['file_read']\n[runtime]\ndefaults = false\n",
        )
        .unwrap();
        let (ready, rx) = tokio::sync::oneshot::channel();
        let (_quit, stop) = tokio::sync::watch::channel(false);
        let worker = tokio::spawn(connect(root.clone(), None, stop, ready));
        let connection = rx.await.unwrap().unwrap();
        assert!(connection.memory.is_none());
        let path = root.join("instructions.md");
        std::fs::write(&path, "Run the tests").unwrap();
        let note = memory::preview(&root, &path, oven_mem::MemoryKind::Preference).unwrap();
        let store = memory::editor_store(&root).await;
        let saved = memory::save(
            store,
            note,
            true,
            "Tests".into(),
            "Run the tests".into(),
            false,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(memory::load(root).await.unwrap()[0].id, saved.id);
        drop(connection);
        worker.await.unwrap();
    });
}

#[test]
fn startup() {
    isolated("runtime::tests::startup", async {
        let app = AppBuilder::new(std::env::current_dir().unwrap())
            .with_trace_mode(trace::TraceMode::Quiet)
            .open_interactive()
            .await
            .unwrap();
        let mut state = app.watch_state();
        let _events = app.subscribe_bounded();
        let mode = if state.borrow().levels.mode == AgentMode::Plan {
            AgentMode::Agent
        } else {
            AgentMode::Plan
        };
        app.apply(Command::SetMode { mode }).await.unwrap();
        assert_eq!(state.borrow_and_update().levels.mode, mode);
        assert_eq!(app.shutdown().await, 0);
        assert!(app.session_id().is_none());
        assert!(app.state().pending_request.is_none());
    });
}

#[test]
fn conversation() {
    if let Some(id) = std::env::var_os("OVEN_LOCK_PROBE") {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let builder = AppBuilder::new(std::env::current_dir().unwrap())
                .with_trace_mode(trace::TraceMode::Quiet);
            let reader = builder.open_session(id.to_str()).await.unwrap();
            assert!(reader.is_read_only());
            assert!(!reader.state().history.is_empty());
            assert!(reader.rewind().await.is_err());
            reader.shutdown().await;
        });
        return;
    }
    isolated("runtime::tests::conversation", conversation::run());
}

mod conversation;
mod plugins;
mod recovery;
#[test]
fn approvals_default_to_reject_and_keep_the_request_id() {
    let request_id = UserRequestId::next();
    let prompt = Prompt::from_event(AgentEvent::Tool(ToolEvent::ApprovalRequested {
        request_id,
        call_id: ToolCallId::next(),
        name: "example".into(),
        view: ToolView::named("example"),
    }))
    .unwrap();
    assert_eq!(prompt.id, request_id);
    assert!(!prompt.free);
    assert_eq!(
        prompt.options[0].1,
        UserResponse::Approval(ApprovalDecision::Rejected)
    );
    let limit = Prompt::from_event(AgentEvent::Turn(TurnEvent::LoopLimitReached {
        request_id,
        max_iters: 10,
    }))
    .unwrap();
    assert_eq!(
        limit.options[1].1,
        UserResponse::LoopLimit(LoopLimitDecision::Continue)
    );
}

#[test]
fn large_edits_keep_order_and_counts_across_chunk_boundaries() {
    let mut file = FileChange::default();
    let diff = (0..5000)
        .map(|i| format!("+ 中文行 {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    file.append(&diff, false);
    file.append("- 删除\n+ 替换", false);
    assert_eq!((file.edits, file.added, file.removed), (2, 5001, 1));
    assert!(
        file.chunks
            .iter()
            .all(|chunk| chunk.body.lines().count() <= 48)
    );
    assert_eq!(file.diff(), format!("{diff}\n- 删除\n+ 替换"));
}
