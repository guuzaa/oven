use super::*;
use crate::desktop::menu::Subject;

#[gpui::test]
fn restart_restores_window_and_selected_chat_independently_of_tui(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::restart, |run| {
        let size = gpui::size(px(920.), px(650.));
        let root = std::env::current_dir()?.canonicalize()?;
        let sessions = fixture_home(".settings-test")?.join(".oven/sessions");
        if !restarted() {
            std::fs::copy(
                sessions.join("upgrade-fixture.jsonl"),
                sessions.join("newer.jsonl"),
            )?;
            std::fs::write(
                sessions.join("cwd_latest.json"),
                serde_json::to_vec(&serde_json::json!({(root.to_string_lossy()): "newer"}))?,
            )?;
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
            let chat = d.active_chat()?;
            assert_eq!(chat.root, root);
            assert_eq!(chat.saved_id(), Some("upgrade-fixture"));
            assert_eq!(w.window_bounds().get_bounds().size, size);
            if restarted() {
                assert_eq!(chat.modified, Some(modified));
            }
            Some(())
        })?;
        let index: serde_json::Value =
            serde_json::from_slice(&std::fs::read(sessions.join("cwd_latest.json"))?)?;
        assert_eq!(index[root.to_string_lossy().as_ref()], "newer");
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
            assert!(!layout.contains("last_session") && !layout.contains("window_width"));
        }
        Ok(())
    });
}

#[gpui::test]
fn read_only_project_retains_its_draft_when_deletion_is_refused(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::project, |run| {
        let home = fixture_home(".settings-test")?;
        let writer = std::fs::File::create(home.join(".oven/sessions/upgrade-fixture.lock"))?;
        writer.try_lock()?;
        let root = std::env::current_dir()?.canonicalize()?;
        run.step("open locked session", |d, _, cx| {
            d.open(root.clone(), Some("upgrade-fixture".into()), cx);
            Some(())
        })?;
        let lang = run.step("local draft", |d, w, cx| {
            let c = &d.chats[&d.active?];
            assert!(c.read_only());
            c.composer
                .draft
                .update(cx, |f, cx| f.set("unsent".into(), cx));
            d.confirm_project(root.clone(), w, cx);
            Some(d.lang)
        })?;
        run.app.simulate_prompt_answer(lang.get(Key::DeleteProject));
        run.wait("busy rejection", |d, _, cx| {
            let error = d.error.as_ref()?;
            assert!(d.sidebar.contains(&root));
            assert!(
                d.chats
                    .values()
                    .any(|c| c.composer.draft.read(cx).text == "unsent"),
                "lost draft after {error:?}"
            );
            Some(())
        })
    });
}

#[gpui::test]
fn hidden_writer_blocks_deletion_without_losing_active_chat(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::project, |run| {
        let sessions = fixture_home(".settings-test")?.join(".oven/sessions");
        std::fs::copy(
            sessions.join("upgrade-fixture.jsonl"),
            sessions.join("other.jsonl"),
        )?;
        let writer = std::fs::File::create(sessions.join("other.lock"))?;
        writer.try_lock()?;
        let root = std::env::current_dir()?.canonicalize()?;
        run.step("open writable chat", |d, _, cx| {
            d.open(root.clone(), Some("upgrade-fixture".into()), cx);
            Some(())
        })?;
        let (id, lang) = run.step("edit draft and delete project", |d, w, cx| {
            let id = d.active?;
            let chat = d.chats.get_mut(&id)?;
            assert!(!chat.read_only());
            chat.composer
                .draft
                .update(cx, |f, cx| f.set("unsent".into(), cx));
            chat.composer.draft.update(cx, |f, cx| {
                f.insert_item(
                    crate::ui::input::inline::Item::Image(
                        oven_app::images::from_bytes(include_bytes!("button.png")).unwrap(),
                    ),
                    cx,
                )
            });
            d.confirm_project(root.clone(), w, cx);
            Some((id, d.lang))
        })?;
        run.app.simulate_prompt_answer(lang.get(Key::DeleteProject));
        run.wait("reconnect after writer conflict", |d, _, cx| {
            d.error.as_ref()?;
            let chat = d.chats.get(&id)?;
            if chat.tx.is_closed() {
                return None;
            }
            assert_eq!(d.active, Some(id));
            assert_eq!(chat.composer.draft.read(cx).text, "unsent\u{fffc}");
            assert_eq!(chat.composer.draft.read(cx).images().count(), 1);
            assert!(chat.idle() && !chat.read_only());
            Some(())
        })
    });
}

#[gpui::test]
fn remove_an_old_project_without_deleting_source_files(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::remove_project, remove);
}

fn open_archive(run: &mut Scenario) -> anyhow::Result<(ChatId, std::path::PathBuf)> {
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
fn deleting_the_last_chat_starts_a_new_chat_in_the_same_project(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::remove_chat, |run| {
        let (_, archive) = open_archive(run)?;
        let label = run.step("delete active conversation", |d, w, cx| {
            let group = d.groups(cx).iter().find(|g| g.root == archive)?;
            let item = group
                .chats
                .iter()
                .find(|i| i.target == crate::desktop::sessions::Target::Live(d.active.unwrap()))?
                .clone();
            d.confirm_delete(item, w, cx);
            Some(d.lang.get(Key::DeleteChat))
        })?;
        run.app.simulate_prompt_answer(label);
        run.step(
            "show a new conversation in the same repository",
            |d, _, _| {
                let chat = &d.chats[&d.active?];
                assert_eq!(chat.root, archive);
                assert!(chat.is_new_conversation());
                assert!(d.sidebar.contains(&archive));
                assert_eq!(d.git_branch.as_deref()?, "archived");
                Some(())
            },
        )
    });
}

fn remove(run: &mut Scenario) -> anyhow::Result<()> {
    let (original, archive) = open_archive(run)?;
    for confirm in [false, true] {
        let action = if confirm {
            "When confirming Delete Project"
        } else {
            "When cancelling Delete Project"
        };
        let lang =
            run.step(action, |d, w, cx| {
                assert_eq!(d.chats[&d.active?].root, archive);
                assert!(d.sidebar.contains(&archive));
                assert!(d.groups(cx).iter().flat_map(|g| &g.chats).all(|item| {
                    item.target != crate::desktop::sessions::Target::Live(original)
                }));
                d.show_menu(
                    gpui::point(px(80.), px(100.)),
                    Subject::Project(archive.clone()),
                );
                d.menu_key(&key("up"), w, cx);
                assert_eq!(d.menu.as_ref()?.selected, Some(Key::DeleteProject));
                d.menu_key(&key("enter"), w, cx);
                Some(d.lang)
            })?;
        assert_eq!(
            run.app.pending_prompt(),
            Some((
                lang.get(Key::ConfirmProject).into(),
                oven_host::display_path(&archive)
            ))
        );
        run.app.simulate_prompt_answer(lang.get(if confirm {
            Key::DeleteProject
        } else {
            Key::CancelDelete
        }));
        if !confirm {
            run.step(
                "Then the old project and its saved conversation are still available",
                |d, _, _| {
                    assert!(d.deleting.is_none());
                    assert_eq!(d.chats[&d.active?].root, archive);
                    let chat = &d.chats[&d.active?];
                    assert_eq!(chat.frame.levels.session.id.as_deref(), Some("archived"));
                    assert_eq!(chat.frame.history.rows.last()?.body, "保留的回答");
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
            assert!(d.chats.values().all(|c| c.root != archive));
            Some(())
        },
    )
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
