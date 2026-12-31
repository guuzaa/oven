use super::{TestAppContext, common, isolated};
use anyhow::Result;
use oven_app::PermissionProfile::{FullAccess, Workspace};
use std::fs;

async fn project(test: &str) -> Result<()> {
    let home = common::test_home(".settings-test")?;
    let root = home.path().join("权限 approval");
    fs::create_dir(&root)?;
    fs::create_dir(home.path().join(".oven"))?;
    fs::write(
        home.path().join(".oven/config.toml"),
        "[permissions]\nallow_full_access=true\nallow_host_exception=true\n",
    )?;
    let mut cmd = common::window(test, home.path(), &root)?;
    common::launch(&mut cmd, home.path(), false).await
}

#[gpui::test]
fn full_access_receipt_controls_the_real_idle_session(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), project, |run| {
        run.session("idle controller", |s, _, cx| {
            if !s.idle() {
                return None;
            }
            let p = &s.frame.levels.permissions;
            assert!(p.full_access_allowed);
            assert_eq!(p.settings.profile, Workspace);
            s.set_draft("unsent", cx);
            Some(())
        })?;
        for selector in ["mode", "permission-access", "permission-full"] {
            run.click(selector);
        }
        let challenge = run.session("fresh challenge", |s, _, _| {
            let p = &s.frame.levels.permissions;
            assert_eq!(p.settings.profile, Workspace);
            s.idle().then_some(p.full_access_challenge.clone()?)
        })?;
        run.click("permission-confirm-full");
        run.session("full access receipt", |s, _, _| {
            let p = &s.frame.levels.permissions;
            if !s.idle() || p.settings.profile != FullAccess {
                return None;
            }
            let tip = s.notice()?;
            assert!(
                tip.lines().count() <= 2,
                "long policy report replaced the success receipt"
            );
            assert!(!tip.contains(&challenge));
            Some(())
        })?;
        run.app.update(|w, cx| w.simulate_next_frame(cx));
        assert!(run.app.debug_bounds("permission-tip").is_some());
        run.click("permission-receipt-revoke");
        run.session("revocation acknowledged", |s, _, cx| {
            if !s.idle() || s.frame.levels.permissions.settings.profile != Workspace {
                return None;
            }
            assert!(s.frame.levels.permissions.full_access_challenge.is_none());
            assert_eq!(s.draft(cx).text, "unsent");
            assert!(s.frame.history.blocks.is_empty());
            assert!(s.error().is_none());
            Some(())
        })?;
        run.app.update(|w, cx| w.simulate_next_frame(cx));
        assert!(run.app.debug_bounds("permission-receipt-revoke").is_none());
        run.session("explicit policy query", |session, _, _| {
            assert!(session.slash("permissions", String::new()));
            Some(())
        })?;
        run.session("full policy report", |s, _, _| {
            if !s.idle() || s.notice()?.lines().count() <= 2 {
                return None;
            }
            assert_eq!(s.frame.levels.permissions.settings.profile, Workspace);
            Some(())
        })?;
        run.app.update(|w, cx| w.simulate_next_frame(cx));
        assert!(run.app.debug_bounds("permission-report").is_some());
        Ok(())
    });
}
