use super::*;
use crate::desktop::menu::Subject;

#[gpui::test]
fn remove_an_old_project_without_deleting_source_files(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::remove_project, remove);
}

fn remove(run: &mut Scenario) -> anyhow::Result<()> {
    let home = fixture_home(".settings-test")?.canonicalize()?;
    let archive = home.join("旧项目").canonicalize()?;
    anyhow::ensure!(
        archive.parent() == Some(home.as_path()),
        "unexpected project location"
    );
    let original = run.step(
        "Given a current project and an old project with saved chats",
        |d, _, cx| {
            let id = d.active?;
            d.open(archive.clone(), Some("archived".into()), cx);
            Some(id)
        },
    )?;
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
                archive.display().to_string()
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
