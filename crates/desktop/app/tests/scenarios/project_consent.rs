use super::{Scenario, Section, TestAppContext, common, isolated, isolated_untrusted};
use crate::{desktop::sessions::Target, ui::input::inline::Item};
use anyhow::Result;
use gpui::{px, size};
use oven_app::{
    AgentEvent, AppPhase, ApprovalDecision, Command, Input, PermissionProfile, ToolCallId,
    ToolEvent, ToolView, TurnId, UserRequestId, UserResponse,
    trust::{Environment, Project, decision},
};
use std::{env, fs};

async fn fresh_project(test: &str) -> Result<()> {
    let home = common::test_home(".settings-test")?;
    let root = home.path().join("工作区 review");
    fs::create_dir(&root)?;
    let mut command = common::window(test, home.path(), &root)?;
    common::launch(&mut command, home.path(), false).await
}

fn review(run: &mut Scenario) -> Result<()> {
    run.wait("review before opening", |d, w, _| {
        d.project_review.as_ref()?;
        assert!(d.focus.is_focused(w));
        Some(())
    })?;
    run.app.update(|w, cx| w.simulate_next_frame(cx));
    assert!(run.app.debug_bounds("project-path").is_some());
    Ok(())
}

#[gpui::test]
fn recent_project_revalidates_access_without_losing_the_composer(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::project, |run| {
        let root = env::current_dir()?.canonicalize()?;
        let (id, field, tx) = run.step("draft and image", |d, _, cx| {
            let session = d.active_session()?;
            let field = session.composer.draft.clone();
            field.update(cx, |f, cx| {
                f.set("我的草稿".into(), cx);
                let image = oven_app::images::from_bytes(include_bytes!("button.png")).unwrap();
                f.insert_item(Item::Image(image), cx);
            });
            let tx = session.tx.downgrade();
            d.switch_workspace(root.clone(), cx);
            Some((d.active?, field, tx))
        })?;
        run.step("unchanged ticket keeps its connection", |d, _, _| {
            assert_eq!(d.active, Some(id));
            assert!(tx.upgrade().unwrap().same_channel(&d.sessions[&id].tx));
            Some(())
        })?;
        Project::open(&root)?.remember(Environment::ReadOnly)?;
        run.step("reopen the same folder", |d, _, cx| {
            d.switch_workspace(root.clone(), cx);
            Some(())
        })?;
        run.step("use the new decision in place", |d, _, cx| {
            assert_eq!(d.active, Some(id));
            assert_eq!(d.sessions.len(), 1);
            let s = &d.sessions[&id];
            assert_eq!(
                s.frame.levels.permissions.settings.profile,
                PermissionProfile::ReadOnly
            );
            assert!(tx.upgrade().is_none());
            assert_eq!(s.composer.draft, field);
            assert_eq!(field.read(cx).text, "我的草稿\u{fffc}");
            assert_eq!(field.read(cx).images().count(), 1);
            Some(())
        })?;
        Project::open(&root)?.forget()?;
        run.step("request a new session", |d, _, cx| {
            d.open(root.clone(), None, cx);
            Some(())
        })?;
        run.wait("revoked draft needs consent", |d, _, cx| {
            assert!(d.project_review.is_some());
            assert_eq!(d.sessions[&id].composer.draft.read(cx).images().count(), 1);
            Some(())
        })?;
        run.click_setting("project-sandbox");
        run.step("reopen the existing blank draft", |d, _, _| {
            assert_eq!(d.active, Some(id));
            assert_eq!(d.sessions.len(), 1);
            let s = &d.sessions[&id];
            assert_eq!(s.composer.draft, field);
            assert_eq!(s.access.environment(&root).unwrap(), Environment::Sandbox);
            Some(())
        })
    });
}

#[gpui::test]
fn saved_and_live_targets_cannot_reuse_a_revoked_ticket(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::project, |run| {
        let root = env::current_dir()?.canonicalize()?;
        let saved = Target::Saved(root.clone(), "upgrade-fixture".into());
        run.step("open saved conversation", |d, _, cx| {
            d.select_session(saved.clone(), cx);
            Some(())
        })?;
        let id = run.step("draft reply", |d, _, cx| {
            let s = d.active_session()?;
            assert_eq!(s.saved_id(), Some("upgrade-fixture"));
            s.composer
                .draft
                .update(cx, |f, cx| f.set("reply".into(), cx));
            d.active
        })?;
        for target in [saved, Target::Live(id)] {
            let project = Project::open(&root)?;
            project.forget()?;
            project.remember(Environment::Sandbox)?;
            run.step("select the stale chat", |d, _, cx| {
                d.select_session(target.clone(), cx);
                Some(())
            })?;
            run.step("same saved ID with a fresh ticket", |d, _, cx| {
                assert_eq!(d.active, Some(id));
                let s = &d.sessions[&id];
                assert_eq!(s.access.environment(&root).unwrap(), Environment::Sandbox);
                assert_eq!(s.saved_id(), Some("upgrade-fixture"));
                assert_eq!(s.composer.draft.read(cx).text, "reply");
                assert_eq!(
                    d.sessions
                        .values()
                        .filter(|s| s.saved_id() == Some("upgrade-fixture"))
                        .count(),
                    1
                );
                Some(())
            })?;
        }
        Ok(())
    });
}

#[gpui::test]
fn revoked_controller_can_stop_an_old_turn_but_cannot_approve_it(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::project, |run| {
        let root = env::current_dir()?.canonicalize()?;
        let other = root.with_file_name("other");
        fs::create_dir(&other)?;
        Project::open(&other)?.remember(Environment::Sandbox)?;
        let turn_id = TurnId::next();
        let request_id = UserRequestId::next();
        let (wire, mut sent) = tokio::sync::mpsc::unbounded_channel();
        let (id, _connection) = run.step("leave an approval open", |d, _, cx| {
            let id = d.active?;
            let s = d.sessions.get_mut(&id)?;
            let connection = std::mem::replace(&mut s.tx, wire.clone());
            let mut frame = s.frame.clone();
            frame.levels.phase = AppPhase::Awaiting { turn_id };
            frame.pending =
                crate::model::Prompt::from_event(AgentEvent::Tool(ToolEvent::ApprovalRequested {
                    spec: None,
                    request_id,
                    call_id: ToolCallId::next(),
                    name: "edit".into(),
                    view: ToolView::named("edit"),
                }));
            d.apply_frame(id, frame, cx);
            d.switch_workspace(other.clone(), cx);
            Some((id, connection))
        })?;
        run.step("another workspace is active", |d, _, _| {
            assert_ne!(d.active, Some(id));
            Some(())
        })?;
        Project::open(&root)?.forget()?;
        run.step("return to the old controller", |d, _, cx| {
            d.select_session(Target::Live(id), cx);
            Some(())
        })?;
        run.step(
            "work is still attached but approval is unavailable",
            |d, _, _| {
                assert_eq!(d.active, Some(id));
                assert!(d.project_review.is_none());
                let s = &d.sessions[&id];
                assert_eq!(s.frame.pending.as_ref().unwrap().id, request_id);
                assert!(s.pending().is_none());
                Some(())
            },
        )?;
        assert!(run.app.debug_bounds("project-access-changed").is_some());
        run.app.simulate_keystrokes("enter");
        run.step("block stale actions and stop exactly once", |d, _, _| {
            let s = d.sessions.get_mut(&id)?;
            assert!(!s.command(Command::Respond {
                request_id,
                response: UserResponse::Approval(ApprovalDecision::Approved),
            }));
            assert!(!s.command(Command::Submit {
                input: Input::Chat("new".into())
            }));
            assert!(sent.try_recv().is_err());
            s.cancel();
            s.cancel();
            assert_eq!(sent.try_recv().unwrap(), Command::Cancel { turn_id });
            assert!(sent.try_recv().is_err());
            Some(())
        })
    });
}

#[gpui::test]
fn stale_confirmation_cannot_overwrite_a_newer_read_only_choice(cx: &mut TestAppContext) {
    isolated_untrusted(cx, module_path!(), fresh_project, |run| {
        let root = env::current_dir()?.canonicalize()?;
        review(run)?;
        run.click_setting("project-native");
        assert_eq!(decision(&root)?, None);
        run.app.simulate_keystrokes("enter");
        run.wait("default action cancels without a session", |d, _, cx| {
            assert!(d.sessions.is_empty());
            assert!(d.project_review.is_none());
            d.switch_workspace(root.clone(), cx);
            Some(())
        })?;
        assert_eq!(decision(&root)?, None);
        review(run)?;
        run.click_setting("project-native");
        Project::open(&root)?.remember(Environment::ReadOnly)?;
        run.click_setting("project-confirm-native");
        review(run)?;
        assert!(run.app.debug_bounds("project-native").is_none());
        assert!(run.app.debug_bounds("project-sandbox").is_none());
        assert_eq!(decision(&root)?, Some(Environment::ReadOnly));
        run.click_setting("project-read-only");
        run.step("read-only access requires an explicit click", |d, _, _| {
            let s = d.active_session()?;
            assert_eq!(s.root, root);
            assert_eq!(
                s.frame.levels.permissions.settings.profile,
                PermissionProfile::ReadOnly
            );
            Some(())
        })
    });
}

#[gpui::test]
fn switching_projects_and_forgetting_a_choice_keep_the_active_draft(cx: &mut TestAppContext) {
    isolated_untrusted(cx, module_path!(), fresh_project, |run| {
        let root = env::current_dir()?.canonicalize()?;
        let sibling = root.with_file_name("工作区 review 2");
        fs::create_dir(&sibling)?;
        review(run)?;
        run.click_setting("project-sandbox");
        let id = run.step("first workspace", |d, _, cx| {
            let id = d.active?;
            let s = &d.sessions[&id];
            s.composer
                .draft
                .update(cx, |f, cx| f.set("留给 A".into(), cx));
            d.switch_workspace(sibling.clone(), cx);
            Some(id)
        })?;
        review(run)?;
        run.app.simulate_keystrokes("b escape");
        run.step("cancel returns to the previous draft", |d, _, cx| {
            assert_eq!(d.active, Some(id));
            assert_eq!(d.sessions[&id].composer.draft.read(cx).text, "留给 A");
            assert!(d.project_review.is_none());
            Some(())
        })?;
        assert_eq!(decision(&sibling)?, None);
        assert_eq!(decision(&root)?, Some(Environment::Sandbox));
        run.app.simulate_resize(size(px(1100.), px(1200.)));
        run.app.simulate_keystrokes("secondary-,");
        run.step("open environment settings", |d, _, cx| {
            assert!(d.in_settings());
            d.show_section(Section::Config, cx);
            Some(())
        })?;
        run.step("settings loaded", |d, _, _| {
            (!d.preferences.busy && d.preferences.config.is_some()).then_some(())
        })?;
        run.click_setting("edit-project-environment");
        review(run)?;
        run.click_setting("project-forget");
        run.step(
            "forget invalidates reconnect without erasing text",
            |d, _, cx| {
                assert_eq!(d.active, Some(id));
                assert!(d.project_review.is_none());
                let s = &d.sessions[&id];
                assert!(s.access.environment(&root).is_err());
                assert_eq!(s.composer.draft.read(cx).text, "留给 A");
                assert!(s.frame.history.blocks.is_empty());
                Some(())
            },
        )?;
        assert_eq!(decision(&root)?, None);
        Ok(())
    });
}
