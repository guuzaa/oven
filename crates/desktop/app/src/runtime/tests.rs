use super::*;
use serde_json::json;
use std::sync::Arc;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
};
use tokio::sync::broadcast;

async fn quiet_app() -> App {
    AppBuilder::new(std::env::current_dir().unwrap())
        .with_trace_mode(trace::TraceMode::Quiet)
        .open_interactive()
        .await
        .unwrap()
}

async fn test_connection(
    root: PathBuf,
    id: Option<String>,
    quit: watch::Receiver<bool>,
) -> (Connection, tokio::task::JoinHandle<()>) {
    let (tx, ready) = tokio::sync::oneshot::channel();
    let worker = tokio::spawn(connect(root, id, quit, tx));
    (ready.await.unwrap().unwrap(), worker)
}

impl Connection {
    #[track_caller]
    fn issue(&self, command: Command) {
        self.send.send(command).unwrap();
    }

    #[track_caller]
    fn chat(&self, text: impl Into<String>) {
        self.issue(Command::Submit {
            input: Input::Chat(text.into()),
        });
    }

    async fn wait_for(&mut self, condition: impl FnMut(&Frame) -> bool) -> watch::Ref<'_, Frame> {
        self.frames.wait_for(condition).await.unwrap()
    }
}

// Isolate the actual app's global config, session directory and recent index.
// Set HOME on the child process before Tokio starts any threads.
fn isolated(test: &str, run: impl Future<Output = ()>) {
    if in_test_home(test) {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            tokio::time::timeout(Duration::from_secs(15), run)
                .await
                .unwrap()
        });
    }
}

pub(crate) fn in_test_home(test: &str) -> bool {
    if std::env::var_os("OVEN_TEST_CHILD").is_some() {
        return true;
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
    false
}

#[test]
fn desktop_defaults() {
    isolated("runtime::tests::desktop_defaults", async {
        use preferences::{Appearance, General};
        let home = oven_app::dirs::config_home().unwrap();
        assert_eq!(startup_workspace().await, None);
        assert!(!home.join("Workspace").exists());
        let missing = home.join("missing");
        workspaces::update_recent(missing.clone(), true)
            .await
            .unwrap();
        assert_eq!(startup_workspace().await, None);
        assert!(!missing.exists());
        let project = std::env::current_dir().unwrap().join("recent");
        std::fs::create_dir(&project).unwrap();
        // Exercise normalization on every platform, including verbatim Windows paths.
        let alias = project.join("..").join("recent");
        workspaces::update_recent(alias, true).await.unwrap();
        workspaces::update_recent(missing, true).await.unwrap();
        assert_eq!(
            startup_workspace().await,
            Some(project.canonicalize().unwrap())
        );
        assert!(!preferences::load().1.auto_download_updates);
        let settings = General {
            mode: Some(AgentMode::Ask),
            appearance: Appearance::Dark,
            preset: oven_ui::Preset::Pine,
            font_family: Some("Microsoft YaHei UI".into()),
            font_size: 18,
            all_replies: true,
            restore_window: false,
            windows_quit_confirmed: false,
            auto_download_updates: true,
            expand_steps: true,
            browser_use: false,
            browser_files: false,
            browser_screenshots: false,
            browser_diagnostics: false,
        };
        preferences::save_general(settings.clone()).await.unwrap();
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
                workspaces::update_recent(PathBuf::from(format!("desktop-{i}")), true)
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
fn desktop_layout_keeps_language_settings_and_panel_edits_independent() {
    isolated(
        "runtime::tests::desktop_layout_keeps_language_settings_and_panel_edits_independent",
        async {
            use crate::i18n::Locale;
            use preferences::{Appearance, General, Layout};
            let dir = dirs::config_home().unwrap();
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("desktop-layout.toml");
            std::fs::write(&path, "language = 'zh-CN'\nappearance = 'dark'\nfont_family = 'Arial'\ntheme = 'unknown'\nmode = 'ask'\nfont_size = 17 # size\nextra = true\n").unwrap();
            assert_eq!(preferences::startup_language(), Locale::Zh);
            let (lang, general, initial) = preferences::load();
            assert_eq!(lang, Locale::Zh);
            assert_eq!(general.appearance, Appearance::Dark);
            assert_eq!(general.mode, Some(AgentMode::Ask));
            assert_eq!(general.font_size, 17);
            assert_eq!(general.preset, oven_ui::Preset::Classic);
            assert_eq!(initial, Layout::default());
            let next = General {
                font_size: 19,
                ..General::default()
            };
            preferences::save_layout(
                initial,
                Layout {
                    sidebar_open: false,
                    ..initial
                },
            )
            .await
            .unwrap();
            preferences::save_general(next.clone()).await.unwrap();
            preferences::save_language(Locale::Ko).await.unwrap();
            preferences::save_layout(
                initial,
                Layout {
                    workbench_open: true,
                    ..initial
                },
            )
            .await
            .unwrap();
            let saved = std::fs::read_to_string(&path).unwrap();
            assert!(saved.contains("font_size = 19 # size"));
            assert!(saved.contains("extra = true"));
            assert!(!saved.contains("mode ="));
            assert!(!saved.contains("font_family"));
            assert_eq!(
                preferences::load(),
                (
                    Locale::Ko,
                    next,
                    Layout {
                        sidebar_open: false,
                        workbench_open: true,
                        ..initial
                    }
                )
            );
            assert!(!dir.join("config.toml").exists());
            preferences::save_language(None).await.unwrap();
            assert_eq!(
                preferences::startup_language(),
                preferences::default_language()
            );
            assert_eq!(preferences::load().0, preferences::default_language());
            assert!(!std::fs::read_to_string(&path).unwrap().contains("language"));
            std::fs::write(
                &path,
                "sidebar_open = false\nsidebar_width = nan\nworkspace_width = nan\nchat_width = -12.0\n",
            )
            .unwrap();
            assert_eq!(
                preferences::load().2,
                Layout {
                    sidebar_open: false,
                    ..initial
                }
            );
            std::fs::write(&path, "sidebar_open = false\nworkspace_open = true\nworkspace_width = 455.0\nchat_width = 731.0\n").unwrap();
            let layout = preferences::load().2;
            assert!(!layout.sidebar_open);
            assert!(layout.workbench_open);
            assert_eq!(layout.workbench_width, 455.);
            assert_eq!(layout.session_width, 731.);
            std::fs::write(&path, "[broken").unwrap();
            assert!(preferences::save_language(lang).await.is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "[broken");
        },
    );
}

#[test]
fn missed_runs_follow_the_builds_scheduler_and_its_own_timestamp() {
    isolated(
        "runtime::tests::missed_runs_follow_the_builds_scheduler_and_its_own_timestamp",
        async {
            use oven_client::{schedule::Outcome, wire};
            let home = dirs::config_home().unwrap();
            wire::directory().unwrap();
            for (dir, name) in [(&home, "release"), (&home.join("dev"), "development")] {
                oven_store::state(dir, |tx| {
                    tx.execute("INSERT INTO schedules(id,position,task) VALUES('task',0,'{}')", [])?;
                    tx.execute("INSERT INTO schedule_runs(schedule,started,session,outcome) VALUES('task',10,?1,?2)",
                        (name, serde_json::to_string(&Outcome::Completed)?))?;
                    Ok(())
                }).unwrap();
            }
            let (dev, release, name) = if wire::DEVELOPMENT {
                (1, 20, "development")
            } else {
                (20, 1, "release")
            };
            std::fs::write(
                home.join("desktop-layout.toml"),
                format!("last_dev_window_save = {dev}\nlast_window_save = {release}\n"),
            )
            .unwrap();
            assert_eq!(
                preferences::missed_schedules().await.unwrap(),
                [(name.to_owned(), false)]
            );
        },
    );
}

#[test]
fn window_restore_respects_disabled_and_invalid_settings() {
    isolated(
        "runtime::tests::window_restore_respects_disabled_and_invalid_settings",
        async {
            use preferences::{Onboarding, WindowState};
            let size = gpui::size(gpui::px(1340.), gpui::px(820.));
            let display = uuid::Uuid::from_u128(42);
            WindowState {
                size: Some(size),
                display: Some(display),
                maximized: true,
                session: None,
            }
            .save()
            .unwrap();
            let (_, onboarding, state) = preferences::load_desktop();
            assert_eq!(onboarding, Onboarding::Welcome);
            assert_eq!(state.size, Some(size));
            assert_eq!(state.display, Some(display));
            assert!(state.maximized);
            WindowState {
                maximized: false,
                ..state
            }
            .save()
            .unwrap();
            assert!(!preferences::load_desktop().2.maximized);
            let path = dirs::config_home().unwrap().join("desktop-layout.toml");
            std::fs::write(&path, "restore_window = false\nwindow_width = 900\nwindow_height = 650\nlast_project = 'project'\nlast_session = 'chat'\n").unwrap();
            let (_, _, state) = preferences::load_desktop();
            assert_eq!(state.size, Some(gpui::size(gpui::px(900.), gpui::px(650.))));
            assert!(state.session.is_none());
            std::fs::write(&path, "window_width = nan\nwindow_height = 650\n").unwrap();
            assert!(preferences::load_desktop().2.size.is_none());
        },
    );
}

#[test]
fn restore_project_during_window_creation() {
    isolated(
        "runtime::tests::restore_project_during_window_creation",
        async {
            let project = std::env::current_dir().unwrap();
            workspaces::update_recent(project.clone(), true)
                .await
                .unwrap();
            tokio::task::spawn_blocking(move || {
                let workers = Workers::new(tokio::runtime::Runtime::new().unwrap());
                let deleted = preferences::LastSession {
                    root: project.canonicalize().unwrap(),
                    id: "deleted".into(),
                };
                trust::Project::open(&project)
                    .unwrap()
                    .remember(trust::Environment::Sandbox)
                    .unwrap();
                let startup = workers.startup(None, Some(deleted), false);
                assert_eq!(
                    startup.recent.blocking_recv().unwrap(),
                    std::slice::from_ref(&project)
                );
                let history = startup.history.blocking_recv().unwrap().unwrap();
                assert!(history.contains_key(&project));
                let opening = startup.opening.blocking_recv().unwrap().unwrap();
                assert_eq!(opening.root, project.canonicalize().unwrap());
                assert!(opening.session.is_none());
                let (ready, done) = opening.connection.unwrap();
                let connection = ready.blocking_recv().unwrap().unwrap();
                drop(connection);
                done.blocking_recv().unwrap();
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
fn watch_commands_leave_the_chat_free_and_keep_the_session_attached() {
    isolated(
        "runtime::tests::watch_commands_leave_the_chat_free_and_keep_the_session_attached",
        async {
            let root = std::env::current_dir().unwrap();
            let (shutdown, stop) = watch::channel(false);
            let (mut conn, worker) = test_connection(root, None, stop).await;
            for (processed, line, active) in
                [(1, "/watch after 1h", true), (2, "/watch stop 1", false)]
            {
                conn.issue(Command::Schedule {
                    input: Input::Chat(line.into()),
                    delivery: Delivery::NextTurn,
                });
                let frame = conn
                    .wait_for(|frame| frame.commands_processed == processed)
                    .await;
                assert!(frame.error.is_none());
                assert!(frame.settled());
                assert_eq!(frame.can_detach(), !active);
                assert_eq!(frame.levels.watches.len(), usize::from(active));
                assert!(frame.outbox.scheduled.is_empty());
                assert!(frame.outbox.waiting.is_empty());
                assert!(frame.live.is_empty());
                assert_eq!(frame.history.message_count, 0);
                assert!(
                    frame
                        .notice
                        .as_ref()
                        .is_some_and(|(text, _)| text.starts_with("Watch #1"))
                );
            }
            shutdown.send(true).unwrap();
            worker.await.unwrap();
        },
    );
}

#[test]
fn startup() {
    isolated("runtime::tests::startup", async {
        let app = quiet_app().await;
        let mut state = app.watch_state();
        let _events = app.subscribe_bounded();
        let mode = if !oven_app::PTC_SUPPORTED || state.borrow().levels.mode == AgentMode::Ptc {
            AgentMode::Agent
        } else {
            AgentMode::Ptc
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
fn scoped_approval_options_have_separate_host_and_origin_actions() {
    use crate::i18n::{Key, Locale};
    use ApprovalDecision::*;
    use oven_app::{ApprovalScope, ApprovalSpec, Principal};
    for (scope, expected) in [
        (ApprovalScope::HostReview, vec![Rejected, ReviewHost]),
        (ApprovalScope::HostOnce, vec![Rejected, ConfirmHostOnce]),
        (
            ApprovalScope::WebGet {
                origin: "https://docs.rs".into(),
            },
            vec![Rejected, Approved, AllowSessionOrigin],
        ),
    ] {
        let mut view = ToolView::named("run command");
        view.detail = Some("powershell.exe -Command · cwd project · timeout 300000 ms".into());
        let prompt = Prompt::from_event(AgentEvent::Tool(ToolEvent::ApprovalRequested {
            spec: Some(ApprovalSpec {
                scope: scope.clone(),
                principal: Principal::Agent,
                operation_id: UserRequestId::next(),
                controller_epoch: 1,
                policy_epoch: 1,
            }),
            request_id: UserRequestId::next(),
            call_id: ToolCallId::next(),
            name: "bash".into(),
            view,
        }))
        .unwrap();
        for lang in Locale::ALL {
            let text = prompt.text.render(lang);
            let option = prompt.options[1].0.render(lang);
            match scope {
                ApprovalScope::HostReview => {
                    assert!(text.contains(lang.get(Key::PermissionReviewWarning)));
                    assert!(!text.contains("run command"));
                    assert_eq!(option, lang.get(Key::PermissionReviewHost));
                }
                ApprovalScope::HostOnce => {
                    assert!(text.contains(lang.get(Key::PermissionRunWarning)));
                    assert!(text.contains("bash") && text.contains("run command"));
                    assert!(
                        text.contains("powershell.exe -Command · cwd project · timeout 300000 ms")
                    );
                    assert_eq!(option, lang.get(Key::PermissionRunHost));
                }
                _ => {}
            }
        }
        assert_eq!(
            prompt
                .options
                .into_iter()
                .map(|(_, answer)| answer)
                .collect::<Vec<_>>(),
            expected
                .into_iter()
                .map(UserResponse::Approval)
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn approvals_default_to_reject_and_keep_the_request_id() {
    let request_id = UserRequestId::next();
    let prompt = Prompt::from_event(AgentEvent::Tool(ToolEvent::ApprovalRequested {
        spec: None,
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

#[test]
fn shared_session_visibility_transfers_control_both_ways() {
    isolated(
        "runtime::tests::shared_session_visibility_transfers_control_both_ways",
        async {
            let root = std::env::current_dir().unwrap();
            let server = tokio::spawn(oven_server::serve());
            while !oven_client::wire::directory().unwrap().join("pid").exists() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            let (quit, stop) = watch::channel(false);
            let (ready, rx) = tokio::sync::oneshot::channel();
            let desktop = tokio::spawn(connect_with(
                root.clone(),
                None,
                stop,
                ready,
                true,
                Access::Sandbox,
            ));
            let mut connection = rx.await.unwrap().unwrap();
            if oven_app::PTC_SUPPORTED {
                assert_eq!(
                    connection.frames.borrow().modes.as_slice(),
                    &[AgentMode::Agent, AgentMode::Ptc]
                );
            }
            let id = connection
                .frames
                .borrow()
                .levels
                .session
                .id
                .clone()
                .unwrap();
            let terminal =
                oven_client::open_interactive(&root, Some(&id), false, trust::Environment::Sandbox)
                    .await
                    .unwrap();
            let _events = terminal.subscribe();
            assert!(terminal.is_read_only());
            let mut state = terminal.watch_state();
            // Both channels may be ready on the same poll. All commands
            // must settle before the terminal inherits the controller.
            for _ in 0..8 {
                connection.issue(Command::Submit {
                    input: Input::Slash {
                        name: "mode".into(),
                        args: String::new(),
                    },
                });
            }
            connection.visible.send(false).unwrap();
            state
                .wait_for(|s| !s.levels.session.read_only)
                .await
                .unwrap();
            assert_eq!(connection.frames.borrow().commands_processed, 8);
            connection.visible.send(true).unwrap();
            connection.wait_for(|f| f.levels.session.read_only).await;
            terminal.shutdown().await;
            connection.wait_for(|f| !f.levels.session.read_only).await;
            quit.send(true).unwrap();
            desktop.await.unwrap();
            server.await.unwrap().unwrap();
        },
    );
}

#[test]
fn onboarding_resumes_from_settings_and_skips_existing_installations() {
    isolated(
        "runtime::tests::onboarding_resumes_from_settings_and_skips_existing_installations",
        async {
            use preferences::Onboarding::*;
            let state = || preferences::load_desktop().1;
            assert_eq!(state().initial().await, Welcome);
            let path = config::AppConfig::default_user_config_path().unwrap();
            let provider = parse_provider_setup("name=deepseek api_key=fixture").unwrap();
            config::AppConfig::save_provider_at(&path, &provider)
                .await
                .unwrap();
            assert_eq!(state().initial().await, Workspace);
            preferences::save_language(crate::i18n::Locale::Ja)
                .await
                .unwrap();
            assert_eq!(state().initial().await, Done);
            preferences::save_onboarding(Model).await.unwrap();
            assert_eq!(state(), Model);
            assert_eq!(state().initial().await, Workspace);
            preferences::save_onboarding(Workspace).await.unwrap();
            std::fs::remove_file(path).unwrap();
            assert_eq!(state().initial().await, Model);
            preferences::save_onboarding(Done).await.unwrap();
            assert_eq!(state().initial().await, Done);
            assert_eq!(preferences::load().0, crate::i18n::Locale::Ja);
        },
    );
}
