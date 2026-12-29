use super::{Command, TestAppContext, Ui, px};
use crate::ui::input::inline::Item;
use gpui::{MouseButton, size};
use oven_app::{Input, ModelChoice};
use oven_llm::{EffortSupport, ReasoningEffort};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

fn with_image(ui: &mut Ui) -> (UnboundedReceiver<Command>, Input) {
    let (tx, rx) = unbounded_channel();
    let draft = ui.session(|s, _, cx| {
        cx.set_reduce_motion(true);
        s.tx = tx;
        let levels = &mut s.frame.levels;
        levels.model = "openai/twin".into();
        levels.provider.name = Some("openai".into());
        levels.provider.has_api_key = true;
        levels.configured_providers = vec!["openai".into(), "gateway".into()];
        levels.models = vec![
            ModelChoice {
                id: levels.model.clone(),
                provider: "openai".into(),
                supports_vision: Some(true),
                effort_support: EffortSupport::Levels(vec![ReasoningEffort::High].into()),
            },
            ModelChoice {
                id: "gateway/twin".into(),
                provider: "Custom(gateway)".into(),
                supports_vision: Some(false),
                effort_support: EffortSupport::Toggle,
            },
        ];
        s.composer.draft.update(cx, |f, cx| {
            let image = oven_app::images::from_rgba(1, 1, vec![30; 4]).unwrap();
            f.set("keep attachment".into(), cx);
            f.insert_item(Item::Image(image), cx);
            f.fragment(0..f.text.len()).input(&s.root)
        })
    });
    assert!(matches!(&draft, Input::Images { images, .. } if images.len() == 1));
    (rx, draft)
}

fn open(ui: &mut Ui) {
    let button = ui.cx.debug_bounds("model").unwrap();
    ui.cx.simulate_click(button.center(), Default::default());
    ui.advance_frame(160);
    assert!(ui.cx.debug_bounds("model-menu").is_some());
}

fn assert_draft(ui: &mut Ui, draft: &Input) {
    ui.session(|s, _, cx| {
        let f = s.composer.draft.read(cx);
        assert_eq!(&f.fragment(0..f.text.len()).input(&s.root), draft);
    });
}

#[gpui::test]
fn provider_search_keeps_the_image_and_qualified_choice_after_a_catalog_refresh(
    cx: &mut TestAppContext,
) {
    for viewport in [crate::minimum_size(), size(px(1080.), px(760.))] {
        let mut ui = Ui::new(cx);
        ui.cx.simulate_resize(viewport);
        let (mut commands, draft) = with_image(&mut ui);
        open(&mut ui);
        ui.cx.simulate_input("twin");
        ui.cx.simulate_keystrokes("enter");
        assert!(ui.cx.debug_bounds("model-menu").is_some());
        ui.cx.simulate_keystrokes("escape");
        assert!(commands.is_empty());
        assert_draft(&mut ui, &draft);

        open(&mut ui);
        ui.cx.simulate_input("gateway");
        ui.cx.simulate_keystrokes("down right up");
        ui.session(|s, _, cx| {
            let mut frame = s.frame.clone();
            frame.levels.models.swap(0, 1);
            s.update(frame, cx);
        });
        assert!(commands.is_empty());
        ui.cx.simulate_keystrokes("enter");
        let Command::Submit {
            input: Input::Slash { name, args },
        } = commands.try_recv().unwrap()
        else {
            panic!("expected one model command")
        };
        assert_eq!(name, "model");
        assert_eq!(args, "gateway/twin on");
        ui.session(|s, _, cx| {
            let mut frame = s.frame.clone();
            frame.levels.model = "gateway/twin".into();
            frame.commands_processed += 1;
            s.update(frame, cx);
        });
        assert_draft(&mut ui, &draft);
        assert!(ui.cx.debug_bounds("draft-vision-warning").is_some());
        assert!(commands.is_empty());
    }
}

#[gpui::test]
fn capability_change_during_pointer_press_cannot_submit_a_replacement_action(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(size(px(1080.), px(760.)));
    let (commands, draft) = with_image(&mut ui);
    open(&mut ui);
    let target = ui.cx.debug_bounds("model-choice-gateway/twin").unwrap();
    ui.cx
        .simulate_mouse_move(target.center(), None, Default::default());
    assert!(ui.cx.debug_bounds("model-preview-gateway/twin").is_some());
    assert!(ui.cx.debug_bounds("model-effort-high").is_none());
    let action = ui.cx.debug_bounds("model-effort-none").unwrap().center();
    ui.cx
        .simulate_mouse_down(action, MouseButton::Left, Default::default());
    ui.session(|s, _, cx| {
        let mut frame = s.frame.clone();
        frame.levels.models[1].effort_support =
            EffortSupport::Levels(vec![ReasoningEffort::Low].into());
        s.update(frame, cx);
    });
    assert!(ui.cx.debug_bounds("model-effort-none").is_none());
    assert!(ui.cx.debug_bounds("model-effort-low").is_some());
    ui.cx
        .simulate_mouse_up(action, MouseButton::Left, Default::default());
    assert!(commands.is_empty());
    assert_draft(&mut ui, &draft);
}
