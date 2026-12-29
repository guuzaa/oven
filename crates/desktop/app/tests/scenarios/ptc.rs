use super::{AgentMode, TestAppContext, common, isolated};
use crate::runtime::preferences::General;
use anyhow::Result;
use std::fs;

async fn filtered_sessions(test: &str) -> Result<()> {
    for disabled in ["[modes]\ndisable=['ptc']", "[tools]\ndisable=['run_code']"] {
        let home = common::test_home(".settings-test")?;
        let root = home.path().join("project");
        fs::create_dir(&root)?;
        let settings = home.path().join(".oven");
        fs::create_dir(&settings)?;
        let layout = settings.join("desktop-layout.toml");
        fs::write(&layout, "mode = 'ptc'\n")?;
        fs::write(settings.join("config.toml"), disabled)?;
        let mut cmd = common::window(test, home.path(), &root)?;
        common::launch(&mut cmd, home.path(), false).await?;
        let saved = fs::read_to_string(&layout)?.parse::<toml::Table>()?;
        assert_eq!(saved.get("mode").and_then(toml::Value::as_str), Some("ptc"));
    }
    Ok(())
}

#[gpui::test]
fn saved_ptc_survives_a_session_that_filters_the_mode_or_its_tool(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), filtered_sessions, |run| {
        run.step("session advertises Agent only", |d, _, cx| {
            let s = d.active_session()?;
            if !s.idle() {
                return None;
            }
            assert!(s.error().is_none());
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
            assert!(s.error().is_none());
            assert!(s.mode_cursor.is_none());
            assert_eq!(s.frame.levels.mode, AgentMode::Agent);
            assert_eq!(cx.global::<General>().mode, Some(AgentMode::Ptc));
            Some(())
        })
    });
}
