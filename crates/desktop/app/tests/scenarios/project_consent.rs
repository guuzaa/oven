use super::{Scenario, Section, TestAppContext, common, isolated_untrusted};
use anyhow::Result;
use gpui::{px, size};
use oven_app::{
    PermissionProfile,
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
