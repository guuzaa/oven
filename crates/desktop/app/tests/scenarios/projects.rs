use super::*;
use crate::desktop::menu::Subject;
use oven_client::schedule::{Operation, Task, Timing};

pub(super) fn start_scheduler(
    run: &mut Scenario,
) -> anyhow::Result<std::sync::Arc<crate::runtime::Workers>> {
    let workers = run.step("start scheduler", |d, _, _| Some(d.workers.clone()))?;
    workers.rt.spawn(oven_server::serve());
    run.wait("scheduler started", |_, _, _| {
        oven_client::wire::directory()
            .ok()?
            .join("pid")
            .exists()
            .then_some(())
    })?;
    workers.rt.block_on(async {
        oven_client::DesktopConnection::connect()
            .await?
            .register()
            .await
    })?;
    Ok(workers)
}

fn wait_for_delete_prompt(run: &mut Scenario) -> anyhow::Result<()> {
    while !run.app.has_pending_prompt() {
        run.step("workspace schedule check", |_, _, _| Some(()))?;
        std::thread::yield_now();
    }
    Ok(())
}

#[gpui::test]
fn restart_restores_window_and_selected_session_independently_of_tui(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::restart, |run| {
        let size = gpui::size(px(920.), px(650.));
        let root = std::env::current_dir()?.canonicalize()?;
        let sessions = fixture_home(".settings-test")?.join(".oven/sessions");
        if !restarted() {
            std::fs::copy(
                sessions.join("upgrade-fixture.jsonl"),
                sessions.join("newer.jsonl"),
            )?;
            // Startup may already have migrated cwd_latest.json to SQLite.
            oven_store::sessions::record(&sessions, &root.to_string_lossy(), "newer")?;
            run.step("select older chat", |d, _, cx| {
                d.open(root.clone(), Some("upgrade-fixture".into()), cx);
                Some(())
            })?;
            run.app.simulate_resize(size);
        }
        let modified = sessions
            .join("upgrade-fixture.jsonl")
            .metadata()?
            .modified()?;
        run.step("selected chat and window size", |d, w, _| {
            let session = d.active_session()?;
            assert_eq!(session.root, root);
            assert_eq!(session.saved_id(), Some("upgrade-fixture"));
            assert_eq!(w.window_bounds().get_bounds().size, size);
            if restarted() {
                assert_eq!(session.modified, Some(modified));
            }
            Some(())
        })?;
        let latest = oven_store::sessions::latest(&sessions, &root.to_string_lossy())?;
        assert_eq!(latest.as_deref(), Some("newer"));
        if restarted() {
            run.window.update(&mut run.app, |d, _, cx| {
                d.activate_general(
                    crate::desktop::preferences::GeneralControl::RestoreWindow,
                    cx,
                );
            })?;
            run.app.update(|w, _| w.remove_window());
            let layout = std::fs::read_to_string(
                fixture_home(".settings-test")?.join(".oven/desktop-layout.toml"),
            )?;
            assert!(!layout.contains("last_session") && !layout.contains("last_project"));
            assert!(
                layout.contains("window_width = 920") && layout.contains("window_height = 650")
            );
        }
        Ok(())
    });
}

#[gpui::test]
fn read_only_project_retains_its_draft_when_deletion_is_refused(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::project, |run| {
        start_scheduler(run)?;
        let home = fixture_home(".settings-test")?;
        let writer = std::fs::File::create(home.join(".oven/sessions/upgrade-fixture.lock"))?;
        writer.try_lock()?;
        let root = std::env::current_dir()?.canonicalize()?;
        run.step("open locked session", |d, _, cx| {
            d.open(root.clone(), Some("upgrade-fixture".into()), cx);
            Some(())
        })?;
        let lang = run.step("local draft", |d, w, cx| {
            let c = &d.sessions[&d.active?];
            assert!(c.read_only());
            c.composer
                .draft
                .update(cx, |f, cx| f.set("unsent".into(), cx));
            d.confirm_workspace(root.clone(), w, cx);
            Some(d.lang)
        })?;
        wait_for_delete_prompt(run)?;
        run.app
            .simulate_prompt_answer(lang.get(Key::DeleteWorkspace));
        run.wait("busy rejection", |d, _, cx| {
            let error = d.error.as_ref()?;
            assert!(d.sidebar.contains(&root));
            assert!(
                d.sessions
                    .values()
                    .any(|c| c.composer.draft.read(cx).text == "unsent"),
                "lost draft after {error:?}"
            );
            Some(())
        })
    });
}

#[gpui::test]
fn hidden_writer_blocks_deletion_without_losing_active_session(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::project, |run| {
        let workers = start_scheduler(run)?;
        let sessions = fixture_home(".settings-test")?.join(".oven/sessions");
        std::fs::copy(
            sessions.join("upgrade-fixture.jsonl"),
            sessions.join("other.jsonl"),
        )?;
        let writer = std::fs::File::create(sessions.join("other.lock"))?;
        writer.try_lock()?;
        let root = std::env::current_dir()?.canonicalize()?;
        let task = Task {
            root: root.clone(),
            name: "active".into(),
            prompt: "active".into(),
            timing: Timing::Minutes(60),
        };
        workers
            .rt
            .block_on(oven_client::schedules(Operation::Save { id: None, task }))?;
        run.step("open writable chat", |d, _, cx| {
            d.open(root.clone(), Some("upgrade-fixture".into()), cx);
            Some(())
        })?;
        let (id, lang) = run.step("edit draft and delete project", |d, w, cx| {
            let id = d.active?;
            let session = d.sessions.get_mut(&id)?;
            assert!(!session.read_only());
            session
                .composer
                .draft
                .update(cx, |f, cx| f.set("unsent".into(), cx));
            session.composer.draft.update(cx, |f, cx| {
                f.insert_item(
                    crate::ui::input::inline::Item::Image(
                        oven_app::images::from_bytes(include_bytes!("button.png")).unwrap(),
                    ),
                    cx,
                )
            });
            d.confirm_workspace(root.clone(), w, cx);
            Some((id, d.lang))
        })?;
        wait_for_delete_prompt(run)?;
        run.app
            .simulate_prompt_answer(lang.get(Key::DeleteWorkspace));
        run.wait("reconnect after writer conflict", |d, _, cx| {
            d.error.as_ref()?;
            let session = d.sessions.get(&id)?;
            if session.tx.is_closed() {
                return None;
            }
            assert_eq!(d.active, Some(id));
            assert_eq!(session.composer.draft.read(cx).text, "unsent\u{fffc}");
            assert_eq!(session.composer.draft.read(cx).images().count(), 1);
            assert!(session.idle() && !session.read_only());
            Some(())
        })?;
        assert!(
            workers
                .rt
                .block_on(oven_client::schedules(Operation::List))?[0]
                .next
                .is_some()
        );
        Ok(())
    });
}

#[gpui::test]
fn replacing_a_schedule_during_delete_confirmation_preserves_project_and_draft(
    cx: &mut TestAppContext,
) {
    isolated(cx, module_path!(), common::project, |run| {
        let workers = start_scheduler(run)?;
        let root = std::env::current_dir()?.canonicalize()?;
        let schedules = |op| workers.rt.block_on(oven_client::schedules(op));
        let create = |name: &str| Operation::Save {
            id: None,
            task: Task {
                root: root.clone(),
                name: name.into(),
                prompt: name.into(),
                timing: Timing::Minutes(60),
            },
        };
        let original = schedules(create("original"))?[0].id.clone();
        run.step("open saved session", |d, _, cx| {
            d.open(root.clone(), Some("upgrade-fixture".into()), cx);
            Some(())
        })?;
        let (id, lang) = run.step("request workspace deletion", |d, w, cx| {
            let id = d.active?;
            d.sessions[&id]
                .composer
                .draft
                .update(cx, |f, cx| f.set("keep me".into(), cx));
            d.confirm_workspace(root.clone(), w, cx);
            Some((id, d.lang))
        })?;
        wait_for_delete_prompt(run)?;
        // The number shown in the prompt is unchanged, but the task is different.
        let (_, detail) = run.app.pending_prompt().unwrap();
        assert!(detail.contains(&lang.get(Key::PauseWorkspaceTasks).replace("{n}", "1")));
        schedules(Operation::Delete(original.clone()))?;
        let replacement = schedules(create("replacement"))?[0].id.clone();
        assert_ne!(original, replacement);
        run.app
            .simulate_prompt_answer(lang.get(Key::DeleteWorkspace));
        run.wait("restore session after stale confirmation", |d, _, cx| {
            let error = d.error.as_ref()?;
            assert!(
                error
                    .details()
                    .is_some_and(|details| details.contains("Scheduled tasks changed")),
                "{error:?}"
            );
            let session = d.sessions.get(&id)?;
            if session.tx.is_closed() {
                return None;
            }
            assert!(d.deleting.is_none() && d.sidebar.contains(&root));
            assert_eq!(d.active, Some(id));
            assert_eq!(session.saved_id(), Some("upgrade-fixture"));
            assert_eq!(session.composer.draft.read(cx).text, "keep me");
            assert!(!session.read_only());
            Some(())
        })?;
        let tasks = schedules(Operation::List)?;
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].id, replacement);
        assert!(tasks[0].next.is_some());
        Ok(())
    });
}

#[gpui::test]
fn remove_an_old_project_without_deleting_source_files(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::remove_project, remove);
}

fn open_archive(run: &mut Scenario) -> anyhow::Result<(LocalSessionId, std::path::PathBuf)> {
    let home = fixture_home(".settings-test")?.canonicalize()?;
    let archive = home.join("旧项目").canonicalize()?;
    anyhow::ensure!(
        archive.parent() == Some(home.as_path()),
        "unexpected project location"
    );
    let original = run.step(
        "Given a current project and an old project with saved chats",
        |d, _, cx| {
            assert_eq!(d.git_branch.as_deref()?, "current");
            let id = d.active?;
            d.open(archive.clone(), Some("archived".into()), cx);
            Some(id)
        },
    )?;
    run.step("show archived branch", |d, _, _| {
        assert_eq!(d.git_branch.as_deref()?, "archived");
        Some(())
    })?;
    Ok((original, archive))
}

#[gpui::test]
fn deleting_the_last_session_starts_a_new_session_in_the_same_project(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::remove_session, |run| {
        let (_, archive) = open_archive(run)?;
        let label = run.step("delete active conversation", |d, w, cx| {
            let group = d.groups(cx).iter().find(|g| g.root == archive)?;
            let item = group
                .sessions
                .iter()
                .find(|i| i.target == crate::desktop::sessions::Target::Live(d.active.unwrap()))?
                .clone();
            d.confirm_delete(item, w, cx);
            Some(d.lang.get(Key::DeleteSession))
        })?;
        run.app.simulate_prompt_answer(label);
        run.step(
            "show a new conversation in the same repository",
            |d, _, _| {
                let session = &d.sessions[&d.active?];
                assert_eq!(session.root, archive);
                assert!(session.is_new_session());
                assert!(d.sidebar.contains(&archive));
                assert_eq!(d.git_branch.as_deref()?, "archived");
                Some(())
            },
        )
    });
}

fn remove(run: &mut Scenario) -> anyhow::Result<()> {
    let (original, archive) = open_archive(run)?;
    let workers = start_scheduler(run)?;
    let task = Task {
        root: archive.clone(),
        name: "report".into(),
        prompt: "report".into(),
        timing: Timing::Minutes(60),
    };
    workers
        .rt
        .block_on(oven_client::schedules(Operation::Save { id: None, task }))?;
    for confirm in [false, true] {
        let action = if confirm {
            "When confirming Delete Project"
        } else {
            "When cancelling Delete Project"
        };
        let lang =
            run.step(action, |d, w, cx| {
                assert_eq!(d.sessions[&d.active?].root, archive);
                assert!(d.sidebar.contains(&archive));
                assert!(d.groups(cx).iter().flat_map(|g| &g.sessions).all(|item| {
                    item.target != crate::desktop::sessions::Target::Live(original)
                }));
                d.show_menu(
                    gpui::point(px(80.), px(100.)),
                    Subject::Workspace(archive.clone()),
                );
                d.menu_key(&key("up"), w, cx);
                assert_eq!(d.menu.as_ref()?.selected, Some(Key::DeleteWorkspace));
                d.menu_key(&key("enter"), w, cx);
                Some(d.lang)
            })?;
        wait_for_delete_prompt(run)?;
        assert_eq!(
            run.app.pending_prompt(),
            Some((
                lang.get(Key::ConfirmWorkspace).into(),
                format!(
                    "{}\n{}\n{}",
                    oven_host::display_path(&archive),
                    lang.get(Key::WorkspaceDeleteDetail),
                    lang.get(Key::PauseWorkspaceTasks).replace("{n}", "1")
                )
            ))
        );
        run.app.simulate_prompt_answer(lang.get(if confirm {
            Key::DeleteWorkspace
        } else {
            Key::CancelDelete
        }));
        if !confirm {
            assert!(
                workers
                    .rt
                    .block_on(oven_client::schedules(Operation::List))?[0]
                    .next
                    .is_some()
            );
            run.step(
                "Then the old project and its saved conversation are still available",
                |d, _, _| {
                    assert!(d.deleting.is_none());
                    assert_eq!(d.sessions[&d.active?].root, archive);
                    let session = &d.sessions[&d.active?];
                    assert_eq!(session.frame.levels.session.id.as_deref(), Some("archived"));
                    assert_eq!(session.frame.history.blocks.last()?.body, "保留的回答");
                    Some(())
                },
            )?;
        }
    }
    run.step(
        "Then the previous project is active and the old project is gone",
        |d, _, _| {
            if d.sidebar.contains(&archive) {
                return None;
            }
            assert_eq!(d.active, Some(original));
            assert_eq!(d.git_branch.as_deref()?, "current");
            assert!(d.sessions.values().all(|c| c.root != archive));
            Some(())
        },
    )?;
    let tasks = workers
        .rt
        .block_on(oven_client::schedules(Operation::List))?;
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].next, None);
    Ok(())
}

#[gpui::test]
fn invalid_project_fails_to_open(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::invalid_project, |run| {
        // Given a project with malformed TOML, when startup finishes, then no chat opens.
        run.wait("Then opening the invalid project fails", |d, _, _| {
            assert!(d.error.is_some());
            assert!(d.active.is_none());
            Some(())
        })
    });
}

async fn restart_draft_profiles(test: &str) -> anyhow::Result<()> {
    const ROUNDS: usize = if cfg!(any(windows, target_os = "linux")) {
        20
    } else {
        1
    };
    let mut failed = Vec::new();
    for round in 1..=ROUNDS {
        eprintln!("draft restart round {round}/{ROUNDS}");
        if common::restart(test).await.is_err() {
            failed.push(round);
        }
    }
    anyhow::ensure!(failed.is_empty(), "failed draft restart rounds: {failed:?}");
    Ok(())
}

#[gpui::test]
fn unsent_workspace_and_side_drafts_recover_after_restart(cx: &mut TestAppContext) {
    use crate::{desktop::session::links::message_key, ui::input::inline::Item};
    use std::sync::Arc;
    isolated(cx, module_path!(), restart_draft_profiles, |run| {
        let root = std::env::current_dir()?.canonicalize()?;
        if !restarted() {
            run.step("edit fresh workspace", |d, _, cx| {
                d.active_session()?
                    .composer
                    .draft
                    .update(cx, |f, cx| f.set("workspace".into(), cx));
                Some(())
            })?;
        }
        run.step("open saved parent", |d, _, cx| {
            d.open(root.clone(), Some("upgrade-fixture".into()), cx);
            Some(())
        })?;
        run.step(
            "recover parent and open unsent side question",
            |d, _, cx| {
                let c = d.active_session()?;
                assert!(!c.chat.unavailable(), "parent link snapshot unavailable");
                if !c.chat.ready() {
                    return None;
                }
                let blocks = &c.frame.history.blocks;
                let index = blocks
                    .iter()
                    .position(|b| b.body.contains("保留的回答"))
                    .unwrap();
                let anchor = Arc::new(oven_store::chat::Anchor {
                    session: "upgrade-fixture".into(),
                    message: message_key(blocks, index).unwrap(),
                    start: 0,
                    text: "保留的回答".into(),
                });
                if restarted() {
                    assert_eq!(c.composer.draft.read(cx).text, "parent");
                    assert!(!c.draft_unsaved(cx));
                    assert_eq!(c.reading.recovered_sides[0].anchor.as_ref(), Some(&anchor));
                } else {
                    c.composer
                        .draft
                        .update(cx, |f, cx| f.set("parent".into(), cx));
                }
                d.open_side_chat(None, anchor, gpui::point(px(400.), px(400.)), cx);
                Some(())
            },
        )?;
        run.step("side draft with image and file",|d,_,cx| {
            let c=&d.sessions[&d.side_id()?];
            if restarted() {
                let f=c.composer.draft.read(cx);
                assert_eq!(f.text,"侧问\u{fffc}\u{fffc}");
                assert!(matches!(&f.items[0].item,Item::File {path,bytes:Some(17)} if path.to_str()==Some("文档.md")));
                let image = oven_app::images::from_bytes(include_bytes!("button.png")).unwrap();
                assert_eq!(f.images().next().unwrap().read().unwrap(),image.read().unwrap());
                assert!(!c.draft_unsaved(cx));
                c.composer.draft.update(cx,|f,cx| f.set(String::new(),cx));
            } else {
                c.composer.draft.update(cx,|f,cx| {
                    f.set("侧问".into(),cx);
                    f.insert_item(Item::File{path:"文档.md".into(),bytes:Some(17)},cx);
                    f.insert_item(Item::Image(oven_app::images::from_bytes(include_bytes!("button.png")).unwrap()),cx);
                });
            }
            d.close_side(cx);
            Some(())
        })?;
        run.step("writes acknowledged", |d, _, cx| {
            d.unsaved_changes(cx).is_empty().then_some(())
        })?;
        if restarted() {
            run.step("reopen fresh workspace", |d, _, cx| {
                d.open(root.clone(), None, cx);
                Some(())
            })?;
            run.step("original workspace draft", |d, _, cx| {
                assert_eq!(
                    d.active_session()?.composer.draft.read(cx).text,
                    "workspace"
                );
                Some(())
            })?;
            let key = oven_store::drafts::Key {
                root,
                session: Some("upgrade-fixture".into()),
                origin: None,
            };
            assert!(
                key.load(&fixture_home(".settings-test")?.join(".oven"))?
                    .sides
                    .is_empty()
            );
        }
        Ok(())
    });
}
