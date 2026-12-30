use super::{AgentMode, Key, Section, TestAppContext, common, isolated, isolated_untrusted};
use crate::{desktop::Session, i18n::Caption, runtime::preferences::General};
use anyhow::Result;
use gpui::{px, size};
use oven_app::ptc::{self, Isolation};
use std::fs;

const CASE: &str = "OVEN_TEST_PTC_FILTER";

// GPUI activates focused buttons on release. simulate_keystrokes sends only
// the down event, so deliver a matching platform release to the same window.
fn activate(run: &mut super::Scenario, key: &'static str) {
    run.app.simulate_keystrokes(key);
    run.app.update(|w, cx| {
        w.dispatch_event(
            gpui::PlatformInput::KeyUp(gpui::KeyUpEvent {
                keystroke: super::key(key).keystroke,
            }),
            cx,
        );
    });
    run.app.run_until_parked();
}

#[gpui::test]
fn keyboard_reaches_each_setting_and_reviews_compatibility_in_the_smallest_window(
    cx: &mut TestAppContext,
) {
    use oven_app::config::{SandboxPolicy, StartupProfile};
    isolated(cx, module_path!(), common::project, |run| {
        run.app.simulate_resize(crate::minimum_size());
        for lang in crate::desktop::Locale::ALL {
            run.step("open user settings", |d, _, cx| {
                d.switch_language(lang, cx);
                d.show_settings(cx);
                d.show_section(Section::Config, cx);
                Some(())
            })?;
            run.step("show the Windows preference", |d, _, _| {
                d.preferences.config.as_mut()?.preview_windows_ptc = true;
                Some(())
            })?;
            run.app.simulate_keystrokes("tab shift-tab");
            activate(run, "space");
            run.step("Tab can reach the folder review", |d, _, _| {
                assert!(d.project_review.is_some());
                Some(())
            })?;
            run.app.simulate_keystrokes("escape");
            run.app.simulate_keystrokes("shift-tab");
            run.step("last numeric edit", |d, w, cx| {
                assert!(
                    d.preferences.config.as_ref()?.fields[3]
                        .read(cx)
                        .focus
                        .is_focused(w)
                );
                Some(())
            })?;
            for id in [
                "default-read-only",
                "default-workspace",
                "default-on-request",
                "default-never",
                "default-sandbox",
                "default-host-off",
                "default-host-limited",
                "default-host-once",
                "default-full-access",
                "ptc-auto",
                "ptc-required",
                "ptc-compatibility",
            ] {
                run.app.simulate_keystrokes("tab");
                run.app.update(|w, cx| w.simulate_next_frame(cx));
                let area = run.app.debug_bounds("settings-body").unwrap();
                let control = run.app.debug_bounds(id).expect(id);
                assert!(
                    control.is_contained_within(&area),
                    "{lang:?} {id} {control:?} {area:?}"
                );
                match id {
                    "default-read-only" | "default-sandbox" => activate(run, "space"),
                    "ptc-compatibility" => activate(run, "enter"),
                    _ => {}
                }
            }
            let (_, warning) = run.app.pending_prompt().expect("keyboard confirmation");
            assert!(warning.contains("QuickJS"));
            run.app.simulate_prompt_answer(lang.get(Key::CancelDelete));
            run.step("review left other changes unsaved", |d, _, cx| {
                let p = d.preferences.config.as_ref()?.permissions;
                assert_eq!(p.profile, Some(StartupProfile::ReadOnly));
                assert_eq!(p.sandbox, Some(SandboxPolicy::On));
                d.close_settings(cx);
                Some(())
            })?;
            assert_eq!(ptc::configured()?, Isolation::Auto);
        }
        Ok(())
    });
}

#[gpui::test]
fn native_revoke_and_sandbox_defaults_preserve_the_users_ptc_choice(cx: &mut TestAppContext) {
    use oven_app::{
        PermissionProfile,
        config::SandboxPolicy,
        trust::{self, Environment},
    };
    isolated_untrusted(cx, module_path!(), common::project, |run| {
        let root = std::env::current_dir()?;
        run.wait("review the folder", |d, _, _| {
            d.project_review.as_ref().map(|_| ())
        })?;
        run.click_setting("project-native");
        run.click_setting("project-confirm-native");
        run.step("start with a trusted folder", |d, _, _| {
            let s = d.active_session()?;
            if !s.idle() {
                return None;
            }
            assert_eq!(
                s.frame.levels.permissions.settings.profile,
                PermissionProfile::Native
            );
            Some(())
        })?;
        assert_eq!(trust::decision(&root)?, Some(Environment::Native));
        assert_eq!(ptc::configured()?, Isolation::Auto);
        run.click_setting("mode");
        run.app.simulate_keystrokes("up enter");
        run.step("keyboard opens project review", |d, _, _| {
            assert_eq!(d.preferences.section, Some(Section::Config));
            d.project_review.as_ref().map(|_| ())
        })?;
        run.app.simulate_keystrokes("escape");
        run.app.simulate_resize(size(px(1100.), px(1700.)));
        run.step("user settings loaded", |d, _, _| {
            d.preferences.config.as_ref().map(|_| ())
        })?;
        run.click_setting("default-sandbox");
        run.click_setting("ptc-required");
        run.step("the project cap is still a draft", |d, _, cx| {
            if d.preferences.busy {
                return None;
            }
            let form = d.preferences.config.as_ref()?;
            assert_eq!(form.permissions.sandbox, Some(SandboxPolicy::On));
            assert!(form.dirty(cx));
            Some(())
        })?;
        assert_eq!(ptc::configured()?, Isolation::Required);
        assert_eq!(trust::decision(&root)?, Some(Environment::Native));
        run.click_setting("edit-project-environment");
        run.click_setting("project-forget");
        assert_eq!(trust::decision(&root)?, None);
        run.step("save the independent startup cap", |d, _, cx| {
            assert_eq!(
                d.preferences.project_status,
                Some((d.active?, Key::ProjectReopen))
            );
            d.config_task(true, cx);
            Some(())
        })?;
        run.step("cap saved", |d, _, _| {
            if d.preferences.busy {
                return None;
            }
            assert_eq!(d.preferences.status, Some(Key::ConfigSaved));
            Some(())
        })?;
        assert_eq!(ptc::configured()?, Isolation::Required);
        assert_eq!(trust::decision(&root)?, None);
        let policy = crate::runtime::settings::load().unwrap().permissions;
        assert_eq!(policy.sandbox, Some(SandboxPolicy::On));
        Ok(())
    });
}

#[gpui::test]
fn windows_compatibility_has_separate_confirmation_and_revocation(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::project, |run| {
        run.app.simulate_resize(size(px(1100.), px(1700.)));
        let (lang, modes, isolation) = run.step("open user settings", |d, _, cx| {
            let s = d.active_session()?;
            // The synthetic controller handoffs below need the initial
            // permission snapshot to have finished updating.
            if !s.idle() || !s.frame.levels.permissions.sandbox_probed {
                return None;
            }
            let state = (d.lang, s.frame.modes.clone(), s.frame.levels.ptc_isolation);
            d.show_settings(cx);
            d.show_section(Section::Config, cx);
            Some(state)
        })?;
        run.step("prepare an unrelated draft", |d, _, cx| {
            let form = d.preferences.config.as_mut()?;
            assert_eq!(form.ptc.as_ref()?.isolation(), Isolation::Auto);
            // Render the Windows controls in this isolated fixture. The actual
            // operating-system worker and advertised modes are never mocked.
            form.preview_windows_ptc = true;
            form.fields[0].update(cx, |field, cx| field.set("42".into(), cx));
            Some(())
        })?;
        run.click_setting("ptc-compatibility");
        let (_, detail) = run.app.pending_prompt().expect("compatibility warning");
        for required in ["QuickJS", "MXC", "JavaScript"] {
            assert!(detail.contains(required));
        }
        run.app.simulate_prompt_answer(lang.get(Key::CancelDelete));
        run.app.run_until_parked();
        assert_eq!(ptc::configured()?, Isolation::Auto);
        let transfer_and_return = |run: &mut super::Scenario| {
            run.step(
                "control changes and returns before confirming",
                |d, _, _| {
                    let session = d.active_session_mut()?;
                    session.frame.levels.permissions.controller_epoch += 2;
                    assert!(!session.read_only());
                    Some(())
                },
            )
        };
        run.click_setting("edit-project-environment");
        run.click_setting("project-native");
        transfer_and_return(run)?;
        run.click_setting("project-confirm-native");
        assert_eq!(
            oven_app::trust::decision(&std::env::current_dir()?)?,
            Some(oven_app::trust::Environment::Sandbox)
        );
        run.click_setting("ptc-compatibility");
        transfer_and_return(run)?;
        run.app.simulate_prompt_answer(lang.get(Key::PtcAllow));
        run.step(
            "old confirmation cannot follow a new controller",
            |d, _, _| (!d.preferences.busy).then_some(()),
        )?;
        assert_eq!(ptc::configured()?, Isolation::Auto);
        run.click_setting("ptc-compatibility");
        run.app.simulate_prompt_answer(lang.get(Key::PtcAllow));
        run.step("compatibility saved separately", |d, _, cx| {
            if d.preferences.busy {
                return None;
            }
            assert_eq!(d.preferences.status, Some(Key::PtcSaved));
            let form = d.preferences.config.as_ref()?;
            assert_eq!(form.ptc.as_ref()?.isolation(), Isolation::Process);
            assert_eq!(form.fields[0].read(cx).text, "42");
            assert!(form.dirty(cx));
            let s = d.active_session()?;
            assert_eq!(s.frame.levels.ptc_isolation, isolation);
            assert_eq!(s.frame.modes, modes);
            Some(())
        })?;
        assert_eq!(ptc::configured()?, Isolation::Process);
        run.click_setting("ptc-revoke");
        run.step("revoke for all projects", |d, _, cx| {
            if d.preferences.busy {
                return None;
            }
            let form = d.preferences.config.as_ref()?;
            assert_eq!(form.ptc.as_ref()?.isolation(), Isolation::Required);
            assert!(form.dirty(cx));
            Some(())
        })?;
        assert_eq!(ptc::configured()?, Isolation::Required);
        run.click_setting("ptc-compatibility");
        ptc::set_isolation(Isolation::Auto)?;
        run.app.simulate_prompt_answer(lang.get(Key::PtcAllow));
        run.step("a newer policy wins", |d, _, cx| {
            if d.preferences.busy {
                return None;
            }
            assert_eq!(d.preferences.status, Some(Key::ConfigChanged));
            d.config_task(true, cx);
            Some(())
        })?;
        run.step("ordinary save preserves the new policy", |d, _, cx| {
            if d.preferences.busy {
                return None;
            }
            assert_eq!(d.preferences.status, Some(Key::ConfigSaved));
            let form = d.preferences.config.as_ref()?;
            assert_eq!(form.ptc.as_ref()?.isolation(), Isolation::Auto);
            assert!(!form.dirty(cx));
            Some(())
        })?;
        assert_eq!(ptc::configured()?, Isolation::Auto);
        assert_eq!(crate::runtime::settings::load().unwrap().inputs()[0], "42");
        Ok(())
    });
}

async fn filtered_sessions(test: &str) -> Result<()> {
    for (filter, disabled) in [
        ("modes.disable=ptc", "[modes]\ndisable=['ptc']"),
        ("tools.disable=run_code", "[tools]\ndisable=['run_code']"),
    ] {
        let home = common::test_home(".settings-test")?;
        let root = home.path().join("project");
        fs::create_dir(&root)?;
        let settings = home.path().join(".oven");
        fs::create_dir(&settings)?;
        let layout = settings.join("desktop-layout.toml");
        fs::write(&layout, "mode = 'ptc'\n")?;
        fs::write(settings.join("config.toml"), disabled)?;
        let mut cmd = common::window(test, home.path(), &root)?;
        cmd.env(CASE, filter);
        common::launch(&mut cmd, home.path(), false).await?;
        let saved = fs::read_to_string(&layout)?.parse::<toml::Table>()?;
        assert_eq!(saved.get("mode").and_then(toml::Value::as_str), Some("ptc"));
    }
    Ok(())
}

fn assert_no_error(session: &Session, filter: &str, stage: &str) {
    // Diagnostic details can include paths or user input. Report only the error key.
    let key = match session.error() {
        Some(Caption::Local(key) | Caption::Diagnostic(key, _)) => Some(key),
        _ => None,
    };
    assert!(
        session.error().is_none(),
        "{stage} with {filter}, error key={key:?}, mode={:?}, available={:?}, processed={}",
        session.frame.levels.mode,
        session.frame.modes,
        session.frame.commands_processed
    );
}

#[gpui::test]
fn saved_ptc_survives_a_session_that_filters_the_mode_or_its_tool(cx: &mut TestAppContext) {
    isolated_untrusted(cx, module_path!(), filtered_sessions, |run| {
        let filter = std::env::var(CASE)?;
        run.wait(
            "confirm environment before reading project modes",
            |d, _, _| {
                assert!(d.active_session().is_none());
                d.project_review.as_ref().map(|_| ())
            },
        )?;
        run.app.update(|w, cx| w.simulate_next_frame(cx));
        let sandbox = run.app.debug_bounds("project-sandbox").unwrap().center();
        run.app.simulate_click(sandbox, Default::default());
        run.step("session advertises Agent only", |d, _, cx| {
            let s = d.active_session()?;
            if !s.idle() {
                return None;
            }
            assert_no_error(s, &filter, "startup");
            assert_eq!(cx.global::<General>().mode, Some(AgentMode::Ptc));
            assert_eq!(s.frame.levels.mode, AgentMode::Agent);
            assert_eq!(s.frame.modes.as_slice(), &[AgentMode::Agent]);
            assert_eq!(d.preference_modes(), &[AgentMode::Agent]);
            Some(())
        })?;
        for selector in ["mode", "permission-modes"] {
            run.app.update(|w, cx| w.simulate_next_frame(cx));
            let pos = run.app.debug_bounds(selector).expect(selector).center();
            run.app.simulate_click(pos, Default::default());
        }
        run.app.update(|w, cx| w.simulate_next_frame(cx));
        let agent = run.app.debug_bounds("mode-option-agent").unwrap();
        let hint = run.app.debug_bounds("ptc-unavailable").unwrap();
        assert!(hint.top() >= agent.bottom());
        assert!(run.app.debug_bounds("mode-option-ptc").is_none());
        run.app.simulate_keystrokes("down enter");
        run.step("hint did not submit a hidden mode", |d, _, cx| {
            let s = d.active_session()?;
            if !s.idle() {
                return None;
            }
            assert_no_error(s, &filter, "keyboard selection");
            assert!(s.mode_cursor.is_none());
            assert_eq!(s.frame.levels.mode, AgentMode::Agent);
            assert_eq!(cx.global::<General>().mode, Some(AgentMode::Ptc));
            Some(())
        })
    });
}
