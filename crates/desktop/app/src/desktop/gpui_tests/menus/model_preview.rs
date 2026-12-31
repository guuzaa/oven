use super::{Command, Locale, Panel, TestAppContext, Ui, px};
use gpui::size;
use oven_app::{Input, ModelChoice};
use oven_llm::{EffortSupport, ReasoningEffort};
use std::borrow::Cow;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

fn models(ui: &mut Ui) -> UnboundedReceiver<Command> {
    let (tx, rx) = unbounded_channel();
    ui.session(|c, _, cx| {
        c.tx = tx;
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
        c.composer
            .draft
            .update(cx, |f, cx| f.set("unfinished".into(), cx));
    });
    rx
}

fn click(ui: &mut Ui, selector: &'static str) {
    let element = ui.cx.debug_bounds(selector).expect(selector);
    ui.cx.simulate_click(element.center(), Default::default());
    ui.advance_frame(160);
}

fn command(rx: &mut UnboundedReceiver<Command>, expected: &str) {
    let Command::Submit {
        input: Input::Slash { name, args },
    } = rx.try_recv().unwrap()
    else {
        panic!()
    };
    assert_eq!(name, "model");
    assert_eq!(args, expected);
    assert!(rx.try_recv().is_err());
}

#[gpui::test]
fn hovering_between_providers_only_previews_the_target_efforts(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let mut rx = models(&mut ui);
    ui.cx.simulate_resize(size(px(1080.), px(760.)));
    click(&mut ui, "model");
    let left = ui.cx.debug_bounds("model-choice-other/shared").unwrap();
    let right = ui.cx.debug_bounds("model-preview-openai/shared").unwrap();
    assert!(left.right() <= right.left());
    assert!(ui.cx.debug_bounds("model-effort-high").is_some());
    assert!(ui.cx.debug_bounds("model-effort-medium").is_none());
    ui.cx
        .simulate_mouse_move(left.center(), None, Default::default());
    assert!(ui.cx.debug_bounds("model-preview-other/shared").is_some());
    assert!(ui.cx.debug_bounds("model-effort-high").is_none());
    assert!(ui.cx.debug_bounds("model-effort-on").is_some());
    assert!(ui.cx.debug_bounds("model-effort-none").is_some());
    assert!(rx.try_recv().is_err());
    click(&mut ui, "model-effort-on");
    command(&mut rx, "other/shared on");
    assert!(ui.cx.debug_bounds("model-menu").is_none());
    ui.session(|s, _, cx| assert_eq!(s.composer.draft.read(cx).text, "unfinished"));
}

#[gpui::test]
fn compact_menu_drills_into_the_same_choice_and_returns_without_saving(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let mut rx = models(&mut ui);
    for lang in Locale::ALL {
        ui.step(|s, _, cx| s.switch_language(lang, cx));
        click(&mut ui, "model");
        let menu = ui.cx.debug_bounds("model-menu").unwrap();
        assert!(ui.cx.debug_bounds("model-preview-openai/shared").is_none());
        click(&mut ui, "model-details-other/shared");
        assert_eq!(ui.cx.debug_bounds("model-menu"), Some(menu));
        assert!(ui.cx.debug_bounds("model-preview-other/shared").is_some());
        assert!(ui.cx.debug_bounds("model-choice-openai/shared").is_none());
        click(&mut ui, "model-list-back");
        assert!(ui.cx.debug_bounds("model-choice-other/shared").is_some());
        ui.cx.simulate_keystrokes("right left escape");
        assert!(ui.cx.debug_bounds("model-menu").is_none());
        assert!(rx.try_recv().is_err());
    }
    click(&mut ui, "model");
    ui.cx.simulate_keystrokes("down down right");
    assert!(ui.cx.debug_bounds("model-preview-other/shared").is_some());
    ui.cx.simulate_keystrokes("up enter");
    command(&mut rx, "other/shared on");
}

#[gpui::test]
fn resizing_preserves_the_highlighted_model_and_detail_action(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let mut rx = models(&mut ui);
    ui.cx.simulate_resize(size(px(1080.), px(760.)));
    click(&mut ui, "model");
    ui.cx.simulate_keystrokes("down down right up");
    for (width, height, narrow) in [(780., 580., true), (1080., 760., false)] {
        ui.cx.simulate_resize(size(px(width), px(height)));
        ui.advance_frame(16);
        assert_eq!(ui.cx.debug_bounds("model-list-back").is_some(), narrow);
        assert!(ui.cx.debug_bounds("model-preview-other/shared").is_some());
        assert!(rx.try_recv().is_err());
    }
    ui.cx.simulate_keystrokes("enter");
    command(&mut rx, "other/shared on");
}

#[gpui::test]
fn detail_action_rechecks_provider_search_even_when_the_id_stays(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let mut rx = models(&mut ui);
    click(&mut ui, "model");
    ui.cx.simulate_input(" CuStOm( ");
    ui.cx.simulate_keystrokes("down right up");
    assert!(ui.cx.debug_bounds("model-preview-other/shared").is_some());
    ui.session(|s, _, cx| {
        let mut frame = s.frame.clone();
        frame.levels.models[1].provider = "other".into();
        s.update(frame, cx);
    });
    ui.cx.simulate_keystrokes("enter");
    assert!(rx.try_recv().is_err());
    assert!(ui.cx.debug_bounds("model-preview-other/shared").is_none());
    ui.cx.simulate_keystrokes("escape");
    click(&mut ui, "model");
    ui.cx.simulate_input(" OTHER/SH ");
    ui.cx.simulate_keystrokes("down right up enter");
    command(&mut rx, "other/shared on");
}

#[gpui::test]
fn stale_efforts_missing_models_and_read_only_frames_never_send(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let mut rx = models(&mut ui);
    click(&mut ui, "model");
    ui.cx.simulate_keystrokes("down down right up");
    assert!(ui.cx.debug_bounds("model-effort-on").is_some());
    for support in [EffortSupport::Fixed, EffortSupport::Unsupported] {
        ui.session(|s, _, cx| {
            let mut frame = s.frame.clone();
            frame.levels.models[1].effort_support = support;
            s.update(frame, cx);
        });
        assert!(ui.cx.debug_bounds("model-effort-on").is_none());
        assert!(ui.cx.debug_bounds("model-effort-default").is_none());
        assert!(ui.cx.debug_bounds("model-capability").is_some());
        ui.cx.simulate_keystrokes("enter");
        assert!(rx.try_recv().is_err());
    }
    ui.session(|s, _, cx| {
        let mut frame = s.frame.clone();
        frame.levels.models.pop();
        s.update(frame, cx);
    });
    ui.cx.simulate_keystrokes("enter");
    assert!(ui.cx.debug_bounds("model-preview-other/shared").is_none());
    ui.session(|s, _, cx| {
        let mut frame = s.frame.clone();
        frame.levels.session.read_only = true;
        s.update(frame, cx);
    });
    assert!(ui.cx.debug_bounds("model-menu").is_none());
    click(&mut ui, "model");
    assert!(ui.cx.debug_bounds("model-menu").is_none());
    assert!(rx.try_recv().is_err());
}

#[gpui::test]
fn keyboard_scrolls_to_effective_budget_and_preserves_the_active_variant(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let mut rx = models(&mut ui);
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
    click(&mut ui, "model");
    ui.cx.simulate_keystrokes("right up");
    ui.advance_frame(16);
    let preview = ui.cx.debug_bounds("model-preview-openai/shared").unwrap();
    let budget = ui.cx.debug_bounds("model-effort-2048").unwrap();
    assert!(budget.top() >= preview.top() && budget.bottom() <= preview.bottom());
    assert!(budget.left() >= preview.left() && budget.right() <= preview.right());
    assert!(ui.cx.debug_bounds("model-effort-4096").is_none());
    ui.cx.simulate_keystrokes("enter");
    command(&mut rx, "openai/shared:responses 2048");
    click(&mut ui, "model");
    ui.cx.simulate_keystrokes("right down enter");
    command(&mut rx, "openai/shared:responses default");
}

#[gpui::test]
fn missing_active_provider_keeps_other_configured_models_available(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let mut rx = models(&mut ui);
    ui.session(|s, _, _| {
        let levels = &mut s.frame.levels;
        levels.provider.has_api_key = false;
        levels.configured_providers.remove(0);
        levels.model = "openai/shared:responses".into();
        levels.models.reverse();
    });
    ui.cx.simulate_resize(size(px(1080.), px(760.)));
    click(&mut ui, "model");
    assert!(ui.cx.debug_bounds("model-choice-openai/shared").is_none());
    assert!(ui.cx.debug_bounds("model-preview-other/shared").is_some());
    ui.cx.simulate_keystrokes("down enter");
    command(&mut rx, "other/shared");
}

#[gpui::test]
fn missing_provider_opens_setup_without_sending_or_losing_the_draft(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let mut rx = models(&mut ui);
    ui.session(|s, _, _| {
        s.frame.levels.configured_providers.pop();
    });
    click(&mut ui, "model");
    click(&mut ui, "model-details-other/shared");
    assert!(ui.cx.debug_bounds("model-effort-on").is_none());
    click(&mut ui, "model-use");
    ui.session(|s, _, cx| {
        assert_eq!(s.panel(), Panel::Setup);
        assert_eq!(s.setup.model.read(cx).text, "shared");
        assert_eq!(s.composer.draft.read(cx).text, "unfinished");
    });
    assert!(rx.try_recv().is_err());
}

#[gpui::test]
fn choosing_a_model_by_name_preserves_its_own_preference(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let mut rx = models(&mut ui);
    ui.session(|s, _, _| {
        let mut other = s.frame.levels.models[0].clone();
        other.id = "openai/shared-next".into();
        other.effort_support = EffortSupport::Unknown;
        s.frame.levels.models.insert(1, other);
    });
    ui.cx.simulate_resize(size(px(1080.), px(760.)));
    click(&mut ui, "model");
    ui.cx.simulate_keystrokes("down down");
    assert!(
        ui.cx
            .debug_bounds("model-preview-openai/shared-next")
            .is_some()
    );
    assert!(ui.cx.debug_bounds("model-effort-medium").is_some());
    assert!(rx.try_recv().is_err());
    click(&mut ui, "model-choice-openai/shared-next");
    command(&mut rx, "openai/shared-next");
}
