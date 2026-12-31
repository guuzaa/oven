use super::super::onboarding::Step;
use super::*;

#[gpui::test]
fn onboarding_verifies_before_saving_and_restores_project(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::onboarding, |run| {
        let home = fixture_home(".guide-test")?;
        let project = std::env::current_dir()?.canonicalize()?;
        if !restarted() {
            let port = std::env::var("OVEN_TEST_PORT")?;
            run.wait("new desktop without a project", |s, _, _| {
                assert!(s.active.is_none());
                assert!(s.guide.as_ref().unwrap().step == Step::Welcome);
                Some(())
            })?;
            let previous = run.window.update(&mut run.app, |s, _, _| s.lang.code())?;
            run.app.simulate_keystrokes("shift-tab enter down enter");
            let language = run.window.update(&mut run.app, |s, _, _| s.lang.code())?;
            assert_ne!(language, previous);
            std::fs::write(home.join(".chosen-language"), language)?;
            run.app.simulate_keystrokes("enter up enter");
            run.wait("submit custom provider", |s, w, cx| {
                let g = s.guide.as_ref().unwrap();
                assert!(g.step == Step::Setup && g.form.preset.is_none());
                for (field, text) in [
                    (&g.form.provider, "fixture".to_owned()),
                    (&g.form.key, "rejected".to_owned()),
                    (&g.form.model, "first".to_owned()),
                    (&g.form.endpoint, format!("http://127.0.0.1:{port}/v1")),
                ] {
                    field.update(cx, |f, cx| f.set(text, cx));
                }
                s.key(&key("enter"), w, cx);
                Some(())
            })?;
            run.wait("rejected key retained for correction", |s, w, cx| {
                let g = s.guide.as_ref().unwrap();
                if g.form.configuring {
                    return None;
                }
                assert_eq!(g.issue, Some(Key::CredentialRejected));
                assert!(!home.join(".oven/config.toml").exists());
                assert_eq!(g.form.key.read(cx).text, "rejected");
                g.form.key.update(cx, |f, cx| f.set("corrected".into(), cx));
                s.key(&key("enter"), w, cx);
                Some(())
            })?;
            let invalid = home.join("invalid");
            std::fs::create_dir(&invalid)?;
            std::fs::write(invalid.join(".oven.toml"), "[broken")?;
            run.wait("verified key saved before opening folder", |s, _, cx| {
                let g = s.guide.as_ref().unwrap();
                if g.form.configuring {
                    return None;
                }
                assert_eq!(g.issue, None);
                assert!(s.choosing_workspace() && g.form.key.read(cx).text.is_empty());
                assert!(home.join(".oven/config.toml").is_file());
                s.guide_drop(std::slice::from_ref(&invalid), cx);
                Some(())
            })?;
            run.wait("review before loading the invalid config", |s, _, _| {
                s.project_review.as_ref().map(|_| ())
            })?;
            run.app.simulate_keystrokes("tab enter");
            run.wait(
                "failed open keeps the project picker available",
                |s, _, cx| {
                    assert!(s.choosing_workspace() && s.active.is_none());
                    assert!(s.error.as_ref().is_some_and(|error| error.retry.is_some()));
                    s.guide_drop(std::slice::from_ref(&project), cx);
                    Some(())
                },
            )?;
        }
        let language = std::fs::read_to_string(home.join(".chosen-language"))?;
        run.step(
            "project restores directly to configured chat",
            |s, w, cx| {
                let c = s.active_session().unwrap();
                assert!(s.guide.is_none());
                assert_eq!(s.lang.code(), language);
                assert_eq!(c.root, project);
                assert_eq!(c.panel(), Panel::Session);
                assert!(!c.frame.levels.provider.needs_setup());
                assert!(c.composer.draft.read(cx).focus.is_focused(w));
                Some(())
            },
        )
    });
}
