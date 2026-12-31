use super::session_view::expand_activity;
use super::*;

#[cfg(debug_assertions)]
mod answers;

pub(super) fn ask_question(desktop: &mut Desktop, cx: &mut Context<Desktop>) {
    let id = desktop.active.unwrap();
    let question = oven_app::Question {
        question: "选择 **项目** 中的文件。\n\n".repeat(40),
        options: (0..20)
            .map(|i| oven_app::QuestionOption {
                label: format!("选项 {i}"),
                description: Some("包含空格的路径 ".repeat(8)),
            })
            .collect(),
    };
    set_question(desktop, id, question, cx);
}

#[cfg(debug_assertions)]
pub(super) fn formats(count: usize) -> oven_app::Question {
    let options = [
        ("Markdown", "保留代码块与标题，方便二次编辑"),
        ("HTML", "可离线阅读，保留原有样式"),
        ("纯文本", "只导出可读文字"),
        ("JSON", "保留消息结构，方便后续处理"),
    ]
    .into_iter()
    .take(count)
    .map(|(label, description)| oven_app::QuestionOption {
        label: label.into(),
        description: Some(description.into()),
    })
    .collect();
    oven_app::Question {
        question: "导出时，用户可以选择哪些格式？".into(),
        options,
    }
}

pub(super) fn set_question(
    desktop: &mut Desktop,
    id: LocalSessionId,
    question: oven_app::Question,
    cx: &mut Context<Desktop>,
) {
    let mut frame = desktop.sessions[&id].frame.clone();
    frame.levels.phase = AppPhase::Awaiting {
        turn_id: TurnId::next(),
    };
    frame.pending = crate::model::Prompt::from_event(oven_app::AgentEvent::Tool(
        oven_app::ToolEvent::QuestionAsked {
            request_id: oven_app::UserRequestId::next(),
            question,
        },
    ));
    desktop.apply_frame(id, frame, cx);
}

pub(super) fn request_approval(ui: &mut Ui, session: LocalSessionId) -> UserRequestId {
    let request = UserRequestId::next();
    ui.step(|d, _, cx| {
        let mut frame = d.sessions[&session].frame.clone();
        frame.levels.phase = AppPhase::Awaiting {
            turn_id: TurnId::next(),
        };
        frame.pending = crate::model::Prompt::from_event(oven_app::AgentEvent::Tool(
            oven_app::ToolEvent::ApprovalRequested {
                spec: None,
                request_id: request,
                call_id: oven_app::ToolCallId::next(),
                name: "example".into(),
                view: oven_app::ToolView::named("example"),
            },
        ));
        d.apply_frame(session, frame, cx);
    });
    request
}

#[cfg(debug_assertions)]
#[gpui::test]
fn sidebar_settles_immediately_for_pending_question(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, _, cx| ask_question(d, cx));
    let toggle = ui.cx.debug_bounds("toggle-sidebar").unwrap();
    ui.cx.simulate_click(toggle.center(), Default::default());
    assert!(ui.cx.debug_bounds("sidebar").is_none());
    ui.session(|session, _, _| assert!(session.pending().is_some()));
}

#[gpui::test]
fn pending_question_survives_session_switch(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    // Given an expanded transcript with a pending question.
    expand_activity(&mut ui);
    ui.step(|desktop, _, cx| {
        ask_question(desktop, cx);
    });
    ui.session(|session, _, cx| {
        assert!(session.prompt.question.max_offset().y > px(0.));
        assert!(session.prompt.options.max_offset().y > px(0.));
        assert_eq!(session.list.item_count(), 5);
        session.frame.notice = Some(("\n 已保存\n详情".into(), std::time::Instant::now()));
        assert_eq!(session.notice(), Some("已保存"));
        session.frame.error = Some(Arc::new("模拟错误详情\n".repeat(60).into()));
        session
            .prompt
            .answer
            .update(cx, |field, cx| field.set("多行输入\n".repeat(12), cx));
    });
    // When the user edits the answer and switches to another session.
    let request = ui.step(|desktop, w, cx| {
        let active = desktop.active.unwrap();
        let session = desktop.sessions.get_mut(&active).unwrap();
        let question = session.prompt.question.bounds();
        let options = session.prompt.options.bounds();
        assert!(session.notice().is_none());
        assert!(question.top() >= px(0.));
        assert!(question.bottom() <= options.top());
        assert!(options.bottom() + px(160.) <= w.viewport_size().height);
        session.dismiss_error();
        session.dismiss_notice();
        assert!(session.notice().is_none());
        session.frame.notice.as_mut().unwrap().1 -= crate::desktop::NOTICE_DURATION;
        assert!(session.notice().is_none());
        session.frame.error = None;
        session.frame.notice = None;
        let request = session.pending().unwrap().id;
        session
            .prompt
            .answer
            .update(cx, |field, cx| field.set("回答🦀".into(), cx));
        session.switch_panel(Panel::Files);
        fixture::add_session(desktop, cx);
        request
    });
    ui.step(|desktop, _, cx| {
        let active = desktop.active.unwrap();
        let session = desktop.sessions.get_mut(&active).unwrap();
        assert!(session.pending().is_none());
        let original = desktop
            .sessions
            .iter()
            .find_map(|(&id, c)| c.pending().is_some_and(|p| p.id == request).then_some(id))
            .unwrap();
        desktop.activate(original, cx);
    });
    ui.step(|desktop, w, cx| {
        let active = desktop.active.unwrap();
        let session = desktop.sessions.get_mut(&active).unwrap();
        assert_eq!(session.panel(), Panel::Session);
        // Then returning restores focus and the exact answer for this request.
        assert_eq!(session.pending().unwrap().id, request);
        assert_eq!(session.prompt.answer.read(cx).text, "回答🦀");
        assert!(session.prompt.answer.read(cx).focus.is_focused(w));
    });
}

fn question(
    cx: &mut TestAppContext,
) -> (
    Ui,
    UserRequestId,
    tokio::sync::mpsc::UnboundedReceiver<Command>,
) {
    let mut ui = Ui::new(cx);
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let request = ui.step(|desktop, _, cx| {
        ask_question(desktop, cx);
        let session = desktop.sessions.get_mut(&desktop.active.unwrap()).unwrap();
        session.tx = tx;
        session
            .prompt
            .answer
            .update(cx, |f, cx| f.set("回答🦀".into(), cx));
        session.pending().unwrap().id
    });
    (ui, request, rx)
}

#[cfg(debug_assertions)]
pub(super) fn toggle_composer(ui: &mut Ui) {
    let button = ui.cx.debug_bounds("expand-composer").unwrap();
    ui.cx.simulate_click(button.center(), Default::default());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn expanded_question_preserves_answer_and_escape_does_not_cancel(cx: &mut TestAppContext) {
    use crate::runtime::preferences::{Appearance, General};

    let (mut ui, request, mut rx) = question(cx);
    let compact = ui.session(|c, _, _| c.prompt.question.bounds().size);
    toggle_composer(&mut ui);
    ui.advance_frame(320);
    ui.session(|c, _, _| assert_eq!(c.prompt.question.bounds().size.width, compact.width));
    for appearance in [Appearance::Light, Appearance::Dark] {
        ui.cx.update(|_, cx| {
            cx.set_global(General {
                appearance,
                ..Default::default()
            })
        });
        for size in [
            crate::minimum_size(),
            gpui::size(px(1080.), px(760.)),
            gpui::size(px(1920.), px(1200.)),
        ] {
            ui.cx.simulate_resize(size);
            ui.session(|c, w, cx| {
                let question = c.prompt.question.bounds();
                let choices = c.prompt.options.bounds();
                let answer = c.prompt.answer.read(cx);
                assert!(
                    question.size.height > compact.height,
                    "{question:?} {compact:?}"
                );
                assert!(question.bottom() <= choices.top());
                assert!(choices.bottom() <= answer.bounds().top());
                assert!(
                    answer.bounds().size.height >= px(44.),
                    "expected two answer lines at {size:?}, got {:?}",
                    answer.bounds()
                );
                assert!(answer.bounds().bottom() < w.viewport_size().height);
                assert!(answer.focus.is_focused(w));
            });
        }
    }
    ui.cx.simulate_keystrokes("shift-enter x escape");
    ui.session(|c, _, cx| {
        assert!(!c.composer.expanded);
        assert_eq!(c.prompt.answer.read(cx).text, "回答🦀\nx");
        assert!(rx.try_recv().is_err());
    });
    toggle_composer(&mut ui);
    ui.cx.simulate_keystrokes("enter");
    ui.session(|c, _, _| assert!(!c.composer.expanded));
    assert!(
        matches!(rx.try_recv(), Ok(Command::Respond {request_id, ..}) if request_id == request)
    );
}

#[cfg(debug_assertions)]
#[gpui::test]
fn expanded_draft_clears_titlebar_and_keeps_cursor(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|c, _, _| c.frame.levels.provider.has_api_key = true);
    ui.cx.simulate_keystrokes("a b left");
    for size in [
        crate::minimum_size(),
        gpui::size(px(1080.), px(760.)),
        gpui::size(px(1920.), px(1200.)),
    ] {
        ui.cx.simulate_resize(size);
        let compact = ui.cx.debug_bounds("composer").unwrap();
        let anchor = ui.cx.debug_bounds("expand-composer").unwrap();
        let send = ui.cx.debug_bounds("send").unwrap();
        assert_eq!(anchor.size, send.size);
        assert_eq!(anchor.center().x, send.center().x);
        assert!(anchor.bottom() < send.top());
        let sidebar = ui.cx.debug_bounds("sidebar").unwrap();
        toggle_composer(&mut ui);
        ui.advance_frame(48);
        let moving = ui.cx.debug_bounds("composer").unwrap();
        assert!(moving.top() < compact.top(), "{moving:?} {compact:?}");
        let button = ui.cx.debug_bounds("expand-composer").unwrap();
        assert_eq!(button.right(), anchor.right());
        assert_eq!(
            button.center().x,
            ui.cx.debug_bounds("send").unwrap().center().x
        );
        assert_eq!(
            button.top() - ui.cx.debug_bounds("composer").unwrap().top(),
            anchor.top() - compact.top()
        );
        ui.advance_frame(300);
        ui.session(|c, _, cx| {
            let input = c.composer.draft.read(cx).bounds();
            assert!(input.top() >= px(crate::ui::HEADER));
            assert!(input.size.height > px(300.));
        });
        let card = ui.cx.debug_bounds("composer").unwrap();
        assert!(card.top() >= px(crate::ui::HEADER));
        assert!(card.top() < moving.top());
        for b in [moving, card] {
            assert_eq!(b.left(), compact.left());
            assert_eq!(b.size.width, compact.size.width);
            assert_eq!(b.bottom(), compact.bottom());
        }
        assert_eq!(ui.cx.debug_bounds("sidebar"), Some(sidebar));
        assert!(card.size.height >= size.height - px(140.));
        let toolbar = ui.cx.debug_bounds("format-bar").unwrap();
        assert!(toolbar.is_contained_within(&card));
        let button = ui.cx.debug_bounds("expand-composer").unwrap();
        assert_eq!(button.right(), anchor.right());
        assert_eq!(
            button.top() - ui.cx.debug_bounds("composer").unwrap().top(),
            anchor.top() - compact.top()
        );
        toggle_composer(&mut ui);
        ui.advance_frame(48);
        let closing = ui.cx.debug_bounds("composer").unwrap();
        assert!(card.top() < closing.top() && closing.top() < compact.top());
        assert_eq!(closing.bottom(), compact.bottom());
        ui.advance_frame(300);
        assert_eq!(ui.cx.debug_bounds("composer"), Some(compact));
    }
    toggle_composer(&mut ui);
    ui.advance_frame(300);
    ui.cx.simulate_keystrokes("shift-enter");
    toggle_composer(&mut ui);
    ui.advance_frame(190);
    let settling = ui.cx.debug_bounds("composer").unwrap();
    ui.advance_frame(150);
    let compact = ui.cx.debug_bounds("composer").unwrap();
    assert!(
        (settling.top() - compact.top()).abs() <= px(6.),
        "{settling:?} {compact:?}"
    );
    ui.cx.simulate_keystrokes("x");
    ui.session(|c, _, cx| {
        assert!(!c.composer.expanded);
        assert_eq!(c.composer.draft.read(cx).text, "a\nxb");
    });
}

#[gpui::test]
fn ime_composition_and_repeated_enter_submit_one_answer(cx: &mut TestAppContext) {
    // Given a pending answer whose emoji takes two UTF-16 code units.
    let (mut ui, request, mut rx) = question(cx);
    ui.step(|desktop, w, cx| {
        let id = desktop.active.unwrap();
        let answer = desktop.sessions[&id].prompt.answer.clone();

        assert!(answer.read(cx).focus.is_focused(w));

        // When Enter and Escape arrive during composition, the prompt stays open.
        answer.update(cx, |field, cx| {
            field.replace_and_mark_text_in_range(None, "zh", Some(2..2), w, cx);
            field.replace_and_mark_text_in_range(None, "zhong", Some(5..5), w, cx);
        });
        desktop.key(&key("enter"), w, cx);
        desktop.key(&key("escape"), w, cx);
        assert!(rx.try_recv().is_err());
        assert!(answer.read(cx).composing());
        answer.update(cx, |field, cx| {
            let redo = if cfg!(target_os = "macos") {
                "cmd-shift-z"
            } else {
                "ctrl-y"
            };
            assert_eq!(field.marked_text_range(w, cx), Some(4..9));
            field.replace_text_in_range(None, "中文", w, cx);
            field.key(&key(UNDO), w, cx);
            assert_eq!(field.text, "回答🦀");
            assert!(!field.composing());
            field.replace_and_mark_text_in_range(None, "qu", None, w, cx);
            field.replace_text_in_range(None, "", w, cx);
            field.key(&key(redo), w, cx);
            field.key(&key("shift-left"), w, cx);
            field.key(&key("shift-left"), w, cx);
            // Exercise paste without touching the user's system clipboard.
            field.paste("多行\r\n回答", w, cx);
            assert_eq!(field.text, "回答🦀多行\n回答");
            field.key(&key(UNDO), w, cx);
            let selection = field.selected_text_range(false, w, cx).unwrap();
            assert_eq!(field.text, "回答🦀中文");
            assert!(selection.reversed);
            assert_eq!(selection.range, (4..6));
            field.key(&key("right"), w, cx);
            field.key(&key("shift-enter"), w, cx);
            assert_eq!(field.text, "回答🦀中文\n");
            field.replace_and_mark_text_in_range(None, "新行", None, w, cx);
            field.unmark_text(w, cx);
            if cfg!(target_os = "macos") {
                field.key(&key("cmd-backspace"), w, cx);
                assert_eq!(field.text, "回答🦀中文\n");
                field.key(&key(UNDO), w, cx);
            }
            assert_eq!(field.text, "回答🦀中文\n新行");
            field.key(&key(UNDO), w, cx);
            field.key(&key(UNDO), w, cx);
            assert_eq!(field.text, "回答🦀中文");
        });

        // Then a repeated Enter submits the committed text exactly once.
        desktop.key(&key("enter"), w, cx);
        desktop.key(&key("enter"), w, cx);
        let session = desktop.sessions.get_mut(&id).unwrap();
        let Ok(Command::Respond {
            request_id,
            response: UserResponse::Answer(AnswerResponse::Answered { answer: text }),
        }) = rx.try_recv()
        else {
            panic!("expected a response command");
        };
        assert_eq!(request_id, request);
        assert_eq!(text, "回答🦀中文");
        assert!(rx.try_recv().is_err());
        assert!(session.pending().is_none());
        // The same ID after an acknowledgement means the answer wasn't accepted.
        let mut frame = session.frame.clone();
        frame.commands_processed += 1;
        session.update(frame, cx);
        assert_eq!(session.pending().unwrap().id, request);
        assert_eq!(answer.read(cx).text, "回答🦀中文");
    });
}

#[gpui::test]
fn composing_a_search_never_submits_or_clears_the_pending_answer(cx: &mut TestAppContext) {
    let (mut ui, request, mut rx) = question(cx);
    ui.cx.simulate_keystrokes("secondary-f");
    ui.step(|d, w, cx| {
        let search = d.sidebar.search.clone();
        assert!(search.read(cx).focus.is_focused(w));
        search.update(cx, |f, cx| {
            f.replace_and_mark_text_in_range(None, "ne", Some(2..2), w, cx);
        });
        // Enter would start a new session if the search handled the IME keys.
        assert_eq!(d.search_actions(cx), [Key::New]);
        for stroke in ["down", "enter", "escape"] {
            d.key(&key(stroke), w, cx);
            assert!(d.sidebar.filtering && search.read(cx).composing());
            assert!(d.sidebar.search_target.is_none());
        }
        search.update(cx, |f, cx| f.replace_text_in_range(None, "呢", w, cx));
        assert_eq!(search.read(cx).text, "呢");
    });
    ui.cx.simulate_keystrokes("escape");
    ui.step(|d, w, cx| {
        assert!(!d.sidebar.filtering);
        let answer = d.active_session().unwrap().prompt.answer.read(cx);
        assert!(answer.focus.is_focused(w));
        assert_eq!(answer.text, "回答🦀");
    });
    assert!(rx.is_empty());
    ui.cx.simulate_keystrokes("enter");
    assert!(matches!(rx.try_recv(), Ok(Command::Respond {
        request_id,
        response: UserResponse::Answer(AnswerResponse::Answered { answer }),
    }) if request_id == request && answer == "回答🦀"));
    assert!(rx.is_empty());
}

#[gpui::test]
fn approval_requires_an_explicit_choice(cx: &mut TestAppContext) {
    // Given a previous question with an unsent answer.
    let (mut ui, _, mut rx) = question(cx);
    ui.step(|desktop, w, cx| {
        let id = desktop.active.unwrap();
        let session = desktop.sessions.get_mut(&id).unwrap();
        let answer = session.prompt.answer.clone();

        // When a new approval replaces the question, Enter alone cannot approve it.
        let approval = UserRequestId::next();
        let mut frame = session.frame.clone();
        frame.pending = crate::model::Prompt::from_event(oven_app::AgentEvent::Tool(
            oven_app::ToolEvent::ApprovalRequested {
                spec: None,
                request_id: approval,
                call_id: oven_app::ToolCallId::next(),
                name: "example".into(),
                view: oven_app::ToolView::named("example"),
            },
        ));
        session.update(frame, cx);
        answer.update(cx, |field, cx| field.key(&key(UNDO), w, cx));
        assert!(answer.read(cx).text.is_empty());
        desktop.key(&key("enter"), w, cx);
        assert!(rx.try_recv().is_err());
        desktop.key(&key("up"), w, cx);
        desktop.key(&key("enter"), w, cx);
        let Ok(Command::Respond {
            request_id,
            response: UserResponse::Approval(oven_app::ApprovalDecision::Approved),
        }) = rx.try_recv()
        else {
            panic!("expected a response command");
        };
        // Then the explicit selection produces exactly one approval.
        assert_eq!(request_id, approval);
        assert!(rx.try_recv().is_err());
    });
}

#[gpui::test]
fn escape_closes_search_and_panel_before_cancelling_once(cx: &mut TestAppContext) {
    // Given a running turn with search over the files panel.
    let mut ui = Ui::new(cx);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    ui.step(|desktop, w, cx| {
        let id = desktop.active.unwrap();
        let session = desktop.sessions.get_mut(&id).unwrap();
        session.tx = tx;
        let mut frame = session.frame.clone();
        frame.levels.phase = AppPhase::Running {
            turn_id: TurnId::next(),
        };
        session.update(frame, cx);
        let turn = session.frame.levels.phase.turn_id();
        session.switch_panel(Panel::Files);
        desktop.sidebar.filtering = true;
        // When Escape is pressed, search and the files panel close first.
        desktop.key(&key("escape"), w, cx);
        assert!(!desktop.sidebar.filtering);
        assert_eq!(desktop.sessions[&id].panel(), Panel::Files);
        desktop.key(&key("escape"), w, cx);
        assert_eq!(desktop.sessions[&id].panel(), Panel::Session);
        assert!(rx.try_recv().is_err());
        desktop.key(&key("escape"), w, cx);
        desktop.key(&key("escape"), w, cx);
        // Then even repeated Escape sends only one cancellation for this turn.
        assert!(matches!(rx.try_recv(), Ok(Command::Cancel { turn_id }) if Some(turn_id) == turn));
        assert!(rx.try_recv().is_err());
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn error_banner_fits_the_message_and_keeps_actions_visible(cx: &mut TestAppContext) {
    use crate::runtime::preferences::{Appearance, General};
    let mut ui = Ui::new(cx);
    for (viewport, appearance) in [
        (crate::minimum_size(), Appearance::Light),
        (gpui::size(px(1080.), px(760.)), Appearance::Dark),
    ] {
        ui.cx.simulate_resize(viewport);
        ui.step(|d, _, cx| {
            cx.global_mut::<General>().appearance = appearance;
            d.lang = Locale::Zh;
            cx.set_global(d.lang);
        });
        ui.session(|s, _, _| s.local_error(Key::CredentialRejected));
        let short = ui.cx.debug_bounds("global-toast").unwrap();
        assert!((short.center().x - viewport.width / 2.).abs() <= px(1.));
        let copy = ui.cx.debug_bounds("copy-issue").unwrap();
        ui.cx.simulate_click(copy.center(), Default::default());
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            Locale::Zh.get(Key::CredentialRejected)
        );
        ui.session(|s, _, _| s.local_error("请在设置中更新 API 密钥后重试。".repeat(20)));
        let long = ui.cx.debug_bounds("global-toast").unwrap();
        assert!(short.size.width < long.size.width);
        assert!(long.size.width <= px(540.));
        assert!(short.size.height < long.size.height);
        let dismiss = ui.cx.debug_bounds("dismiss-error").unwrap();
        assert!(dismiss.right() <= long.right());
        ui.cx.simulate_click(dismiss.center(), Default::default());
        assert!(ui.cx.debug_bounds("global-toast").is_none());
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn copying_an_error_keeps_the_banner_and_actions_visible(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let details = "模拟错误详情\n".repeat(60);
    ui.step(|s, _, _| {
        s.error = Some(
            crate::i18n::Caption::Diagnostic(Key::HistoryFailed, details.as_str().into()).into(),
        )
    });
    let copy = ui.cx.debug_bounds("copy-open-error").unwrap();
    ui.cx.simulate_click(copy.center(), Default::default());
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), details);
    let feedback = ui.cx.debug_bounds("copied-toast").unwrap();
    let banner = ui.cx.debug_bounds("global-toast").unwrap();
    assert!(banner.size.width < px(540.));
    assert!(feedback.bottom() <= banner.top());
    ui.advance_frame(1600);
    assert!(ui.cx.debug_bounds("copied-toast").is_none());
    assert_eq!(ui.cx.debug_bounds("copy-open-error").unwrap(), copy);
}
