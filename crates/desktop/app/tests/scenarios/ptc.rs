use super::{AgentMode, TestAppContext, common, isolated};
use crate::{desktop::Session, i18n::Caption, runtime::preferences::General};
use anyhow::Result;
use std::fs;

const CASE: &str = "OVEN_TEST_PTC_FILTER";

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
    isolated(cx, module_path!(), filtered_sessions, |run| {
        let filter = std::env::var(CASE)?;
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
