use super::{Scenario, TestAppContext, common, fixture_home, isolated};
use crate::desktop::commands;
use anyhow::Result;
use oven_app::{AgentEvent, AgentEventEnvelope, AgentId, TurnId};
use oven_llm::Usage;
use std::fs;

fn seed_usage() -> Result<()> {
    const DAY: u64 = 86_400_000;
    let dir = fixture_home(".settings-test")?.join(".oven/traces");
    fs::create_dir_all(&dir)?;
    let now = oven_host::now_ms();
    let mut records = Vec::new();
    for (days, tokens) in [(400, 4), (60, 3), (10, 2), (1, 1)] {
        let event = AgentEventEnvelope {
            agent_id: AgentId(1),
            turn_id: TurnId::next(),
            at: now - days * DAY,
            elapsed_ms: 0,
            event: AgentEvent::Usage {
                breakdown: None,
                usage: Usage {
                    input_tokens: 10 * tokens,
                    output_tokens: tokens,
                    ..Default::default()
                },
            },
        };
        records.push(serde_json::to_string(&event)?);
    }
    fs::write(dir.join("periods.jsonl"), records.join("\n"))?;
    Ok(())
}

fn check_panel(run: &mut Scenario, tokens: u64, intervals: usize) -> Result<()> {
    run.step("load usage for the selected period", |d, _, _| {
        let panel = d.usage.as_ref()?;
        let summaries = panel.data.as_ref()?.as_ref().unwrap();
        let summary = &summaries[panel.period];
        assert_eq!(summary.input + summary.output, tokens);
        assert_eq!(summary.trend.len(), intervals);
        assert_eq!(summary.trend.iter().map(|i| i.tokens).sum::<u64>(), tokens);
        Some(())
    })?;
    run.app.update(|w, cx| w.simulate_next_frame(cx));
    assert!(run.app.debug_bounds("usage-interval-6").is_some());
    assert_eq!(
        run.app.debug_bounds("usage-interval-7").is_some(),
        intervals > 7
    );
    assert_eq!(
        run.app.debug_bounds("usage-interval-29").is_some(),
        intervals == 30
    );
    Ok(())
}

#[gpui::test]
fn usage_period_matches_saved_trace_totals_and_resets_on_reopen(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::project, |run| {
        seed_usage()?;
        run.app.update(|_, cx| commands::install(cx));
        run.step("open usage", |d, _, cx| {
            d.show_usage(cx);
            Some(())
        })?;
        check_panel(run, 11, 7)?;
        run.app.simulate_keystrokes("right");
        check_panel(run, 33, 30)?;
        run.app.simulate_keystrokes("r");
        check_panel(run, 33, 30)?;
        run.app.simulate_keystrokes("left left");
        check_panel(run, 110, 29)?;
        run.app.simulate_keystrokes("escape");
        run.step("reopen usage", |d, _, cx| {
            assert!(d.usage.is_none());
            d.show_usage(cx);
            Some(())
        })?;
        check_panel(run, 11, 7)
    });
}
