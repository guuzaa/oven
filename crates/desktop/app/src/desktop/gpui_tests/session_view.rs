use super::*;

#[cfg(debug_assertions)]
mod followups;
#[cfg(debug_assertions)]
mod sending;

#[gpui::test]
fn page_boundaries_survive_streaming_and_replay(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|session, _, cx| {
        let mut frame = session.frame.clone();
        let input = Block::user("inspect");
        let tool = Arc::new(Block::new(BlockKind::Tool("read".into()), "file"));
        let mut first = Block::new(BlockKind::Assistant, "Result");
        first.message_index = Some(2);
        let body = format!(
            "|x|\n|---|\n{}\n```rs\nlet n = 1;\n```",
            "|value|\n".repeat(160)
        );
        let mut last = Block::new(BlockKind::Assistant, body.clone());
        last.message_index = Some(2);
        Arc::make_mut(&mut frame.history).blocks = vec![input, tool];
        frame.live = vec![Arc::new(first), Arc::new(last)];
        let shape = |frame: &crate::model::Frame| {
            frame
                .pages()
                .map(|p| (p.start, p.is_input(), p.len(), p.last_reply()))
                .collect::<Vec<_>>()
        };
        let expected = [(0, true, 1, None), (1, false, 3, Some(2))];
        assert_eq!(shape(&frame), expected);
        session.update(frame.clone(), cx);
        assert!(session.activity.len() > 4);
        Arc::make_mut(&mut frame.history)
            .blocks
            .append(&mut frame.live);
        session.update(frame, cx);
        let blocks = &session.frame.history.blocks;
        assert_eq!(shape(&session.frame), expected);
        assert_eq!(
            crate::model::Page::answer_source(blocks, 3),
            format!("Result\n\n{body}")
        );
        assert!(session.activity.len() > 4);
        assert_eq!(session.list.item_count(), session.activity.len());
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn folded_questions_keep_each_decision_and_expand_to_the_original(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_accessibility_activation();
    ui.cx.simulate_resize(gpui::size(px(1080.), px(760.)));
    ui.update_frame(|frame| {
        let options = questions::formats(2).options;
        Arc::make_mut(&mut frame.history).blocks = vec![
            Block::user("Export"),
            Arc::new(Block::new(BlockKind::Question(options), "Format?")),
            Arc::new(Block::new(BlockKind::Reply, "HTML")),
            Arc::new(Block::new(BlockKind::Question(vec![]), "Details?")),
            Arc::new(Block::new(BlockKind::Reply, "Include code\nKeep all links")),
            Arc::new(Block::new(BlockKind::Question(vec![]), "Other requests?")),
            Arc::new(Block::new(BlockKind::Skipped, "")),
            Block::assistant("Done"),
        ];
    });
    let tree = fixture::a11y_tree(&mut ui.cx);
    let labels = fixture::a11y_labels(&tree);
    for label in [
        "Selected HTML · Format?",
        "Answered Include code… · Details?",
        "Question skipped · Other requests?",
    ] {
        assert!(labels.contains(&label), "{label}: {labels:?}");
    }
    ui.click("decision-4");
    assert!(!ui.visible("decision-4"));
    ui.session(|session, _, _| {
        assert_eq!(session.activity.item(5), Item::Block(4));
        assert_eq!(
            session.frame.history.blocks[4].body,
            "Include code\nKeep all links"
        );
        assert_eq!(session.activity.turns.len(), 1);
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn activity_bridges_submission_and_first_delta(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.update_frame(|frame| {
        Arc::make_mut(&mut frame.history).blocks = vec![Block::user("Hi")];
        frame.awaiting_turn = true;
    });
    let waiting = ui.bounds("waiting-for-reply");
    assert!(waiting.top() >= ui.bounds("user-bubble-0").bottom());
    assert!(waiting.bottom() < ui.bounds("composer").top());
    ui.assert_visible(&["process-shimmer", "process-cycle"]);
    for phase in [
        AppPhase::Preparing,
        AppPhase::Running {
            turn_id: TurnId::next(),
        },
    ] {
        ui.update_frame(|frame| {
            frame.levels.phase = phase;
            frame.awaiting_turn = false;
        });
        assert_eq!(ui.cx.debug_bounds("waiting-for-reply"), Some(waiting));
    }
    ui.update_frame(|frame| {
        let mut reply = Block::new(BlockKind::Assistant, "你👩‍💻好");
        reply.running = true;
        frame.live.push(Arc::new(reply));
    });
    assert!(!ui.visible("waiting-for-reply"));
    assert!(ui.visible("text-1-0-0"));
    ui.session(|session, _, cx| {
        let mut frame = session.frame.clone();
        frame.live.clear();
        session.update(frame.clone(), cx);
        assert_eq!(session.list.item_count(), 2);
        frame.levels.phase = AppPhase::Idle;
        session.update(frame, cx);
        assert_eq!(session.list.item_count(), 1);
    });
    assert!(!ui.visible("waiting-for-reply"));
}

fn start_streaming(session: &mut Session, cx: &mut Context<Desktop>) {
    let mut frame = session.frame.clone();
    frame.start_turn();
    frame.levels.todos.items = vec![oven_app::TodoItem {
        id: "review".into(),
        content: "检查项目".into(),
        status: oven_app::TodoStatus::InProgress,
    }];
    Arc::make_mut(&mut frame.history).blocks =
        vec![Block::user("检查项目 日本語 한국어 Oven ".repeat(5))];
    let mut thought = Block::new(BlockKind::Thinking(None), "检查输入\n读取文件");
    thought.running = true;
    frame.live = vec![Arc::new(thought)];
    session.update(frame, cx);
}

fn check_model_menu(
    desktop: &mut Desktop,
    active: LocalSessionId,
    bounds: gpui::Bounds<gpui::Pixels>,
    w: &mut Window,
    cx: &mut Context<Desktop>,
) -> bool {
    let session = &desktop.sessions[&active];
    let search = session.model.read(cx);
    if session.panel() != Panel::Session
        || session.draft(cx).bounds() != bounds
        || !search.focus.is_focused(w)
        || search.bounds().top() < px(0.)
        || search.bounds().size.width < px(80.)
        || session.model_scroll.bounds().size.height <= px(0.)
    {
        return false;
    }
    desktop.key(&key("escape"), w, cx);
    let session = &desktop.sessions[&active];
    if session.model_menu || session.draft(cx).text != "/plug" {
        return false;
    }
    session.draft(cx).focus.clone().focus(w, cx);
    true
}

fn check_commands(
    desktop: &mut Desktop,
    id: LocalSessionId,
    w: &mut Window,
    cx: &mut Context<Desktop>,
) -> bool {
    let draft = desktop.sessions[&id].composer.draft.clone();
    desktop.mention_key(&key("down"), w, cx);
    if desktop.sessions[&id].composer.command_cursor != Some(0) {
        return false;
    }
    desktop.mention_key(&key("tab"), w, cx);
    if draft.read(cx).text != "/plugins " {
        return false;
    }
    draft.update(cx, |f, cx| f.key(&key(UNDO), w, cx));
    if draft.read(cx).text != "/plug" {
        return false;
    }
    desktop.mention_key(&key("escape"), w, cx);
    if !desktop.sessions[&id]
        .command_suggestions(desktop.lang, cx)
        .is_empty()
    {
        return false;
    }
    draft.update(cx, |f, cx| f.set(String::new(), cx));
    true
}

#[gpui::test]
fn mode_and_model_pickers_keep_the_draft_in_place(cx: &mut TestAppContext) {
    // Given an unfinished slash command.
    let mut ui = Ui::new(cx);
    ui.step(|desktop, _, cx| {
        let session = desktop.active_session_mut().unwrap();
        session.set_draft("/plug", cx);
        desktop.refocus = true;
    });
    // When the mode picker opens above a slash command.
    let bounds = ui.step(|desktop, _, cx| {
        let session = desktop.active_session_mut().unwrap();
        let bounds = session.draft(cx).bounds();
        assert!(bounds.size.height > px(0.) && bounds.size.height < px(112.));
        session.mode_cursor = Some(0);
        desktop.refocus = true;
        bounds
    });
    ui.step(|desktop, w, cx| {
        let session = desktop.active_session_mut().unwrap();
        // Then navigation and switching pickers leave the draft in place.
        assert_eq!(session.draft(cx).bounds(), bounds);
        let menu = session.mode_scroll.bounds();
        assert!(menu.size.height > px(0.));
        assert!(menu.top() >= px(0.));
        assert!(menu.bottom() <= bounds.top());
        desktop.key(&key("up"), w, cx);
    });
    ui.step(|desktop, _, cx| {
        let session = desktop.active_session_mut().unwrap();
        let last = session.frame.modes.len().checked_sub(1).unwrap();
        assert_eq!(session.mode_cursor, Some(last));
        assert_eq!(session.mode_scroll.bottom_item(), last);
        assert_eq!(session.draft(cx).bounds(), bounds);
        session.open_model_menu(cx);
        desktop.refocus = true;
    });
    ui.step(|desktop, w, cx| {
        let active = desktop.active.unwrap();
        assert!(check_model_menu(desktop, active, bounds, w, cx));
        assert!(check_commands(desktop, active, w, cx));
    });
}

pub(super) fn expand_activity(ui: &mut Ui) {
    // Given a streaming reply with a single-line reasoning preview.
    ui.session(|session, _, cx| {
        start_streaming(session, cx);
    });
    // When the reply completes with a thought and a tool call.
    let reply = "## 概要\n\n已读取 **README.md**。\n\n```rust\nlet x = 1;\n```\n\n|文件|数量|\n|---|---:|\n|`README.md`|1|";
    ui.session(|session, _, cx| {
        let bounds = session.list.bounds_for_item(1).unwrap();
        assert_eq!(bounds.size.height, px(40.));
        assert!(session.list.bounds_for_item(0).unwrap().size.height > px(32.));
        let mut frame = session.frame.clone();
        frame.levels.phase = AppPhase::Idle;
        let mut thought = frame.live.pop().unwrap();
        Arc::make_mut(&mut thought).running = false;
        Arc::make_mut(&mut frame.history).blocks.extend([
            thought,
            Arc::new(Block::new(BlockKind::Tool("Read README.md".into()), "Oven")),
            Block::assistant(reply),
        ]);
        session.update(frame, cx);
        session.scroll_to(0, px(0.));
    });
    // Then the group starts folded and expands to show both rows.
    ui.session(|session, _, _| {
        session.list.bounds_for_item(2).unwrap();
        let Item::Summary {
            first,
            thoughts: 1,
            tools: 1,
            open: false,
            ..
        } = session.activity.item(1)
        else {
            panic!("unexpected view state");
        };
        assert_eq!(session.list.item_count(), 3);
        assert!(session.list.bounds_for_item(0).unwrap().size.height >= px(90.));
        session
            .activity
            .toggle(first, &session.frame.history.blocks, &session.list);
        session.list.scroll_to_end();
    });
    ui.session(|session, _, _| {
        session.list.bounds_for_item(4).unwrap();
        assert_eq!(session.list.item_count(), 5);
        assert!(matches!(
            session.activity.item(1),
            Item::Summary { open: true, .. }
        ));
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn expanding_saved_activity_keeps_the_thought_above_the_reply(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.update_frame(|frame| {
        let mut user = Block::new(BlockKind::User, "Question");
        user.timestamp_ms = Some(1000);
        let mut answer = Block::new(BlockKind::Assistant, "Answer");
        answer.timestamp_ms = Some(6400);
        answer.message_index = Some(1);
        let mut thought = Block::new(BlockKind::Thinking(Some(1400)), "Plan");
        thought.message_index = Some(1);
        Arc::make_mut(&mut frame.history).blocks = [user, answer, thought].map(Arc::new).into();
    });
    let summary = ui.bounds("process-toggle");
    assert!(!ui.visible("activity-toggle"));
    ui.cx.simulate_click(summary.center(), Default::default());
    let thought = ui.bounds("activity-toggle");
    let answer = ui.bounds("text-1-0-0");
    assert!(summary.bottom() <= thought.top());
    assert!(thought.bottom() <= answer.top());
    ui.cx.simulate_click(summary.center(), Default::default());
    assert!(!ui.visible("activity-toggle"));
    assert!(ui.visible("text-1-0-0"));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn activity_shows_elapsed_time_even_if_a_tool_failed(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    for (failed, status, end, selector) in [
        (false, None, Some(2500), "process-title-Worked for 1.5s"),
        (true, None, Some(3000), "process-title-Worked for 2s"),
        (
            true,
            Some(Key::TraceRejected),
            Some(3000),
            "process-title-Worked for 2s",
        ),
        (
            true,
            Some(Key::Stopped),
            Some(3000),
            "process-title-Worked for 2s",
        ),
        (true, None, None, "process-title-Activity"),
    ] {
        ui.update_frame(|frame| {
            let mut user = Block::new(BlockKind::User, "Check the project");
            user.timestamp_ms = Some(1000);
            let mut tool = Block::new(BlockKind::Tool("read".into()), "output");
            tool.failed = failed;
            tool.tool_status = status;
            tool.timestamp_ms = end;
            Arc::make_mut(&mut frame.history).blocks = vec![Arc::new(user), Arc::new(tool)];
        });
        assert!(ui.visible(selector), "{selector}");
        if end.is_some() {
            assert!(ui.visible("branch-right"));
            assert!(!ui.visible("activity-icon"));
        }
        if failed {
            let summary = ui.bounds("process-toggle");
            ui.cx.simulate_click(summary.center(), Default::default());
            assert!(ui.visible("activity-status"));
            ui.cx.simulate_click(summary.center(), Default::default());
        }
    }
}

// This alignment check needs GPUI's debug-only element bounds.
#[cfg(debug_assertions)]
#[gpui::test]
fn live_thought_aligns_with_previous_activity(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|session, _, cx| {
        start_streaming(session, cx);
    });
    assert!(!ui.visible("activity-guide"));
    let standalone = ui.bounds("thought-icon");
    ui.update_frame(|frame| {
        frame.live.insert(
            0,
            Arc::new(Block::new(BlockKind::Thinking(Some(100)), "done")),
        );
    });
    let group = ui.bounds("process-toggle");
    assert!(!ui.visible("activity-toggle"));
    ui.cx.simulate_click(group.center(), Default::default());
    let icon = ui.bounds("thought-icon");
    let toggle = ui.bounds("activity-toggle");
    let end = ui.bounds("activity-tree-end");
    assert!(standalone.left() < icon.left());
    assert_eq!(end.bottom(), icon.center().y);
    assert_eq!(icon.left(), toggle.left() + px(8.));
    assert_eq!(icon.size, gpui::size(px(15.), px(15.)));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn only_current_process_animates(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|session, _, cx| {
        start_streaming(session, cx);
        let mut frame = session.frame.clone();
        Arc::make_mut(&mut frame.live[0]).running = false;
        let mut tool = Block::new(BlockKind::Tool("read".into()), "");
        tool.running = true;
        frame.live.push(Arc::new(tool));
        session.update(frame, cx);
    });
    let summary = ui.bounds("process-toggle");
    assert!(ui.visible("process-shimmer"));
    let icon = ui.bounds("process-cycle");
    assert_eq!(ui.cx.debug_bounds("process-layers"), Some(icon));
    let cycle = [
        "process-layers",
        "process-search",
        "process-cpu",
        "process-briefcase",
        "process-layers",
    ];
    // Sample halfway through each transition and each hold.
    ui.advance_frame(480);
    for &[current, next] in cycle.array_windows() {
        ui.advance_frame(600);
        assert_eq!(ui.cx.debug_bounds(current), Some(icon));
        assert_eq!(ui.cx.debug_bounds(next), Some(icon));
        ui.advance_frame(600);
        assert!(!ui.visible(current));
        assert_eq!(ui.cx.debug_bounds(next), Some(icon));
        assert_eq!(ui.cx.debug_bounds("process-toggle"), Some(summary));
    }
    ui.hover_for(summary.center(), 40);
    assert_eq!(ui.cx.debug_bounds("process-cycle"), Some(icon));
    assert_eq!(ui.cx.debug_bounds("activity-down"), Some(icon));
    ui.advance_frame(120);
    assert!(!ui.visible("process-cycle"));
    assert_eq!(ui.cx.debug_bounds("activity-down"), Some(icon));
    let outside = summary.bottom_right() + gpui::point(px(1.), px(1.));
    ui.hover_for(outside, 160);
    assert_eq!(ui.cx.debug_bounds("process-cycle"), Some(icon));
    ui.step(|_, _, cx| cx.set_reduce_motion(true));
    ui.advance_frame(1200);
    assert_eq!(ui.cx.debug_bounds("process-layers"), Some(icon));
    assert!(!ui.visible("process-search"));
    ui.hover(summary.center());
    assert_eq!(ui.cx.debug_bounds("activity-down"), Some(icon));
    assert!(!ui.visible("process-cycle"));
    ui.hover(outside);
    assert_eq!(ui.cx.debug_bounds("process-layers"), Some(icon));
    assert!(!ui.visible("activity-down"));
    ui.step(|_, _, cx| cx.set_reduce_motion(false));
    // A failed step does not stop the animation while the turn is still active.
    ui.update_frame(|frame| {
        let tool = Arc::make_mut(&mut frame.live[1]);
        tool.running = false;
        tool.failed = true;
    });
    assert_eq!(ui.cx.debug_bounds("process-cycle"), Some(icon));
    ui.update_frame(|frame| {
        frame.live.push(Block::assistant("done"));
    });
    ui.assert_hidden(&["process-shimmer", "process-cycle"]);
    assert_eq!(ui.cx.debug_bounds("activity-icon"), Some(icon));
}

#[gpui::test]
fn live_steps_stop_at_text_and_prompt_boundaries(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|session, _, cx| {
        use BlockKind::*;
        let mut frame = session.frame.clone();
        frame.live = [User, Thinking(None), Tool("read".into()), Assistant,
            Tool("check".into()), User, Thinking(None), Tool("test".into()), Assistant]
            .map(|kind| Arc::new(Block::new(kind, "text"))).into();
        session.update(frame, cx);
        assert_eq!(session.list.item_count(), 7);
        for (position, raw) in [(1, 1), (3, 4), (5, 6)] {
            assert!(matches!(session.activity.item(position), Item::Summary { first, open: false, .. } if first == raw));
        }
        session.activity.refresh_live(&session.frame, &session.list, Some(1));
        assert_eq!(session.activity.item(2), Item::Block(1));
        assert_eq!(session.activity.item(3), Item::Block(2));
        assert_eq!(session.activity.item(4), Item::Block(3));
        assert!(matches!(session.activity.item(5), Item::Summary { open: false, .. }));
        let mut frame = session.frame.clone();
        Arc::make_mut(&mut frame.live[2]).failed = true;
        session.update(frame, cx);
        assert!(matches!(session.activity.item(1), Item::Summary { open: true, failed: 1, .. }));
    });
}

#[gpui::test]
fn streaming_thought_folds_with_the_tool_and_expands(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    expand_activity(&mut ui);
}

#[gpui::test]
fn long_multilingual_draft_reveals_its_last_line(cx: &mut TestAppContext) {
    // Given a focused composer at minimum window size.
    let mut ui = Ui::new(cx);

    // When a multilingual draft wraps onto hundreds of lines.
    ui.edit_draft(|field, _, cx| {
        field.set(
            "检查这段代码。日本語 한국어 Cafe 🦀 A message from the user.\n".repeat(500),
            cx,
        );
    });
    ui.cx.update(|w, _| w.refresh());

    // Then the composer stays capped and the final caret is visible.
    ui.edit_draft(|field, w, cx| {
        let end = field.text.encode_utf16().count();
        let bounds = field.bounds();
        assert_eq!(bounds.size.height, px(112.));
        let caret = field.bounds_for_range(end..end, bounds, w, cx).unwrap();
        assert!(caret.top() >= bounds.top());
        assert!(caret.bottom() <= bounds.bottom() + px(1.));
    });
}

#[cfg(debug_assertions)]
fn forge_plugin() -> oven_app::PluginInfo {
    oven_app::PluginInfo {
        id: "forge".into(),
        description: "Plan and verify a goal".into(),
        origin: "/plugins/forge".into(),
        digest: "0123456789abcdef".into(),
        capabilities: vec!["command".into()],
        generation: Some(1),
        commands: vec![("forge".into(), "Plan and verify a goal".into())],
        panels: vec![],
        subcommands: vec![],
        tools: vec![],
        hooks: vec![],
        error: None,
    }
}

// GPUI records debug selectors only in debug builds.
#[cfg(debug_assertions)]
#[gpui::test]
fn plugin_settings_show_summary_without_session_inspector(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.update_frame(|frame| {
        frame.plugins = Arc::new(vec![forge_plugin()]);
        frame.plugin_review = Some(Arc::new(oven_app::PluginReview {
            display_only: false,
            text: "const manifest = {};\n".repeat(100),
            action: Some("disable forge".into()),
        }));
    });
    ui.show_settings(Section::Plugins);
    ui.step(|_, _, _| {});
    assert!(ui.visible("plugin-description"));
    assert!(!ui.visible("plugin-inspector"));

    // An inspection explicitly requested in session still belongs to session.
    ui.step(|d, _, cx| d.close_settings(cx));
    ui.step(|_, _, _| {});
    assert!(ui.visible("plugin-inspector"));
    assert!(!ui.visible("plugin-description"));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn plugin_settings_inspect_opens_session_without_approval(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let mut rx = ui.capture_commands(|session, _, cx| {
        let mut frame = session.frame.clone();
        let mut plugin = forge_plugin();
        plugin.generation = None;
        frame.plugins = Arc::new(vec![plugin]);
        session.update(frame, cx);
    });
    ui.show_settings(Section::Plugins);
    ui.step(|_, _, _| {});
    let inspect = ui.bounds("inspect-plugin");
    ui.cx.simulate_click(inspect.center(), Default::default());
    ui.step(|d, _, _| assert!(!d.preferences.open));
    fixture::assert_slash(&mut rx, "plugins", "inspect forge");
    assert!(rx.try_recv().is_err());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn plugin_settings_only_confirm_disable(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    ui.session(|session, _, _| session.tx = tx);
    ui.show_settings(Section::Plugins);
    for (enabled, selector, expected) in [
        (false, "plugin-on", "enable forge 0123456789ab"),
        (true, "plugin-off", "disable forge"),
    ] {
        ui.update_frame(|frame| {
            let mut plugin = forge_plugin();
            if !enabled {
                plugin.generation = None;
                plugin.commands.clear();
            }
            frame.plugins = Arc::new(vec![plugin]);
        });
        ui.step(|_, _, _| {});
        assert!(ui.visible("plugin-description"));
        let button = ui.bounds(selector);
        if enabled {
            ui.cx.simulate_click(button.center(), Default::default());
            assert!(cx.has_pending_prompt());
            cx.simulate_prompt_answer("Cancel");
            ui.cx.run_until_parked();
            assert!(rx.try_recv().is_err());
        }
        ui.cx.simulate_click(button.center(), Default::default());
        if enabled {
            assert!(rx.try_recv().is_err());
            cx.simulate_prompt_answer("Disable");
            ui.cx.run_until_parked();
        }
        let Command::Submit {
            input: oven_app::Input::Slash { name, args },
        } = rx.try_recv().unwrap()
        else {
            panic!("expected plugin command");
        };
        assert_eq!(name, "plugins");
        assert_eq!(args, expected);
        assert!(!cx.has_pending_prompt());
        assert!(!ui.visible("plugin-inspector"));
    }
}

#[gpui::test]
fn streaming_updates_preserve_mode_and_model_pickers(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let mut rx = ui.capture_commands(|session, _, cx| {
        session.frame.levels.provider.has_api_key = true;
        start_streaming(session, cx);
    });
    ui.step(|_, _, _| {});
    for selector in ["mode", "model"] {
        #[cfg(debug_assertions)]
        {
            ui.click(selector);
            if selector == "mode" {
                ui.click("permission-modes");
            }
        }
        #[cfg(not(debug_assertions))]
        if selector == "mode" {
            ui.session(|session, _, _| session.mode_cursor = Some(0));
        } else {
            ui.cx.simulate_keystrokes("secondary-l");
        }
        ui.session(|session, _, cx| {
            session.update(session.frame.clone(), cx);
            if selector == "mode" {
                assert!(session.mode_cursor.is_some());
                session.select_mode(oven_app::AgentMode::Ptc);
            } else {
                assert!(session.model_menu);
                session.select_model("openai/next".into());
            }
        });
    }
    assert!(matches!(
        rx.try_recv(),
        Ok(Command::SetMode {
            mode: oven_app::AgentMode::Ptc
        })
    ));
    fixture::assert_slash(&mut rx, "model", "openai/next");
}

#[gpui::test]
fn stopping_a_reply_with_escape_keeps_the_unsent_draft(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let turn = ui.session(|session, _, cx| {
        session.tx = tx;
        session.frame.levels.provider.has_api_key = true;
        start_streaming(session, cx);
        session.set_draft("save for later", cx);
        assert_eq!(session.message_action(cx), Some((Key::Send, true)));
        session.frame.levels.phase.turn_id().unwrap()
    });
    ui.cx.simulate_keystrokes("escape");
    assert!(matches!(rx.try_recv(), Ok(Command::Cancel { turn_id }) if turn_id == turn));
    ui.cx.simulate_keystrokes("escape");
    assert!(rx.try_recv().is_err());
    ui.session(|session, _, cx| assert_eq!(session.draft(cx).text, "save for later"));
}

#[gpui::test]
fn streaming_followups_share_one_button_and_queue_for_next_turn(cx: &mut TestAppContext) {
    use oven_app::{Delivery, Input, InputId};
    let mut ui = Ui::new(cx);
    #[cfg(debug_assertions)]
    let send_size = ui.bounds("send").size;
    let mut rx = ui.capture_commands(|session, _, cx| {
        session.frame.levels.provider.has_api_key = true;
        start_streaming(session, cx);
    });
    for text in ["first", "second"] {
        #[cfg(debug_assertions)]
        {
            ui.step(|_, _, _| {});
            assert!(ui.visible("cancel"));
            ui.assert_hidden(&["send", "queue-stop-hint"]);
        }
        ui.session(|session, _, cx| {
            session.set_draft(text, cx);
        });
        #[cfg(debug_assertions)]
        {
            ui.step(|_, _, _| {});
            ui.assert_hidden(&["cancel", "queue-stop-hint"]);
            let send = ui.bounds("send");
            assert_eq!(send.size, send_size);
            if text == "first" {
                ui.cx.simulate_click(send.center(), Default::default());
            } else {
                ui.step(|d, w, cx| d.key(&key("enter"), w, cx));
            }
        }
        #[cfg(not(debug_assertions))]
        ui.step(|d, w, cx| d.key(&key("enter"), w, cx));
        assert!(matches!(rx.try_recv(), Ok(Command::Schedule {
            input: Input::Chat(sent), delivery: Delivery::NextTurn
        }) if sent == text));
    }
    let id = InputId::next();
    ui.session(|session, _, cx| {
        assert!(session.draft(cx).text.is_empty());
        let mut frame = session.frame.clone();
        frame.commands_processed += 2;
        frame.queued_inputs = Arc::new(vec![fixture::deferred(
            id,
            "待发送的消息".repeat(100),
            Some(Delivery::NextTurn),
        )]);
        session.update(frame, cx);
    });
    #[cfg(debug_assertions)]
    {
        let remove = ui.bounds("unqueue-0");
        let label = ui.bounds("waiting-message-0");
        let clock = ui.bounds("waiting-clock-0");
        assert!(clock.right() <= remove.left() && remove.is_contained_within(&label));
        assert!(label.bottom() <= ui.bounds("composer").top());
        ui.cx.simulate_click(remove.center(), Default::default());
        assert!(matches!(rx.try_recv(), Ok(Command::Withdraw { id: removed }) if removed == id));
        ui.session(|session, _, cx| {
            let mut frame = session.frame.clone();
            frame.levels.session.read_only = true;
            session.update(frame, cx);
        });
        assert!(ui.visible("waiting-clock-0"));
        ui.assert_hidden(&["unqueue-0", "deliver-now-0"]);
    }
    ui.session(|session, _, cx| {
        session.set_draft("unsent", cx);
        let mut frame = session.frame.clone();
        frame.levels.phase = AppPhase::Idle;
        frame.live.clear();
        frame.queued_inputs = Default::default();
        session.update(frame, cx);
        assert!(rx.try_recv().is_err());
        assert_eq!(session.draft(cx).text, "unsent");
    });
}

#[gpui::test]
fn file_suggestions_keep_composer_fixed(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    for running in [false, true] {
        if running {
            ui.session(|session, _, cx| start_streaming(session, cx));
        }
        let bounds = ui.step(|d, _, cx| {
            let id = d.active.unwrap();
            let draft = d.sessions[&id].composer.draft.clone();
            let bounds = draft.read(cx).bounds();
            draft.update(cx, |f, cx| f.set("@".into(), cx));
            d.refresh_mentions(id, cx);
            bounds
        });
        ui.session(|session, _, cx| {
            assert_eq!(session.draft(cx).bounds(), bounds);
            let m = &mut session.composer.mentions;
            m.matches = (0..6).map(|i| format!("file{i}")).collect();
            m.loading = false;
        });
        ui.step(|d, w, cx| {
            let id = d.active.unwrap();
            let session = &d.sessions[&id];
            assert_eq!(session.draft(cx).bounds(), bounds);
            let menu = session.composer.suggestion_scroll.bounds();
            assert!(
                menu.size.height > px(0.) && menu.bottom() <= bounds.top() && menu.top() >= px(0.),
                "{menu:?}"
            );
            d.fill_mention(id, "file2", w, cx);
        });
        ui.session(|session, _, cx| {
            assert_eq!(session.draft(cx).text, "\u{fffc} ");
            assert_eq!(session.draft(cx).bounds(), bounds);
        });
    }
}

#[gpui::test]
fn selecting_existing_session_discards_only_unused_placeholders(cx: &mut TestAppContext) {
    use super::super::sessions::Target;
    let mut ui = Ui::new(cx);
    ui.step(|desktop, _, cx| {
        let blank = desktop.active.unwrap();
        let root = desktop.sessions[&blank].root.clone();
        desktop.sidebar.activate(&root);
        assert!(desktop.groups(cx)[0].sessions.is_empty());
        let saved = fixture::add_session(desktop, cx);
        let session = &mut desktop
            .sessions
            .get_mut(&saved)
            .unwrap()
            .frame
            .levels
            .session;
        session.id = Some("saved".into());
        session.persisted = true;
        desktop.activate(blank, cx);
        assert_eq!(desktop.groups(cx)[0].sessions.len(), 1);
        desktop.select_session(Target::Saved(root, "saved".into()), cx);
        assert_eq!(desktop.active, Some(saved));
        assert!(!desktop.sessions.contains_key(&blank));
        assert_eq!(desktop.navigation.most_recent(|id| id == blank), None);
        let rows = &desktop.groups(cx)[0].sessions;
        assert_eq!(rows.len(), 1);
        assert!(rows[0].target == Target::Live(saved));

        let draft = fixture::add_session(desktop, cx);
        desktop.sessions[&draft].set_draft("keep me", cx);
        desktop.select_session(Target::Live(saved), cx);
        assert_eq!(desktop.sessions[&draft].draft(cx).text, "keep me");

        let pinned = fixture::add_session(desktop, cx);
        desktop.toggle_pin(&Target::Live(pinned), cx);
        desktop.select_session(Target::Live(saved), cx);
        assert!(desktop.sessions.contains_key(&pinned));
        desktop.toggle_pin(&Target::Live(pinned), cx);
        assert!(!desktop.sessions.contains_key(&pinned));
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn image_draft_survives_text_only_model_and_becomes_sendable_again(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let mut rx = ui.session(|c, _, _| {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        c.root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        c.tx = tx;
        let levels = &mut c.frame.levels;
        levels.provider.has_api_key = true;
        levels
            .models
            .push(fixture::openai_model(&levels.model, false));
        rx
    });
    ui.step(|d, _, cx| {
        d.observe_composer(d.active.unwrap(), cx);
        d.attach_paths(
            vec![
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/scenarios/button.png"),
            ],
            cx,
        );
    });
    ui.cx.run_until_parked();
    ui.advance_frame(30);
    assert!(ui.visible("draft-vision-warning"));
    ui.cx.simulate_keystrokes("enter");
    assert!(rx.try_recv().is_err());
    ui.session(|c, _, cx| {
        assert_eq!(c.draft(cx).images().count(), 1);
        assert!(!c.can_submit_message(cx));
        c.frame.levels.models[0].supports_vision = None;
        assert!(c.can_submit_message(cx));
        c.frame.levels.models[0].supports_vision = Some(true);
        assert!(c.can_submit_message(cx));
    });
    ui.advance_frame(30);
    assert!(!ui.visible("draft-vision-warning"));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn pasted_images_share_file_preview_and_removal(cx: &mut TestAppContext) {
    use gpui::{ClipboardEntry, ClipboardItem, ExternalPaths, Image, ImageFormat};

    let mut ui = Ui::new(cx);
    ui.step(|d, _, cx| d.observe_composer(d.active.unwrap(), cx));
    let bytes = fixture::BUTTON_PNG;
    let dir = tempfile::tempdir().unwrap();
    ui.session(|s, _, _| s.root = dir.path().to_owned());
    let path = dir.path().join("Button.PNG");
    std::fs::write(&path, bytes).unwrap();
    let expected = oven_app::images::from_file(&path).unwrap();

    // A path copied as plain text stays text. A copied file becomes an attachment.
    ui.cx
        .write_to_clipboard(ClipboardItem::new_string("Button.PNG".into()));
    ui.cx.simulate_keystrokes("secondary-v");
    let mut item = ClipboardItem::new_string("Button.PNG".into());
    item.entries
        .push(ClipboardEntry::ExternalPaths(ExternalPaths(
            vec![path.clone()].into(),
        )));
    ui.cx.write_to_clipboard(item);
    ui.press_and_settle("secondary-v");
    ui.session(|session, _, cx| {
        assert_eq!(session.draft(cx).text, "Button.PNG\u{fffc}");
        assert_eq!(
            session
                .draft(cx)
                .images()
                .cloned()
                .collect::<Vec<_>>()
                .as_slice(),
            std::slice::from_ref(&expected)
        );
    });

    let image = Image::from_bytes(ImageFormat::Png, bytes.to_vec());
    ui.cx.write_to_clipboard(ClipboardItem {
        entries: vec![ClipboardEntry::Image(image); 2],
    });
    ui.press_and_settle("secondary-v");
    ui.session(|session, _, cx| {
        assert_eq!(
            session.draft(cx).images().cloned().collect::<Vec<_>>(),
            vec![expected.clone(); 3]
        );
        assert_eq!(session.draft(cx).text, "Button.PNG\u{fffc}\u{fffc}\u{fffc}");
    });
    ui.click("preview-image-1");
    ui.step(|d, _, _| {
        assert_eq!(
            d.preview.as_ref().and_then(|p| p.current()),
            Some(&expected)
        )
    });
    let content = ui.bounds("image-preview-content");
    assert_eq!(
        content.size,
        gpui::size(px(expected.width as f32), px(expected.height as f32))
    );
    ui.cx.simulate_keystrokes("escape");
    ui.step(|d, _, _| assert!(d.preview.is_none()));
    let remove = ui.bounds("remove-image-1");
    ui.cx.simulate_click(remove.center(), Default::default());
    ui.session(|session, _, cx| assert_eq!(session.draft(cx).images().count(), 2));
    for _ in 0..2 {
        ui.click("remove-image-0");
        ui.cx.run_until_parked();
    }
    ui.session(|session, _, cx| {
        assert!(session.draft(cx).items.is_empty());
        assert_eq!(session.draft(cx).text, "Button.PNG");
    });
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(debug_assertions)]
#[gpui::test]
fn image_preview_fits_the_window_and_has_a_visible_close_button(cx: &mut TestAppContext) {
    use crate::runtime::preferences::Appearance;

    let mut ui = Ui::new(cx);
    let large = fixture::image(1200, 900, 230);
    for appearance in [Appearance::Light, Appearance::Dark] {
        ui.set_appearance(appearance);
        for size in [
            crate::minimum_size(),
            gpui::size(px(1080.), px(760.)),
            gpui::size(px(1800.), px(1200.)),
        ] {
            ui.cx.simulate_resize(size);
            ui.step(|d, _, _| {
                d.preview = Some(crate::desktop::images::Preview::new(
                    std::sync::Arc::from([large.clone()]),
                    0,
                ))
            });
            ui.cx.update(|w, cx| w.simulate_next_frame(cx));
            let image = ui.bounds("image-preview-content");
            let close = ui.bounds("close-image-preview");
            assert!(image.size.width > px(500.) && image.size.height > px(350.));
            assert!(image.size.width <= (size.width * 0.75).min(px(960.)));
            assert!(image.size.height <= (size.height * 0.75).min(px(720.)));
            assert!(close.left() > image.right() && close.right() < size.width);
            assert!(close.top() > px(0.) && close.bottom() < image.top());
            assert_eq!(close.size, gpui::size(px(40.), px(40.)));
            ui.cx.simulate_click(close.center(), Default::default());
            ui.step(|d, _, _| assert!(d.preview.is_none()));
        }
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn plugin_command_shows_send_before_provider_setup(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    ui.step(|s, _, cx| {
        let id = s.active.unwrap();
        s.sessions.get_mut(&id).unwrap().tx = tx;
        s.observe_composer(id, cx);
    });
    ui.cx.simulate_input("/pluginsx");
    ui.session(|c, _, cx| assert!(c.draft_needs_setup(cx)));
    ui.cx.simulate_keystrokes("backspace");
    ui.session(|c, _, cx| assert!(!c.draft_needs_setup(cx)));
    // Plain /plugins opens settings. Explicit subcommands still go to the owner.
    ui.cx.simulate_input(" inspect forge");
    ui.click("send");
    fixture::assert_chat(&mut rx, "/plugins inspect forge");
    ui.step(|_, _, _| {});
    ui.session(|c, _, cx| assert!(!c.can_submit_message(cx)));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn usage_meters_follow_the_current_response_and_show_details_on_hover(cx: &mut TestAppContext) {
    use crate::model::ResponseMetrics;
    use crate::runtime::preferences::Appearance;
    use oven_llm::Usage;

    let mut ui = Ui::new(cx);
    ui.step(|d, _, _| {
        d.git_branch = Some("feature/very-long-branch".repeat(8));
        d.active_session_mut().unwrap().frame.levels.context_window = Some(400);
    });
    ui.assert_hidden(&["context-usage", "cache-hit"]);

    ui.session(|session, _, cx| {
        start_streaming(session, cx);
        session.frame.levels.last_turn_usage.input_tokens = 100;
    });
    assert!(ui.visible("context-usage"));
    assert!(!ui.visible("cache-hit"));
    ui.session(|session, _, _| {
        session.frame.response = Some(ResponseMetrics {
            breakdown: None,
            usage: Usage {
                input_tokens: 80,
                output_tokens: 20,
                cache_read_tokens: Some(50),
                ..Default::default()
            },
            provider_ms: 500,
        });
    });
    for appearance in [Appearance::Light, Appearance::Dark] {
        ui.set_appearance(appearance);
        for size in [crate::minimum_size(), gpui::size(px(1080.), px(760.))] {
            ui.cx.simulate_resize(size);
            ui.cx.update(|w, cx| w.simulate_next_frame(cx));
            let composer = ui.bounds("composer");
            let context = ui.bounds("context-usage");
            assert!(!ui.visible("cache-hit"));
            assert!(context.top() >= composer.bottom());
            assert!(context.right() <= composer.right());
            assert!(context.bottom() <= size.height);
        }
    }
    {
        let id = "context-usage";
        let bounds = ui.bounds(id);
        assert!(!ui.visible("hint"));
        ui.hover(bounds.center());
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        ui.cx.update(|w, cx| w.simulate_next_frame(cx));
        assert!(ui.visible("hint"), "{id}");
        ui.hover(point(px(0.), px(0.)));
        ui.cx.update(|w, cx| w.simulate_next_frame(cx));
        assert!(!ui.visible("hint"));
    }
    // Changing only the breakdown must invalidate the cached usage region.
    for (appearance, size, system, tools) in [
        (Appearance::Light, crate::minimum_size(), 10, 20),
        (Appearance::Light, crate::minimum_size(), 20, 10),
        (Appearance::Dark, gpui::size(px(1080.), px(760.)), 20, 10),
    ] {
        ui.set_appearance(appearance);
        ui.cx.simulate_resize(size);
        ui.session(|session, _, _| {
            session.frame.response.as_mut().unwrap().breakdown = Some(oven_llm::ContextBreakdown {
                system,
                tools,
                messages: 70,
            });
        });
        let bounds = ui.bounds("context-usage");
        ui.hover(bounds.center());
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        ui.cx.update(|w, cx| w.simulate_next_frame(cx));
        let panel = ui.bounds("context-hint");
        assert!(ui.visible("cache-details"));
        assert!(panel.left() >= px(0.) && panel.right() <= size.width);
        assert!(panel.top() >= px(0.) && panel.bottom() <= size.height);
        let widths = ["context-share-0", "context-share-1", "context-share-2"]
            .map(|id| ui.bounds(id).size.width);
        let total = widths[0] + widths[1] + widths[2];
        assert!(total > px(200.));
        for (width, expected) in widths.into_iter().zip([system, tools, 70]) {
            assert!((width - total * (expected as f32 / 100.)).abs() <= px(1.));
        }
        ui.hover(point(px(0.), px(0.)));
        ui.cx.update(|w, cx| w.simulate_next_frame(cx));
        assert!(!ui.visible("context-hint"));
    }
    ui.session(|session, _, _| session.frame.levels.context_window = None);
    assert!(!ui.visible("context-usage"));
    assert!(ui.visible("cache-hit"));
    ui.session(|session, _, _| session.frame.response = None);
    assert!(!ui.visible("cache-hit"));
}

#[gpui::test]
fn saved_attachments_copy_edit_and_resend(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let a = fixture::image(1, 1, 30);
    let b = fixture::image(1, 1, 60);
    let body = r#"对比 [Image 1] @"示例 文档.txt" @"Dockerfile" [Image 2] 完成"#;
    ui.session(|session, _, cx| {
        session.tx = tx;
        let mut frame = session.frame.clone();
        frame.levels.provider.has_api_key = true;
        frame.mark_saved("saved");
        let mut row = Block::with_images(body.into(), vec![a.clone(), b.clone()]);
        row.message_index = Some(0);
        row.timestamp_ms = Some(42);
        let history = Arc::make_mut(&mut frame.history);
        history.blocks = vec![Arc::new(row)];
        history.message_count = 1;
        session.update(frame, cx);
    });
    ui.step(|d, _, cx| d.copy_message(0, false, cx));
    ui.cx.simulate_keystrokes("secondary-v");
    ui.session(|s, _, cx| {
        let f = s.draft(cx);
        assert_eq!(f.items.len(), 4);
        assert_eq!(
            f.fragment(0..f.text.len()).input(&s.root),
            oven_app::Input::Images {
                text: body.into(),
                images: vec![a.clone(), b.clone()]
            }
        );
    });
    ui.step(|d, w, cx| d.message_action(0, Key::Edit, w, cx));
    ui.session(|s, _, _| {
        let levels = &mut s.frame.levels;
        levels
            .models
            .push(fixture::openai_model(&levels.model, false));
    });
    ui.cx.simulate_keystrokes("enter");
    assert!(rx.try_recv().is_err());
    ui.session(|s, _, _| {
        s.frame.levels.models.pop();
    });
    if cfg!(debug_assertions) {
        ui.click("remove-image-0");
    } else {
        ui.session(|s, w, cx| {
            s.composer.input().update(cx, |f, cx| {
                let first = &f.items[0];
                f.replace_bytes(first.at..first.end(), "", w, cx);
            });
        });
    }
    ui.cx.simulate_keystrokes("enter");
    let Command::Submit {
        input: oven_app::Input::Edit { text, images, .. },
    } = rx.try_recv().unwrap()
    else {
        panic!()
    };
    assert_eq!(images, Some(vec![b]));
    assert_eq!(
        text,
        r#"对比  @"示例 文档.txt" @"Dockerfile" [Image 1] 完成"#
    );
    ui.session(|s, _, cx| assert_eq!(s.draft(cx).items.len(), 4));
}

fn editable_message(
    cx: &mut TestAppContext,
) -> (Ui, tokio::sync::mpsc::UnboundedReceiver<Command>) {
    let mut ui = Ui::new(cx);
    let rx = ui.capture_commands(|session, _, cx| {
        let mut frame = session.frame.clone();
        frame.levels.provider.has_api_key = true;
        frame.mark_saved("saved");
        let mut row = Block::new(BlockKind::User, "original");
        row.message_index = Some(0);
        row.timestamp_ms = Some(42);
        let history = Arc::make_mut(&mut frame.history);
        history.blocks = vec![
            Arc::new(row),
            Arc::new(Block::new(BlockKind::Stopped, "partial")),
        ];
        history.message_count = 1;
        session.update(frame, cx);
        session.set_draft("draft", cx);
    });
    (ui, rx)
}

#[gpui::test]
fn setup_preserves_both_the_message_edit_and_draft(cx: &mut TestAppContext) {
    let (mut ui, rx) = editable_message(cx);
    ui.step(|d, w, cx| {
        d.active_session_mut()
            .unwrap()
            .frame
            .levels
            .provider
            .has_api_key = false;
        d.message_action(0, Key::Edit, w, cx);
    });
    ui.cx.simulate_keystrokes("x enter");
    ui.session(|s, _, _| assert_eq!(s.panel(), Panel::Providers));
    ui.cx.simulate_keystrokes("escape");
    ui.session(|s, _, cx| {
        assert_eq!(s.composer.input().read(cx).text, "originalx");
        assert_eq!(s.draft(cx).text, "draft");
    });
    assert!(rx.is_empty());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn edit_long_paste_in_history_preserves_the_original_draft(cx: &mut TestAppContext) {
    let (mut ui, mut rx) = editable_message(cx);
    ui.step(|d, w, cx| d.message_action(0, Key::Edit, w, cx));
    let text = "一
二
三
四
五
六
七
八";
    ui.cx
        .write_to_clipboard(gpui::ClipboardItem::new_string(text.into()));
    ui.cx.simulate_keystrokes("secondary-a secondary-v");
    for selector in ["paste-0", "edit-paste"] {
        ui.click(selector);
    }
    ui.advance_frame(320);
    ui.session(|c, w, cx| {
        let edit = c.composer.input().read(cx);
        assert!(c.composer.expanded && edit.focus.is_focused(w));
        assert!(edit.items.is_empty());
        assert_eq!(edit.text, text);
        assert_eq!(c.draft(cx).text, "draft");
    });
    assert!(rx.try_recv().is_err());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn editing_uses_the_same_compact_effort_control_as_the_draft(cx: &mut TestAppContext) {
    let (mut ui, _rx) = editable_message(cx);
    ui.cx.simulate_resize(crate::minimum_size());
    ui.step(|d, _, cx| {
        cx.set_global(Locale::En);
        d.lang = Locale::En;
        let levels = &mut d.active_session_mut().unwrap().frame.levels;
        levels.model = "deepseek/deepseek-v4-flash".into();
        levels.reasoning_effort = Some(oven_llm::ReasoningEffort::High);
    });
    ui.advance_frame(16);
    let effort = ui.bounds("effort");
    let send = ui.bounds("send");
    assert!(!ui.visible("effort-label"));
    ui.step(|d, w, cx| d.message_action(0, Key::Edit, w, cx));
    ui.advance_frame(16);
    assert_eq!(ui.cx.debug_bounds("confirm-message-edit"), Some(send));
    assert_eq!(ui.cx.debug_bounds("effort"), Some(effort));
    assert!(!ui.visible("effort-label"));
    assert!(effort.right() <= ui.bounds("confirm-message-edit").left());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn edit_can_switch_models_without_losing_the_message_or_draft(cx: &mut TestAppContext) {
    let (mut ui, mut rx) = editable_message(cx);
    ui.cx.simulate_resize(crate::minimum_size());
    ui.session(|s, _, _| {
        s.frame
            .levels
            .models
            .push(fixture::openai_model("openai/next", true));
    });
    let send = ui.bounds("send");
    let compact = ui.bounds("composer");
    ui.step(|d, w, cx| d.message_action(0, Key::Edit, w, cx));
    ui.cx.simulate_keystrokes("x");
    let model = ui.bounds("model");
    let status = ui.bounds("editing-message");
    let cancel = ui.bounds("back-message-edit");
    let resend = ui.bounds("confirm-message-edit");
    assert_eq!(resend, send);
    assert!(status.contains(&cancel.center()));
    assert!(model.size.width > px(0.) && status.right() <= model.left());
    assert!(model.right() <= resend.left() && resend.right() <= compact.right());
    assert_eq!(ui.bounds("composer").size, compact.size);
    ui.cx.simulate_click(model.center(), Default::default());
    ui.cx.simulate_keystrokes("down enter");
    fixture::assert_slash(&mut rx, "model", "openai/next");
    ui.session(|s, _, cx| {
        assert_eq!(s.composer.input().read(cx).text, "originalx");
        assert_eq!(s.draft(cx).text, "draft");
        let mut frame = s.frame.clone();
        frame.levels.model = "openai/next".into();
        frame.commands_processed += 1;
        s.update(frame, cx);
    });
    ui.hover_for(resend.center(), 1000);
    assert!(ui.visible("hint"));
    ui.cx.simulate_click(resend.center(), Default::default());
    assert!(matches!(rx.try_recv(), Ok(Command::Submit {
        input: oven_app::Input::Edit { index: 0, text, .. }
    }) if text == "originalx"));
    assert!(!ui.visible("editing-message"));
    ui.session(|s, _, cx| {
        assert_eq!(s.frame.levels.model, "openai/next");
        assert_eq!(s.composer.input().read(cx).text, "draft");
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn picking_effort_during_an_edit_preserves_the_edit_and_draft_image(cx: &mut TestAppContext) {
    use crate::ui::input::inline::Item;
    use oven_llm::EffortSupport;

    let (mut ui, mut rx) = editable_message(cx);
    ui.session(|s, _, cx| {
        s.frame.levels.configured_providers = vec!["other".into()];
        s.frame.levels.models.push(oven_app::ModelChoice {
            id: "other/vision".into(),
            provider: "Custom(other)".into(),
            supports_vision: Some(true),
            effort_support: EffortSupport::Toggle,
        });
        let image = fixture::button_image();
        s.composer
            .draft
            .update(cx, |f, cx| f.insert_item(Item::Image(image), cx));
    });
    ui.step(|d, w, cx| d.message_action(0, Key::Edit, w, cx));
    ui.cx.simulate_keystrokes("x");
    ui.click("model");
    ui.cx.simulate_keystrokes("down right up enter");
    fixture::assert_slash(&mut rx, "model", "other/vision on");
    assert!(rx.try_recv().is_err());
    ui.session(|s, _, cx| {
        assert_eq!(s.composer.input().read(cx).text, "originalx");
        let draft = s.draft(cx);
        assert_eq!(draft.images().count(), 1);
        assert_eq!(draft.text, "draft\u{fffc}");
    });
}

#[gpui::test]
fn inline_edit_keyboard_preserves_draft_and_only_sends_on_confirmation(cx: &mut TestAppContext) {
    let (mut ui, mut rx) = editable_message(cx);
    if cfg!(debug_assertions) {
        ui.click("retry-stopped");
    } else {
        ui.step(|d, w, cx| d.message_action(0, Key::Edit, w, cx));
    }
    ui.session(|session, _, cx| {
        assert_eq!(session.composer.input().read(cx).text, "original");
    });
    assert!(rx.try_recv().is_err());
    ui.cx.simulate_keystrokes("x escape");
    ui.session(|session, w, cx| {
        assert!(session.composer.edit.is_none());
        assert!(session.draft(cx).focus.is_focused(w));
        assert_eq!(session.draft(cx).text, "draft");
    });
    assert!(rx.try_recv().is_err());
    ui.step(|d, w, cx| d.message_action(0, Key::Edit, w, cx));
    ui.cx.simulate_keystrokes("shift-enter x");
    assert!(rx.try_recv().is_err());
    ui.cx.simulate_keystrokes("enter");
    assert!(matches!(rx.try_recv(), Ok(Command::Submit {
        input: oven_app::Input::Edit { index: 0, timestamp: 42, text, .. }
    }) if text == "original\nx"));
    assert!(rx.try_recv().is_err());
    ui.session(|session, _, cx| {
        assert!(session.composer.edit.is_none());
        assert_eq!(session.composer.input().read(cx).text, "draft");
    });
}

#[gpui::test]
fn failed_first_request_restores_only_the_submitted_draft(cx: &mut TestAppContext) {
    use crate::model::{Projection, agent_event};
    use oven_app::{AgentError, AgentEvent, CommandResult, Input, QueuedInput, TurnEvent};
    for fast in [true, false] {
        let mut ui = Ui::new(cx);
        let (send, mut commands) = tokio::sync::mpsc::unbounded_channel();
        ui.session(|session, _, cx| {
            let mut state = fixture::state();
            state.levels.provider.has_api_key = true;
            let mut projection = Projection::new(state.clone(), None);
            session.tx = send;
            session.update(projection.snapshot(), cx);
            session.set_draft("retry me", cx);
            session.send(cx);
            let Command::Submit {
                input: Input::Chat(text),
            } = commands.try_recv().unwrap()
            else {
                panic!()
            };
            projection.applied(Ok(CommandResult::Submitted(QueuedInput::new(Input::Chat(
                text,
            )))));
            let turn_id = TurnId::next();
            state.levels.phase = AppPhase::Running { turn_id };
            projection.reconcile(&state);
            if !fast {
                session.update(projection.snapshot(), cx);
                assert_eq!(session.frame.history.blocks.len(), 1);
                assert_eq!(session.list.item_count(), 2);
                assert_eq!(session.activity.item(1), Item::Waiting);
                session.set_draft("newer", cx);
            }
            projection.event(&agent_event(
                state.levels.agent_id,
                turn_id,
                0,
                AgentEvent::Turn(TurnEvent::Failed {
                    error: AgentError::with_code(
                        oven_errors::Code::CredentialRejected,
                        "opaque diagnostic",
                    ),
                    duration_ms: 0,
                }),
            ));
            state.levels.phase = AppPhase::Idle;
            projection.reconcile(&state);
            session.update(projection.snapshot(), cx);
            assert_eq!(session.list.item_count(), 0);
            assert!(session.error().is_some());
            assert_eq!(
                session.draft(cx).text,
                if fast { "retry me" } else { "newer" }
            );
            if !fast {
                session.set_draft(String::new(), cx);
                session.restore_submission(cx);
                assert_eq!(session.draft(cx).text, "retry me");
            }
        });
    }
}

#[gpui::test]
fn queued_disconnect_restores_only_unanswered_drafts(cx: &mut TestAppContext) {
    use crate::model::{Projection, agent_event};
    use crate::ui::input::inline::Item;
    use oven_app::{
        AgentError, AgentEvent, AppEventKind, CommandResult, QueuedInput, StepStop, TurnEvent,
    };

    for (first_fails, second_fails, after_tool) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (true, true, false),
        (false, false, true),
    ] {
        let mut ui = Ui::new(cx);
        let (send, mut commands) = tokio::sync::mpsc::unbounded_channel();
        ui.session(|session, _, cx| {
            let mut state = fixture::state();
            state.levels.provider.has_api_key = true;
            let mut projection = Projection::new(state.clone(), None);
            session.tx = send;
            session.update(projection.snapshot(), cx);
            let draft = session.composer.draft.clone();
            draft.update(cx, |f, cx| f.set("first".into(), cx));
            session.send(cx);
            let Command::Submit { input } = commands.try_recv().unwrap() else {
                panic!()
            };
            projection.applied(Ok(CommandResult::Submitted(QueuedInput::new(input))));
            let first = TurnId::next();
            state.levels.phase = AppPhase::Running { turn_id: first };
            projection.reconcile(&state);
            session.update(projection.snapshot(), cx);

            let quote = Item::Quote("example".into());
            draft.update(cx, |f, cx| f.insert_item(quote.clone(), cx));
            let second = draft.read(cx).text.clone();
            session.send(cx);
            let Command::Schedule { input, .. } = commands.try_recv().unwrap() else {
                panic!()
            };
            let queued = QueuedInput::new(input);
            projection.applied(Ok(CommandResult::Accepted(queued.id)));
            draft.update(cx, |f, cx| f.set("typing".into(), cx));

            // Both requests can finish before the next GPUI frame.
            let event = |turn_id, turn| {
                agent_event(state.levels.agent_id, turn_id, 0, AgentEvent::Turn(turn))
            };
            let finish = |id, failed| {
                event(
                    id,
                    if failed {
                        TurnEvent::Failed {
                            error: AgentError::from("connection lost"),
                            duration_ms: 0,
                        }
                    } else {
                        TurnEvent::Completed {
                            usage: Default::default(),
                            duration_ms: 0,
                        }
                    },
                )
            };
            if after_tool {
                projection.event(&event(
                    first,
                    TurnEvent::StepFinished {
                        index: 1,
                        stop: StepStop::ToolUse,
                        sources: vec![],
                        provider_ms: 0,
                    },
                ));
                projection.event(&event(
                    first,
                    TurnEvent::UserAppended {
                        id: Some(queued.id),
                        text: second.clone(),
                    },
                ));
                projection.event(&finish(first, true));
            } else {
                projection.event(&finish(first, first_fails));
                projection.event(&AppEventKind::InputStarted(queued));
                projection.event(&finish(TurnId::next(), second_fails));
            }
            state.levels.phase = AppPhase::Idle;
            let committed = usize::from(!first_fails) + usize::from(!second_fails);
            state.levels.session.id = Some("saved".into());
            state.levels.session.persisted = true;
            state.history = vec![
                oven_app::HistoryEntry {
                    message: Arc::new(oven_llm::Message::assistant_text("done")),
                    timestamp: 0,
                    model: None,
                    thinking_ms: None,
                };
                2 * committed
            ]
            .into();
            projection.reconcile(&state);
            session.update(projection.snapshot(), cx);
            assert!(session.idle());
            assert_eq!(draft.read(cx).text, "typing");
            #[cfg(debug_assertions)]
            if first_fails != second_fails {
                return;
            }
            // A new refusal must not replace the earlier recoverable drafts.
            if first_fails && second_fails {
                session.send(cx);
                assert!(matches!(commands.try_recv(), Ok(Command::Submit { .. })));
                projection.applied(Err(oven_app::AppError::Runtime("offline".into())));
                projection.reconcile(&state);
                session.update(projection.snapshot(), cx);
            } else {
                draft.update(cx, |f, cx| f.set(String::new(), cx));
                session.restore_submission(cx);
            }
            if first_fails {
                assert_eq!(draft.read(cx).text, "first");
                draft.update(cx, |f, cx| f.set(String::new(), cx));
                session.restore_submission(cx);
            }
            if second_fails {
                assert_eq!(draft.read(cx).items[0].item, quote);
                draft.update(cx, |f, cx| f.set(String::new(), cx));
            }
            if first_fails && second_fails {
                session.restore_submission(cx);
                assert_eq!(draft.read(cx).text, "typing");
                draft.update(cx, |f, cx| f.set(String::new(), cx));
            }
            assert!(draft.read(cx).text.is_empty());
            assert!(!session.can_restore(cx));
            assert!(commands.try_recv().is_err());
        });
        #[cfg(debug_assertions)]
        if first_fails != second_fails {
            check_draft_recovery(&mut ui, first_fails);
            assert!(commands.try_recv().is_err());
        }
    }
}

#[cfg(debug_assertions)]
fn check_draft_recovery(ui: &mut Ui, restore: bool) {
    let click = |ui: &mut Ui, selector: &'static str| {
        let bounds = ui.cx.debug_bounds(selector).expect(selector);
        ui.cx.simulate_click(bounds.center(), Default::default());
    };
    assert!(!ui.visible("restore-draft"));
    ui.session(|session, _, cx| session.set_draft(String::new(), cx));
    assert!(ui.visible("restore-draft"));
    click(ui, "dismiss-error");
    assert!(ui.visible("restore-draft"));
    if restore {
        click(ui, "restore-draft");
        ui.session(|session, _, cx| assert_eq!(session.draft(cx).text, "first"));
    } else {
        click(ui, "discard-draft");
        ui.session(|session, _, cx| assert!(session.can_drop_local_state(cx)));
    }
    assert!(!ui.visible("restore-draft"));
}

#[gpui::test]
fn quit_and_update_guard_draft_message_edit_and_secret(cx: &mut TestAppContext) {
    let (mut ui, _rx) = editable_message(cx);
    ui.cx.dispatch_action(crate::desktop::commands::Quit);
    assert!(ui.cx.has_pending_prompt());
    ui.cx.simulate_prompt_answer("Cancel");
    ui.step(|d, w, cx| {
        let c = d.active_session().unwrap();
        assert_eq!(c.draft(cx).text, "draft");
        c.set_draft(String::new(), cx);
        assert!(d.unsaved_changes(cx).is_empty());
        d.message_action(0, Key::Edit, w, cx);
        assert!(!d.unsaved_changes(cx).is_empty());
    });
    ui.cx.simulate_keystrokes("escape");
    ui.step(|d, _, cx| {
        assert!(d.unsaved_changes(cx).is_empty());
        d.active_session()
            .unwrap()
            .setup
            .key
            .update(cx, |f, cx| f.set("private credential".into(), cx));
        assert_eq!(d.unsaved_changes(cx), vec![d.lang.get(Key::UnsavedForm)]);
    });
}

#[gpui::test]
fn update_waits_for_hidden_turns_and_late_remote_requests(cx: &mut TestAppContext) {
    use oven_client::Summary;
    use runtime::update::{Update, tests::sample};
    use tokio::{runtime::Builder, sync::mpsc};

    let mut ui = Ui::new(cx);
    let dir = tempfile::tempdir().unwrap();
    let ready = Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(sample(dir.path(), "abc"))
        .unwrap();
    let (tx, _commands) = mpsc::unbounded_channel();
    let first = ui.step(|d, w, cx| {
        d.preferences.update = Update::Ready(ready);
        let first = d.active.unwrap();
        let session = d.sessions.get_mut(&first).unwrap();
        session.tx = tx;
        session.frame.awaiting_turn = true;
        fixture::add_session(d, cx);
        d.activate_update(w, cx);
        first
    });
    let busy = Locale::En.get(Key::FinishBeforeUpdate);
    assert_eq!(ui.cx.pending_prompt().unwrap().1, busy);
    ui.cx.simulate_prompt_answer("Cancel");
    ui.step(|d, w, cx| {
        let frame = &mut d.sessions.get_mut(&first).unwrap().frame;
        frame.awaiting_turn = false;
        frame.start_turn();
        d.activate_update(w, cx);
    });
    assert_eq!(ui.cx.pending_prompt().unwrap().1, busy);
    ui.cx.simulate_prompt_answer("Cancel");
    ui.step(|d, w, cx| {
        d.sessions.get_mut(&first).unwrap().frame.levels.phase = AppPhase::Idle;
        d.activate_update(w, cx);
        d.apply_directory(
            vec![Summary {
                waiting: true,
                ..fixture::summary(dir.path().to_owned(), "scheduled")
            }],
            cx,
        );
    });
    ui.cx
        .simulate_prompt_answer(Locale::En.get(Key::RestartUpdate));
    ui.cx.run_until_parked();
    assert_eq!(ui.cx.pending_prompt().unwrap().1, busy);
    ui.step(|d, _, _| assert!(matches!(d.preferences.update, Update::Ready(_))));
}

#[gpui::test]
fn update_refuses_pending_attachment_and_rechecks_after_confirmation(cx: &mut TestAppContext) {
    use runtime::update::{Update, tests::sample};
    let mut ui = Ui::new(cx);
    let dir = tempfile::tempdir().unwrap();
    let ready = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(sample(dir.path(), "abc"))
        .unwrap();
    ui.step(|d, w, cx| {
        d.preferences.update = Update::Ready(ready);
        d.active_session()
            .unwrap()
            .composer
            .draft
            .update(cx, |f, _| f.begin_import(None));
        d.activate_update(w, cx);
    });
    let (_, detail) = ui.cx.pending_prompt().unwrap();
    assert_eq!(detail, Locale::En.get(Key::SaveBeforeUpdate));
    ui.cx.simulate_prompt_answer("Cancel");
    ui.step(|d, w, cx| {
        d.active_session().unwrap().set_draft(String::new(), cx);
        d.activate_update(w, cx);
        d.active_session().unwrap().set_draft("late input", cx);
    });
    ui.cx
        .simulate_prompt_answer(Locale::En.get(Key::RestartUpdate));
    ui.cx.run_until_parked();
    assert_eq!(
        ui.cx.pending_prompt().unwrap().1,
        Locale::En.get(Key::SaveBeforeUpdate)
    );
    ui.step(|d, _, cx| {
        assert!(matches!(d.preferences.update, Update::Ready(_)));
        assert_eq!(d.active_session().unwrap().draft(cx).text, "late input");
    });
}
