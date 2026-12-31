use super::{
    AnswerResponse, Command, Key, Locale, TestAppContext, UNDO, Ui, UserRequestId, UserResponse,
    formats, px, request_approval, set_question,
};
use crate::model::Prompt;
use oven_app::{AgentEvent, AnswerTool, ApprovalDecision, Input, LoopLimitDecision, TurnEvent};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

fn prompt(
    cx: &mut TestAppContext,
    count: usize,
) -> (Ui, UserRequestId, UnboundedReceiver<Command>) {
    let mut ui = Ui::new(cx);
    let (tx, rx) = unbounded_channel();
    let request = ui.step(|d, _, cx| {
        let id = d.active.unwrap();
        set_question(d, id, formats(count), cx);
        let c = d.sessions.get_mut(&id).unwrap();
        c.tx = tx;
        c.pending().unwrap().id
    });
    (ui, request, rx)
}

fn click(ui: &mut Ui, selector: &'static str) {
    let button = ui.cx.debug_bounds(selector).unwrap();
    ui.cx.simulate_click(button.center(), Default::default());
}

fn assert_answer(rx: &mut UnboundedReceiver<Command>, id: UserRequestId, expected: &str) {
    let Ok(Command::Respond {
        request_id,
        response: UserResponse::Answer(AnswerResponse::Answered { answer }),
    }) = rx.try_recv()
    else {
        panic!("expected a submitted answer")
    };
    assert_eq!(request_id, id);
    assert_eq!(answer, expected);
    assert!(rx.try_recv().is_err());
}

#[gpui::test]
fn a_click_selects_and_both_submit_paths_send_just_the_label(cx: &mut TestAppContext) {
    for keyboard in [true, false] {
        let (mut ui, id, mut rx) = prompt(cx, 2);
        click(&mut ui, "answer");
        ui.cx.simulate_keystrokes("tab");
        click(&mut ui, "option-0");
        ui.session(|c, _, cx| {
            assert_eq!(c.prompt.selected, Some(0));
            assert!(c.can_submit_answer(cx));
        });
        assert!(rx.try_recv().is_err());
        if keyboard {
            ui.cx.simulate_keystrokes("up enter enter");
        } else {
            click(&mut ui, "option-1");
            assert!(rx.try_recv().is_err());
            click(&mut ui, "answer");
        }
        assert_answer(&mut rx, id, "HTML");
    }
}

#[gpui::test]
fn typing_clears_the_choice_and_deleting_does_not_restore_it(cx: &mut TestAppContext) {
    let (mut ui, id, mut rx) = prompt(cx, 2);
    ui.cx.simulate_keystrokes("up");
    ui.session(|c, _, _| assert_eq!(c.prompt.selected, Some(1)));
    ui.cx.simulate_keystrokes("x backspace enter");
    ui.session(|c, _, cx| {
        assert_eq!(c.prompt.selected, None);
        assert!(!c.can_submit_answer(cx));
    });
    assert!(rx.try_recv().is_err());
    ui.cx.simulate_keystrokes("down p d f up down");
    ui.session(|c, _, _| assert_eq!(c.prompt.selected, None));
    click(&mut ui, "option-0");
    ui.session(|c, _, cx| {
        assert_eq!(c.prompt.selected, Some(0));
        assert!(c.prompt.answer.read(cx).text.is_empty());
    });
    assert!(rx.try_recv().is_err());
    ui.cx.simulate_keystrokes(UNDO);
    ui.session(|c, _, cx| {
        assert_eq!(c.prompt.answer.read(cx).text, "pdf");
        assert_eq!(c.prompt.selected, None);
    });
    click(&mut ui, "answer");
    assert_answer(&mut rx, id, "pdf");
}

#[gpui::test]
fn a_free_text_question_never_skips_implicitly(cx: &mut TestAppContext) {
    for keyboard in [true, false] {
        let (mut ui, id, mut rx) = prompt(cx, 0);
        assert!(ui.cx.debug_bounds("option-0").is_none());
        ui.session(|c, _, _| assert_eq!(c.draft_placeholder(), Some(Key::AnswerText)));
        click(&mut ui, "answer");
        ui.cx.simulate_keystrokes("up down enter space enter");
        assert!(rx.try_recv().is_err());
        ui.session(|c, _, cx| assert!(!c.can_submit_answer(cx)));
        if keyboard {
            ui.cx.simulate_keystrokes("tab");
            ui.session(|c, w, _| assert!(c.prompt.skip.is_focused(w)));
            ui.cx.simulate_keystrokes("escape");
            ui.session(|c, w, cx| assert!(c.prompt.answer.read(cx).focus.is_focused(w)));
            ui.cx.simulate_keystrokes("tab enter");
        } else {
            click(&mut ui, "skip-question");
        }
        assert!(matches!(rx.try_recv(), Ok(Command::Respond {
            request_id, response: UserResponse::Answer(AnswerResponse::Declined),
        }) if request_id == id));
        assert!(rx.try_recv().is_err());
    }
}

#[gpui::test]
fn tool_reply_limit_counts_code_points_and_preserves_the_full_draft(cx: &mut TestAppContext) {
    let (mut ui, id, mut rx) = prompt(cx, 0);
    const LIMIT: usize = AnswerTool::MAX_ANSWER_CHARS;
    let answer = format!("{}🦀", "中".repeat(LIMIT - 1));
    let long = format!("{answer}末");
    let set = |ui: &mut Ui, text: String| {
        ui.session(|c, _, cx| c.prompt.answer.update(cx, |f, cx| f.set(text, cx)))
    };
    set(&mut ui, "a".repeat(LIMIT * 9 / 10 - 1));
    assert!(ui.cx.debug_bounds("answer-count").is_none());
    set(&mut ui, "a".repeat(LIMIT * 9 / 10));
    assert!(ui.cx.debug_bounds("answer-count").is_some());
    set(&mut ui, long.clone());
    ui.cx.simulate_keystrokes("enter");
    click(&mut ui, "answer");
    assert!(rx.try_recv().is_err());
    ui.session(|c, _, cx| {
        assert!(!c.can_submit_answer(cx));
        assert_eq!(c.answer_len(cx), LIMIT + 1);
        assert_eq!(c.prompt.answer.read(cx).text, long);
    });
    set(&mut ui, format!("  {answer}\n"));
    ui.session(|c, _, cx| assert_eq!(c.answer_len(cx), LIMIT));
    ui.cx.simulate_keystrokes("enter");
    assert_answer(&mut rx, id, &answer);
}

#[gpui::test]
fn a_normal_chat_is_not_limited_by_the_answer_tool(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (tx, mut rx) = unbounded_channel();
    let text = "中".repeat(AnswerTool::MAX_ANSWER_CHARS + 1);
    ui.session(|c, _, cx| {
        c.tx = tx;
        c.frame.levels.provider.has_api_key = true;
        c.composer.draft.update(cx, |f, cx| f.set(text.clone(), cx));
        c.send(cx);
    });
    assert!(matches!(
        rx.try_recv(),
        Ok(Command::Submit { input: Input::Chat(sent) }) if sent == text
    ));
}

#[gpui::test]
fn approval_and_loop_limit_still_require_an_explicit_choice(cx: &mut TestAppContext) {
    for approval in [true, false] {
        let (mut ui, _, mut rx) = prompt(cx, 2);
        ui.cx.simulate_keystrokes("down");
        let session = ui.step(|d, _, _| d.active.unwrap());
        let (request, expected) = if approval {
            (
                request_approval(&mut ui, session),
                UserResponse::Approval(ApprovalDecision::Rejected),
            )
        } else {
            let request_id = UserRequestId::next();
            ui.step(|d, _, cx| {
                let mut frame = d.sessions[&session].frame.clone();
                frame.pending = Prompt::from_event(AgentEvent::Turn(TurnEvent::LoopLimitReached {
                    request_id,
                    max_iters: 42,
                }));
                d.apply_frame(session, frame, cx);
            });
            (request_id, UserResponse::LoopLimit(LoopLimitDecision::Exit))
        };
        assert!(ui.cx.debug_bounds("skip-question").is_none());
        ui.cx.simulate_keystrokes("enter");
        assert!(rx.try_recv().is_err());
        click(&mut ui, "option-0");
        assert!(matches!(
            rx.try_recv(),
            Ok(Command::Respond { request_id, response }) if request_id == request && response == expected
        ));
        assert!(rx.try_recv().is_err());
    }
}

#[gpui::test]
fn compact_card_fits_the_actual_first_line_and_complete_choices(cx: &mut TestAppContext) {
    for (width, height, choices, visible) in
        [(780., 580., 2, 2), (780., 580., 4, 3), (1080., 760., 4, 4)]
    {
        let (mut ui, _, _) = prompt(cx, choices);
        ui.cx.simulate_resize(gpui::size(px(width), px(height)));
        let (question, options) =
            ui.session(|c, _, _| (c.prompt.question.bounds(), c.prompt.options.bounds()));
        let line = ui.cx.debug_bounds("text-0-0-0").unwrap();
        assert_eq!(line.intersect(&question), line);
        for selector in ["option-0", "option-1", "option-2", "option-3"]
            .into_iter()
            .take(visible)
        {
            let row = ui.cx.debug_bounds(selector).unwrap();
            assert_eq!(row.intersect(&options), row, "{selector} at {width}");
        }
        ui.advance_frame(16);
        if visible < choices {
            assert!(ui.cx.debug_bounds("options-1-3").is_some());
            ui.cx.simulate_keystrokes("up");
            ui.advance_frame(16);
            assert!(ui.cx.debug_bounds("options-2-4").is_some());
            let last = ui.cx.debug_bounds("option-3").unwrap();
            assert_eq!(last.intersect(&options), last);
        } else {
            assert!(ui.cx.debug_bounds("all-options").is_some());
        }
        let card = ui.cx.debug_bounds("request-card").unwrap();
        assert!(
            ui.cx
                .debug_bounds("expand-composer")
                .unwrap()
                .is_contained_within(&card)
        );
        assert!(ui.cx.debug_bounds("skip-question").unwrap().top() > card.bottom());
        click(&mut ui, "copy-question");
        assert_eq!(
            ui.cx.read_from_clipboard().unwrap().text(),
            Some(formats(choices).question)
        );
    }
}

#[gpui::test]
fn options_and_skip_have_accessible_names_and_selection(cx: &mut TestAppContext) {
    let (mut ui, _, _) = prompt(cx, 4);
    ui.cx.simulate_accessibility_activation();
    ui.cx.simulate_keystrokes("down");
    let tree: serde_json::Value = ui.cx.update(|w, cx| {
        w.simulate_next_frame(cx);
        serde_json::from_str(&w.debug_a11y_tree_json().unwrap()).unwrap()
    });
    let nodes = tree["nodes"].as_object().unwrap();
    let named = |label: &str| {
        nodes
            .values()
            .find(|node| node["aria"]["label"] == label)
            .unwrap_or_else(|| panic!("missing {label}"))
    };
    named(&formats(4).question);
    named(Locale::En.get(Key::Skip));
    named(Locale::En.get(Key::Answer));
    for (index, option) in formats(4).options.into_iter().enumerate() {
        let node = named(&format!(
            "{} · {}",
            option.label,
            option.description.unwrap()
        ));
        assert_eq!(node["aria"]["selected"], index == 0, "{node}");
    }
}
