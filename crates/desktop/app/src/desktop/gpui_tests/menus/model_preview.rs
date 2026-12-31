use super::{Command, Locale, Panel, TestAppContext, Ui, fixture, px};
use gpui::size;
use oven_app::ModelChoice;
use oven_llm::{EffortSupport, ReasoningEffort};
use std::borrow::Cow;
use tokio::sync::mpsc::UnboundedReceiver;

fn models(cx: &mut TestAppContext) -> (Ui, UnboundedReceiver<Command>) {
    let mut ui = Ui::new(cx);
    let rx = ui.capture_commands(|c, _, cx| {
        let levels = &mut c.frame.levels;
        levels.model = "openai/shared".into();
        levels.provider.name = Some("openai".into());
        levels.provider.has_api_key = true;
        levels.configured_providers = vec!["openai".into(), "other".into()];
        levels.reasoning_effort = Some(ReasoningEffort::High);
        levels.models = vec![
            ModelChoice {
                id: levels.model.clone(),
                provider: "openai".into(),
                supports_vision: Some(true),
                effort_support: EffortSupport::Levels(Cow::Borrowed(&[
                    ReasoningEffort::Low,
                    ReasoningEffort::High,
                ])),
            },
            ModelChoice {
                id: "other/shared".into(),
                provider: "Custom(other)".into(),
                supports_vision: Some(false),
                effort_support: EffortSupport::Toggle,
            },
        ];
        c.set_draft("unfinished", cx);
    });
    (ui, rx)
}

fn command(rx: &mut UnboundedReceiver<Command>, expected: &str) {
    fixture::assert_slash(rx, "model", expected);
    assert!(rx.try_recv().is_err());
}

#[gpui::test]
fn hovering_between_providers_only_previews_the_target_efforts(cx: &mut TestAppContext) {
    let (mut ui, mut rx) = models(cx);
    ui.cx.simulate_resize(size(px(1080.), px(760.)));
    ui.click_and_wait("model", 160);
    let left = ui.bounds("model-choice-other/shared");
    let right = ui.bounds("model-preview-openai/shared");
    assert!(left.right() <= right.left());
    assert!(ui.visible("model-effort-high"));
    assert!(!ui.visible("model-effort-medium"));
    ui.hover(left.center());
    assert!(ui.visible("model-preview-other/shared"));
    assert!(!ui.visible("model-effort-high"));
    ui.assert_visible(&["model-effort-on", "model-effort-none"]);
    assert!(rx.try_recv().is_err());
    ui.click_and_wait("model-effort-on", 160);
    command(&mut rx, "other/shared on");
    assert!(!ui.visible("model-menu"));
    ui.session(|s, _, cx| assert_eq!(s.draft(cx).text, "unfinished"));
}

#[gpui::test]
fn compact_menu_drills_into_the_same_choice_and_returns_without_saving(cx: &mut TestAppContext) {
    let (mut ui, mut rx) = models(cx);
    for lang in Locale::ALL {
        ui.step(|s, _, cx| s.switch_language(lang, cx));
        ui.click_and_wait("model", 160);
        let menu = ui.bounds("model-menu");
        assert!(!ui.visible("model-preview-openai/shared"));
        ui.click_and_wait("model-details-other/shared", 160);
        assert_eq!(ui.cx.debug_bounds("model-menu"), Some(menu));
        assert!(ui.visible("model-preview-other/shared"));
        assert!(!ui.visible("model-choice-openai/shared"));
        ui.click_and_wait("model-list-back", 160);
        assert!(ui.visible("model-choice-other/shared"));
        ui.cx.simulate_keystrokes("right left escape");
        assert!(!ui.visible("model-menu"));
        assert!(rx.try_recv().is_err());
    }
    ui.click_and_wait("model", 160);
    ui.cx.simulate_keystrokes("down down right");
    assert!(ui.visible("model-preview-other/shared"));
    ui.cx.simulate_keystrokes("up enter");
    command(&mut rx, "other/shared on");
}

#[gpui::test]
fn resizing_preserves_the_highlighted_model_and_detail_action(cx: &mut TestAppContext) {
    let (mut ui, mut rx) = models(cx);
    ui.cx.simulate_resize(size(px(1080.), px(760.)));
    ui.click_and_wait("model", 160);
    ui.cx.simulate_keystrokes("down down right up");
    for (width, height, narrow) in [(780., 580., true), (1080., 760., false)] {
        ui.cx.simulate_resize(size(px(width), px(height)));
        ui.advance_frame(16);
        assert_eq!(ui.visible("model-list-back"), narrow);
        assert!(ui.visible("model-preview-other/shared"));
        assert!(rx.try_recv().is_err());
    }
    ui.cx.simulate_keystrokes("enter");
    command(&mut rx, "other/shared on");
}

#[gpui::test]
fn detail_action_rechecks_provider_search_even_when_the_id_stays(cx: &mut TestAppContext) {
    let (mut ui, mut rx) = models(cx);
    ui.click_and_wait("model", 160);
    ui.cx.simulate_input(" CuStOm( ");
    ui.cx.simulate_keystrokes("down right up");
    assert!(ui.visible("model-preview-other/shared"));
    ui.update_frame(|frame| {
        frame.levels.models[1].provider = "other".into();
    });
    ui.cx.simulate_keystrokes("enter");
    assert!(rx.try_recv().is_err());
    assert!(!ui.visible("model-preview-other/shared"));
    ui.cx.simulate_keystrokes("escape");
    ui.click_and_wait("model", 160);
    ui.cx.simulate_input(" OTHER/SH ");
    ui.cx.simulate_keystrokes("down right up enter");
    command(&mut rx, "other/shared on");
}

#[gpui::test]
fn stale_efforts_missing_models_and_read_only_frames_never_send(cx: &mut TestAppContext) {
    let (mut ui, mut rx) = models(cx);
    ui.click_and_wait("model", 160);
    ui.cx.simulate_keystrokes("down down right up");
    assert!(ui.visible("model-effort-on"));
    for support in [EffortSupport::Fixed, EffortSupport::Unsupported] {
        ui.update_frame(|frame| {
            frame.levels.models[1].effort_support = support;
        });
        ui.assert_hidden(&["model-effort-on", "model-effort-default"]);
        assert!(ui.visible("model-capability"));
        ui.cx.simulate_keystrokes("enter");
        assert!(rx.try_recv().is_err());
    }
    ui.update_frame(|frame| {
        frame.levels.models.pop();
    });
    ui.cx.simulate_keystrokes("enter");
    assert!(!ui.visible("model-preview-other/shared"));
    ui.update_frame(|frame| {
        frame.levels.session.read_only = true;
    });
    assert!(!ui.visible("model-menu"));
    ui.click_and_wait("model", 160);
    assert!(!ui.visible("model-menu"));
    assert!(rx.try_recv().is_err());
}

#[gpui::test]
fn keyboard_scrolls_to_effective_budget_and_preserves_the_active_variant(cx: &mut TestAppContext) {
    let (mut ui, mut rx) = models(cx);
    ui.session(|s, _, cx| {
        cx.set_reduce_motion(true);
        let levels = &mut s.frame.levels;
        levels.model = "openai/shared:responses".into();
        levels.reasoning_effort = Some(ReasoningEffort::Budget(4096));
        levels.models[0].effort_support = EffortSupport::Budget {
            min: 128,
            max: 2048,
        };
    });
    ui.click_and_wait("model", 160);
    ui.cx.simulate_keystrokes("right up");
    ui.advance_frame(16);
    let preview = ui.bounds("model-preview-openai/shared");
    let budget = ui.bounds("model-effort-2048");
    assert!(budget.top() >= preview.top() && budget.bottom() <= preview.bottom());
    assert!(budget.left() >= preview.left() && budget.right() <= preview.right());
    assert!(!ui.visible("model-effort-4096"));
    ui.cx.simulate_keystrokes("enter");
    command(&mut rx, "openai/shared:responses 2048");
    ui.click_and_wait("model", 160);
    ui.cx.simulate_keystrokes("right down enter");
    command(&mut rx, "openai/shared:responses default");
}

#[gpui::test]
fn missing_active_provider_keeps_other_configured_models_available(cx: &mut TestAppContext) {
    let (mut ui, mut rx) = models(cx);
    ui.session(|s, _, _| {
        let levels = &mut s.frame.levels;
        levels.provider.has_api_key = false;
        levels.configured_providers.remove(0);
        levels.model = "openai/shared:responses".into();
        levels.models.reverse();
    });
    ui.cx.simulate_resize(size(px(1080.), px(760.)));
    ui.click_and_wait("model", 160);
    assert!(!ui.visible("model-choice-openai/shared"));
    assert!(ui.visible("model-preview-other/shared"));
    ui.cx.simulate_keystrokes("down enter");
    command(&mut rx, "other/shared");
}

#[gpui::test]
fn missing_provider_opens_setup_without_sending_or_losing_the_draft(cx: &mut TestAppContext) {
    let (mut ui, mut rx) = models(cx);
    ui.session(|s, _, _| {
        s.frame.levels.configured_providers.pop();
    });
    ui.click_and_wait("model", 160);
    ui.click_and_wait("model-details-other/shared", 160);
    assert!(!ui.visible("model-effort-on"));
    ui.click_and_wait("model-use", 160);
    ui.session(|s, _, cx| {
        assert_eq!(s.panel(), Panel::Setup);
        assert_eq!(s.setup.model.read(cx).text, "shared");
        assert_eq!(s.draft(cx).text, "unfinished");
    });
    assert!(rx.try_recv().is_err());
}

#[gpui::test]
fn choosing_a_model_by_name_preserves_its_own_preference(cx: &mut TestAppContext) {
    let (mut ui, mut rx) = models(cx);
    ui.session(|s, _, _| {
        let mut other = s.frame.levels.models[0].clone();
        other.id = "openai/shared-next".into();
        other.effort_support = EffortSupport::Unknown;
        s.frame.levels.models.insert(1, other);
    });
    ui.cx.simulate_resize(size(px(1080.), px(760.)));
    ui.click_and_wait("model", 160);
    ui.cx.simulate_keystrokes("down down");
    ui.assert_visible(&["model-preview-openai/shared-next", "model-effort-medium"]);
    assert!(rx.try_recv().is_err());
    ui.click_and_wait("model-choice-openai/shared-next", 160);
    command(&mut rx, "openai/shared-next");
}
