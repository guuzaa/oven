use super::*;
use crate::model::diff::Diff;

#[cfg(debug_assertions)]
#[gpui::test]
fn activity_guides_only_indent_expanded_children(cx: &mut TestAppContext) {
    let mut ui = Ui::with_size(cx, gpui::size(px(1100.), px(850.)));
    ui.update_frame(|frame| {
        Arc::make_mut(&mut frame.history).blocks = vec![
            Block::user("Go"),
            Block::assistant("Checking files"),
            Arc::new(Block::new(
                BlockKind::Tool("read".into()),
                "output\n".repeat(3),
            )),
            Block::assistant("Done"),
        ];
    });
    let summary = ui.bounds("process-toggle");
    let reply = ui.bounds("text-3-0-0");
    ui.assert_hidden(&["activity-guide", "text-1-0-0"]);
    ui.cx.simulate_click(summary.center(), Default::default());
    let progress = ui.bounds("text-1-0-0");
    let tool = ui.bounds("activity-toggle");
    let end = ui.bounds("activity-tree-end");
    assert_eq!(end.left(), summary.left() + px(7.));
    assert_eq!(end.bottom(), tool.center().y);
    assert!(end.right() < progress.left());
    assert_eq!(progress.left(), tool.left() + px(8.));
    assert_eq!(ui.bounds("text-3-0-0").left(), reply.left());
    ui.cx.simulate_click(tool.center(), Default::default());
    assert_eq!(ui.cx.debug_bounds("activity-tree-end"), Some(end));
    assert_eq!(ui.bounds("text-3-0-0").size, reply.size);
    ui.cx.simulate_click(summary.center(), Default::default());
    assert!(!ui.visible("activity-guide"));
    assert_eq!(ui.cx.debug_bounds("text-3-0-0"), Some(reply));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn expanding_activity_at_the_tail_keeps_the_clicked_row_in_place(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.update_frame(|frame| {
        Arc::make_mut(&mut frame.history).blocks = vec![
            Block::user("Earlier question"),
            Block::assistant("Earlier reply\n".repeat(60)),
            Block::user("Check the project"),
            Arc::new(Block::new(
                BlockKind::Tool("read".into()),
                "output\n".repeat(40),
            )),
            Block::assistant("Done."),
        ];
    });
    ui.session(|session, _, _| assert!(session.list.is_following_tail()));
    let summary = ui.bounds("process-toggle");
    ui.cx.simulate_click(summary.center(), Default::default());
    assert_eq!(ui.cx.debug_bounds("process-toggle"), Some(summary));
    ui.advance_frame(160);
    assert_eq!(ui.cx.debug_bounds("process-toggle"), Some(summary));
    let tool = ui.bounds("activity-toggle");
    assert!(!ui.visible("jump-latest"));
    ui.session(|session, _, _| session.list.set_follow_mode(gpui::FollowMode::Tail));
    ui.session(|session, _, _| assert!(session.list.is_following_tail()));
    let at_tail = ui.bounds("activity-toggle");
    assert!(at_tail.top() < tool.top());
    ui.cx.simulate_click(at_tail.center(), Default::default());
    ui.advance_frame(160);
    assert_eq!(ui.cx.debug_bounds("activity-toggle"), Some(at_tail));
    ui.session(|session, _, _| assert!(!session.list.is_following_tail()));
    ui.cx.simulate_click(at_tail.center(), Default::default());
    ui.advance_frame(160);
    assert!(!ui.visible("jump-latest"));
    ui.session(|session, _, _| assert!(session.list.is_following_tail()));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn live_activity_stays_put_as_more_steps_arrive(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.update_frame(|frame| {
        frame.start_turn();
        Arc::make_mut(&mut frame.history).blocks = vec![Block::user("Go")];
        frame.live = (0..30)
            .map(|_| Arc::new(Block::new(BlockKind::Tool("read".into()), "ok")))
            .collect();
    });
    let summary = ui.bounds("process-toggle");
    ui.cx.simulate_click(summary.center(), Default::default());
    ui.session(|session, _, cx| {
        assert!(!session.list.is_following_tail());
        let mut frame = session.frame.clone();
        frame
            .live
            .push(Arc::new(Block::new(BlockKind::Tool("edit".into()), "ok")));
        session.update(frame, cx);
    });
    ui.advance_frame(160);
    assert_eq!(ui.cx.debug_bounds("process-toggle"), Some(summary));
    ui.cx.simulate_click(summary.center(), Default::default());
    ui.session(|session, _, _| assert!(session.list.is_following_tail()));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn summary_and_reply_align_across_window_sizes(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.update_frame(|frame| {
        Arc::make_mut(&mut frame.history).blocks = vec![
            Block::user("请总结这次改动。".repeat(8)),
            Arc::new(Block::new(BlockKind::Tool("read".into()), "ok")),
            Block::assistant("```rs\nlet x = 1;\n```"),
        ];
    });
    for size in [gpui::size(px(1600.), px(900.)), crate::minimum_size()] {
        ui.cx.simulate_resize(size);
        let viewport = ui.session(|session, _, _| session.list.viewport_bounds());
        let bubble = ui.bounds("user-bubble-0");
        let summary = ui.bounds("process-toggle");
        let code = ui.bounds("code-block-2-0");
        assert!(viewport.size.width <= px(crate::ui::CONTENT));
        assert_eq!(summary.left(), code.left());
        assert_eq!(bubble.right(), code.right());
        assert!(bubble.size.width <= code.size.width * 0.7 + px(1.));
        assert!(bubble.bottom() <= summary.top() && summary.bottom() <= code.top());
        ui.hover(bubble.center());
        let icon = ui.bounds("activity-icon");
        assert_eq!(icon.left(), summary.left());
        assert!(!ui.visible("activity-down"));
        ui.hover_for(summary.center(), 160);
        assert!(!ui.visible("activity-icon"));
        assert_eq!(ui.cx.debug_bounds("activity-down"), Some(icon));
        ui.cx.simulate_click(icon.center(), Default::default());
        ui.advance_frame(40);
        assert_eq!(ui.cx.debug_bounds("activity-turning"), Some(icon));
        ui.advance_frame(120);
        assert_eq!(ui.cx.debug_bounds("activity-right"), Some(icon));
        assert!(!ui.visible("jump-latest"));
        ui.hover_for(bubble.center(), 40);
        assert_eq!(ui.cx.debug_bounds("activity-right"), Some(icon));
        ui.hover_for(icon.center(), 160);
        assert_eq!(ui.cx.debug_bounds("activity-right"), Some(icon));
        ui.cx.simulate_click(icon.center(), Default::default());
        ui.hover_for(code.center(), 160);
        ui.assert_hidden(&["activity-right", "activity-down"]);
        assert_eq!(ui.cx.debug_bounds("activity-icon"), Some(icon));
        assert_eq!(ui.cx.debug_bounds("process-toggle"), Some(summary));
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn message_times_follow_hover_without_reflow(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.update_frame(|frame| {
        let mut user = Block::new(BlockKind::User, "Hi");
        user.timestamp_ms = Some(1_800_000_000_999);
        let mut reply = Block::new(BlockKind::Assistant, "```rs\nlet x = 1;\n```");
        reply.timestamp_ms = Some(1_800_000_005_000);
        reply.model = Some("provider/a-very-long-model-name-".repeat(6).into());
        Arc::make_mut(&mut frame.history).blocks = vec![Arc::new(user), Arc::new(reply)];
    });
    let bubble = ui.bounds("user-bubble-0");
    let code = ui.bounds("code-block-1-0");
    ui.assert_hidden(&["message-time-0", "message-time-1", "message-more-1"]);

    ui.hover_for(bubble.center(), 1000);
    let user_time = ui.bounds("message-time-0");
    assert!(user_time.top() >= bubble.bottom() && user_time.bottom() <= code.top());
    assert_eq!(user_time.right(), bubble.right());
    ui.hover_for(user_time.center(), 1000);
    assert!(ui.visible("hint"));
    assert_eq!(ui.cx.debug_bounds("message-time-0"), Some(user_time));
    ui.assert_hidden(&["reply-model-0", "reply-model-1", "message-time-1"]);

    ui.hover_for(code.center(), 60);
    assert!(ui.visible("message-time-0"));
    ui.advance_frame(60);
    assert!(!ui.visible("message-time-0"));
    let time = ui.bounds("message-time-1");
    assert!(time.top() >= code.bottom());
    let more = ui.bounds("message-more-1");
    assert!(time.right() <= more.left());
    assert!(more.top() >= code.bottom() && more.right() <= code.right());
    ui.hover_for(time.center(), 1000);
    assert!(ui.visible("hint"));
    assert_eq!(ui.cx.debug_bounds("message-time-1"), Some(time));
    ui.hover_for(point(px(1.), px(1.)), 120);
    ui.assert_hidden(&["reply-model-1", "message-time-1", "message-more-1"]);
    assert_eq!(ui.cx.debug_bounds("user-bubble-0"), Some(bubble));
    assert_eq!(ui.cx.debug_bounds("code-block-1-0"), Some(code));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn only_the_final_reply_reserves_space_for_hover_actions(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|session, _, cx| {
        let mut frame = session.frame.clone();
        frame.mark_saved("saved");
        Arc::make_mut(&mut frame.history).blocks = vec![Block::user("Hi")];
        let mut progress = Block::new(BlockKind::Assistant, "Checking the file.");
        progress.timestamp_ms = Some(1_800_000_001_000);
        frame.live = vec![
            Arc::new(Block::new(BlockKind::Thinking(None), "Plan")),
            Arc::new(progress),
            Arc::new(Block::new(BlockKind::Tool("read".into()), "ok")),
        ];
        session.update(frame, cx);
    });
    let progress = ui.bounds("text-2-0-0");
    ui.hover(progress.center());
    assert!(!ui.visible("message-time-2"));
    let row = ui.session(|session, _, _| session.list.bounds_for_item(2).unwrap());
    assert_eq!(row.bottom() - progress.bottom(), progress.top() - row.top());

    ui.session(|session, _, cx| {
        let mut frame = session.frame.clone();
        let rows = &mut Arc::make_mut(&mut frame.history).blocks;
        rows.append(&mut frame.live);
        Arc::make_mut(&mut rows[2]).message_index = Some(1);
        let mut reply = Block::new(BlockKind::Assistant, "Done.");
        reply.message_index = Some(3);
        reply.timestamp_ms = Some(1_800_000_005_000);
        rows.push(Arc::new(reply));
        session.update(frame, cx);
        session
            .activity
            .toggle(1, &session.frame.history.blocks, &session.list);
    });
    let progress = ui.bounds("text-2-0-0");
    ui.hover(progress.center());
    ui.assert_hidden(&["branch-2", "message-time-2"]);
    let reply = ui.bounds("text-4-0-0");
    ui.hover(reply.center());
    assert!(ui.visible("branch-4"));
    ui.click("message-more-4");
    ui.cx.simulate_keystrokes("down");
    ui.step(|s, _, _| assert_eq!(s.menu.as_ref().unwrap().selected, Some(Key::ExportAnswer)));
    ui.cx.simulate_keystrokes("escape");
}

#[cfg(debug_assertions)]
#[gpui::test]
fn reply_copy_and_time_wait_for_turn_completion(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.update_frame(|frame| {
        frame.start_turn();
        Arc::make_mut(&mut frame.history).blocks = vec![Block::user("Hi")];
        let mut reply = Block::new(BlockKind::Assistant, "Hello");
        reply.running = true;
        reply.timestamp_ms = Some(1_800_000_005_000);
        frame.live.push(Arc::new(reply));
    });
    let hover = |ui: &mut Ui| {
        let reply = ui.bounds("text-1-0-0");
        ui.hover(reply.center());
    };
    hover(&mut ui);
    ui.assert_hidden(&["message-copy-1", "message-time-1"]);

    ui.update_frame(|frame| {
        let reply = Arc::make_mut(&mut frame.live[0]);
        reply.body.push('!');
        reply.running = false;
    });
    hover(&mut ui);
    ui.assert_hidden(&["message-copy-1", "message-time-1"]);

    ui.update_frame(|frame| {
        frame.levels.phase = AppPhase::Idle;
        Arc::make_mut(&mut frame.history)
            .blocks
            .append(&mut frame.live);
    });
    hover(&mut ui);
    let copy = ui.bounds("message-copy-1");
    ui.assert_visible(&["message-time-1", "message-more-1"]);
    ui.cx.simulate_click(copy.center(), Default::default());
    crate::ui::assert_clipboard(&ui.cx, "Hello!");
    assert!(ui.visible("copied-toast"));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn copy_streaming_code_keeps_unicode_and_indentation(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let mut source = String::new();
    let mut heights = Vec::new();
    for (chunk, fence) in [
        ("    let msg = \"你好", ""),
        ("🦀\";\n    println!(\"{msg}\");", ""),
        ("\n", "```"),
        ("\n", "```"),
    ] {
        source.push_str(chunk);
        ui.update_frame(|frame| {
            frame.live = vec![Block::assistant(format!(
                "```{}\n{source}{fence}",
                "rust".repeat(100)
            ))];
        });
        let block = ui.bounds("code-block-0-0");
        heights.push(block.size.height);
        let copy = ui.bounds("copy-code-0-0");
        let label = ui.bounds("code-language-0-0");
        assert!(label.size.width > px(0.) && label.right() + px(3.) <= copy.left());
        ui.cx.simulate_click(copy.center(), Default::default());
        assert!(ui.visible("copied-toast"));
        crate::ui::assert_clipboard(&ui.cx, source.as_str());
    }
    // The fence's newline costs no height. A deliberate blank line still does.
    let line = heights[1] - heights[0];
    assert!(line > px(0.));
    assert_eq!(heights[2], heights[1]);
    assert_eq!(heights[3], heights[2] + line);
}

#[gpui::test]
fn wheel_moves_progressively_and_stops_at_requested_distance(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|session, _, cx| crate::desktop::sample_history::populate(session, cx));
    let list = ui.session(|session, _, _| session.list.clone());
    let top = || list.bounds_for_item(401).unwrap().top();
    let start = top();
    ui.scroll(
        list.viewport_bounds().center(),
        gpui::ScrollDelta::Lines(point(0., -3.)),
    );
    let mut previous = px(0.);
    for ms in [16, 16, 32, 300] {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(ms));
        ui.cx.update(|w, cx| w.simulate_next_frame(cx));
        let moved = start - top();
        assert!(
            moved > previous && moved <= px(60.1),
            "{previous:?} -> {moved:?}"
        );
        previous = moved;
    }
    assert!((previous - px(60.)).abs() < px(0.1));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn outline_jump_keeps_its_inset_across_font_and_language_changes(cx: &mut TestAppContext) {
    use runtime::preferences::General;

    let mut ui = Ui::with_size(cx, gpui::size(px(1500.), px(900.)));
    ui.session(|session, _, cx| crate::desktop::sample_history::populate(session, cx));
    let (list, item) = ui.session(|c, _, _| (c.list.clone(), c.activity.turns[201].item));
    ui.click("turn-marker-201");
    let inset = || list.bounds_for_item(item).unwrap().top() - list.viewport_bounds().top();
    assert_eq!(inset(), px(crate::ui::HEADER));
    ui.step(|d, _, cx| {
        let mut general = cx.global::<General>().clone();
        general.font_size += 1;
        d.apply_general(general, cx);
    });
    ui.advance_frame(16);
    assert_eq!(inset(), px(crate::ui::HEADER));
    ui.session(|c, _, _| c.scroll_transcript_by(px(12.)));
    ui.step(|d, _, cx| d.switch_language(Locale::Zh, cx));
    ui.advance_frame(16);
    assert_eq!(inset(), px(crate::ui::HEADER - 12.));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn reversing_the_wheel_after_an_outline_jump_keeps_the_same_turn_in_view(cx: &mut TestAppContext) {
    let mut ui = Ui::with_size(cx, gpui::size(px(1500.), px(900.)));
    ui.session(|session, _, cx| crate::desktop::sample_history::populate(session, cx));
    let (list, item) = ui.session(|c, _, _| (c.list.clone(), c.activity.turns[201].item));
    let marker = ui.bounds("turn-marker-201");
    ui.cx.simulate_click(marker.center(), Default::default());
    assert_eq!(list.logical_scroll_top().item_ix, item);
    let top = || list.bounds_for_item(item).unwrap().top();
    let start = top();
    assert_eq!(start, list.viewport_bounds().top() + px(crate::ui::HEADER));
    for (lines, moved) in [(-1., 20.), (2., -20.)] {
        ui.scroll(
            list.viewport_bounds().center(),
            gpui::ScrollDelta::Lines(point(0., lines)),
        );
        ui.advance_frame(400);
        assert!((start - top() - px(moved)).abs() < px(0.1));
    }
    ui.click("turn-marker-201");
    assert_eq!(top(), start);
    ui.cx.simulate_keystrokes("pagedown");
    assert!(list.logical_scroll_top().item_ix > item);
}

#[cfg(debug_assertions)]
#[gpui::test]
fn outline_lines_expand_around_the_pointer(cx: &mut TestAppContext) {
    let mut ui = Ui::with_size(cx, gpui::size(px(1500.), px(900.)));
    ui.session(|session, _, cx| crate::desktop::sample_history::populate(session, cx));
    ui.step(|_, _, _| {});
    let idle = ui.bounds("turn-line-200");
    assert_eq!(idle.size.width, px(11.));
    ui.hover(idle.center());
    for (selectors, width) in [
        (["turn-line-199", "turn-line-201"], 35.),
        (["turn-line-198", "turn-line-202"], 25.),
        (["turn-line-197", "turn-line-203"], 18.),
        (["turn-line-196", "turn-line-204"], 11.),
    ] {
        for selector in selectors {
            let line = ui.bounds(selector);
            assert_eq!(line.left(), idle.left());
            assert_eq!(line.size.width, px(width));
        }
    }
    assert_eq!(ui.bounds("turn-line-200").size.width, px(46.));
    ui.hover(point(px(1.), px(1.)));
    assert_eq!(ui.cx.debug_bounds("turn-line-200"), Some(idle));
}

#[gpui::test]
fn streaming_keeps_reading_position_and_outline_drag_resizes(cx: &mut TestAppContext) {
    // Given a reader partway through a thousand messages.
    let mut ui = Ui::new(cx);
    ui.session(|session, _, cx| {
        crate::desktop::sample_history::populate(session, cx);
    });

    // When more text arrives at the end.
    ui.session(|session, _, cx| {
        session.list.bounds_for_item(400).unwrap();
        let mut frame = session.frame.clone();
        Arc::make_mut(&mut frame.live[0])
            .body
            .push_str(&"继续输出\n".repeat(40));
        session.update(frame, cx);
    });
    // Then the viewport stays on the same message.
    let target = ui.step(|desktop, _, _| {
        let session = &desktop.sessions[&desktop.active.unwrap()];
        assert!(!session.list.is_following_tail());
        assert_eq!(session.list.logical_scroll_top().item_ix, 400);
        let rail = desktop
            .session_layout
            .scroll
            .0
            .borrow()
            .base_handle
            .bounds();
        assert!(rail.size.height >= px(60.));
        assert!(rail.right() <= session.list.viewport_bounds().left());
        rail.center() - point(px(0.), px(24.))
    });

    // When a reader jumps via the outline and drags the left edge inward.
    ui.cx.simulate_click(target, Default::default());
    let (mut position, width) = ui.session(|session, _, _| {
        let item = session.list.logical_scroll_top().item_ix;
        assert_ne!(item, 400);
        assert!(item.is_multiple_of(2));
        let bounds = session.list.viewport_bounds();
        (
            point(bounds.left() + px(5.), bounds.center().y),
            bounds.size.width,
        )
    });
    let button = gpui::MouseButton::Left;
    ui.cx
        .simulate_mouse_down(position, button, Default::default());
    // Stay above the minimum session width even with the outline and sidebar visible.
    let inset = px(8.);
    position.x += inset;
    ui.cx
        .simulate_mouse_move(position, button, Default::default());
    ui.cx
        .simulate_mouse_up(position, button, Default::default());

    // Then both margins grow equally and tail following can resume.
    ui.session(|session, w, _| {
        let bounds = session.list.viewport_bounds();
        assert_eq!(bounds.size.width, width - inset * 2.);
        assert!(bounds.right() <= w.viewport_size().width);
        session.list.set_follow_mode(gpui::FollowMode::Tail);
    });
    ui.session(|session, _, _| {
        assert!(session.list.is_following_tail());
        session
            .list
            .bounds_for_item(session.list.item_count() - 1)
            .unwrap();
    });
}

#[gpui::test]
fn streaming_keeps_an_earlier_page_visible(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    // Given a reader on an earlier page of a long reply.
    let page = ui.session(|session, _, cx| {
        crate::desktop::sample_history::populate(session, cx);
        let mut frame = session.frame.clone();
        Arc::make_mut(&mut frame.live[0])
            .body
            .push_str(&"\n\n继续输出 **测试** `let n = 1;`".repeat(500));
        session.update(frame, cx);
        let page = session.list.item_count().checked_sub(12).unwrap();
        assert!(matches!(session.activity.item(page), Item::Slice(_, _)));
        session.scroll_to(page, px(0.));
        page
    });
    // When more paragraphs arrive.
    ui.session(|session, _, cx| {
        session.list.bounds_for_item(page).unwrap();
        let mut frame = session.frame.clone();
        Arc::make_mut(&mut frame.live[0])
            .body
            .push_str(&"\n\n继续输出 **测试** `let n = 1;`".repeat(16));
        session.update(frame, cx);
    });
    ui.session(|session, _, _| {
        assert!(!session.list.is_following_tail());
        // Then the first visible page is unchanged.
        assert_eq!(session.list.logical_scroll_top().item_ix, page);
        assert!(session.list.bounds_for_item(page).is_some());
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn multiple_patch_headers_have_distinct_accessibility_nodes(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_accessibility_activation();
    let raw = ["demo.txt", "示例.md"].map(|name| {
        format!("diff --git a/{name} b/{name}\n--- a/{name}\n+++ b/{name}\n@@ -1 +1 @@\n-old\n+new\n")
    }).concat();
    ui.session(|session, _, _| {
        session.dock.select(Some(crate::desktop::Tool::Patch));
        session.patch.loaded(Ok(Diff::git(raw)), false);
    });
    ui.cx.update(|w, cx| {
        w.simulate_next_frame(cx);
        assert!(w.is_a11y_active());
    });
    assert!(ui.visible("copy-patch"));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn copying_selected_patch_text_clears_the_workbench_selection(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let diff = "- old\n+ 新版本";
    ui.session(|session, _, cx| {
        cx.set_reduce_motion(true);
        session.dock.select(Some(crate::desktop::Tool::Patch));
        session
            .patch
            .loaded(Ok(Diff::git(format!("{diff}\n"))), false);
    });
    let text = ui.bounds("text-0-0-0");
    ui.cx
        .simulate_click(text.origin + point(px(16.), px(16.)), Default::default());
    ui.session(|c, w, _| {
        assert!(c.patch.reading.has_anchor(), "{text:?}");
        assert!(c.dock.focus.is_focused(w));
        assert_eq!(c.dock.selection, Panel::Patch);
    });
    ui.cx.simulate_keystrokes("secondary-a");
    ui.session(|c, _, _| assert_eq!(c.patch.reading.selected(0), Some(diff)));
    ui.cx.simulate_keystrokes("secondary-c");
    crate::ui::assert_clipboard(&ui.cx, diff);
    ui.session(|c, _, _| assert!(!c.patch.reading.has_anchor()));
    assert!(ui.visible("copied-toast"));
}

#[gpui::test]
fn file_patch_and_workbench_trace_tabs(cx: &mut TestAppContext) {
    use crate::desktop::Tool;
    let mut ui = Ui::new(cx);
    ui.session(|session, _, cx| {
        let mut frame = session.frame.clone();
        frame.levels.phase = AppPhase::Idle;
        frame.live.clear();
        // Given a failed edit between two successful edits.
        let mut file = crate::model::FileChange {
            path: "示例 文件.rs".into(),
            ..Default::default()
        };
        file.append("- old\n+ new", false);
        file.append("目标内容不唯一", true);
        file.append("- new\n+ final", false);
        Arc::make_mut(&mut frame.history).files = Arc::new(vec![file]);
        session.update(frame, cx);
        session
            .files
            .toggle("示例 文件.rs", &session.frame.history.files);
        session.dock.select(Some(Tool::Changes));
    });
    ui.session(|session, _, _| {
        session.files.state.bounds_for_item(2).unwrap();
        assert_eq!(session.files.state.item_count(), 4);
        session.dock.select(Some(Tool::Patch));
        session.patch.loaded(
            Ok(Diff::git("- 原内容\n+ 新内容\n".repeat(24 * 120))),
            false,
        );
    });
    ui.step(|desktop, _, _| {
        let session = desktop.active_session_mut().unwrap();
        session.patch.list.bounds_for_item(0).unwrap();
        assert_eq!(session.patch.list.item_count(), 120);
        use crate::model::timeline::{Kind, Run, Span};
        session.trace = crate::desktop::session::trace::TracePanel::from_runs(vec![Run {
            id: "trace-fixture".into(),
            at: 0,
            total: Default::default(),
            models: Default::default(),
            stats: oven_app::trace::TraceStats {
                elapsed_ms: 250,
                steps: 1,
                ..Default::default()
            },
            damaged: 0,
            tasks: Arc::new(vec![Default::default()]),
            spans: Arc::new(vec![Span {
                turn: (oven_app::AgentId(1), oven_app::TurnId(1)),
                parent: None,
                summary: String::new(),
                origin: 0,
                event: 0,
                task: 0,
                kind: Kind::Step(1),
                start_ms: 10,
                duration_ms: 240,
                status: None,
            }]),
        }]);
        session.dock.select(Some(Tool::Trace));
    });
    ui.cx.update(|window, _| window.refresh());
    ui.session(|session, _, _| {
        assert_eq!(session.panel(), Panel::Session);
        assert_eq!(session.dock.tabs, [Tool::Changes, Tool::Patch, Tool::Trace]);
        assert_eq!(session.dock.active, Some(Tool::Trace));
    });
    ui.cx.simulate_keystrokes("secondary-shift-b");
    ui.session(|session, _, _| assert!(!session.dock.open));
    ui.cx.simulate_keystrokes("secondary-shift-b");
    ui.session(|session, _, _| {
        assert!(session.dock.open);
        assert_eq!(session.dock.active, Some(Tool::Trace));
        assert_eq!(session.patch.list.item_count(), 120);
    });
}

#[gpui::test]
fn search_wraps_between_visible_results_in_large_history(cx: &mut TestAppContext) {
    use crate::desktop::{sample_history, sessions::Target, sidebar::SearchTarget};
    // Given more matching results than the sidebar can render at once.
    let mut ui = Ui::new(cx);
    ui.step(sample_history::search);

    for (key, index) in [("up", sample_history::COUNT - 1), ("down", 0)] {
        // When keyboard navigation wraps across the list boundary.
        ui.cx.simulate_keystrokes(key);

        // Then the selected session is fully visible below the workspace heading.
        ui.step(|d, _, _| {
            let Some(SearchTarget::Session(Target::Saved(_, id))) = &d.sidebar.search_target else {
                panic!("expected a saved session")
            };
            assert_eq!(id, &format!("fixture-{index:04}"));
            let scroll = d.sidebar.result_scroll.0.borrow();
            let size = scroll.last_item_size.unwrap();
            let height = size.contents.height / (sample_history::COUNT + 1) as f32;
            let top = scroll.base_handle.offset().y + height * (index + 1) as f32;
            assert!(top >= px(-1.) && top + height <= size.item.height + px(1.));
        });
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn message_size_reflows_tables_and_code_without_resizing_controls(cx: &mut TestAppContext) {
    use runtime::preferences::General;
    let mut ui = Ui::new(cx);
    ui.update_frame(|frame| {
        let body = "|Item|Count|\n|---|---|\n|订单|42|\n\n```rust\nlet n = 42;\n```";
        frame.live = vec![Block::assistant(body)];
    });
    let mut measure = |font_size| {
        ui.step(|d, _, cx| {
            d.apply_general(
                General {
                    font_size,
                    ..Default::default()
                },
                cx,
            )
        });
        ui.advance_frame(16);
        let mut height = |name| {
            ui.cx
                .debug_bounds(name)
                .unwrap_or_else(|| panic!("missing {name}"))
                .size
                .height
        };
        (
            height("table-grid-0-true-0"),
            height("code-block-0-4"),
            height("copy-code-0-4"),
            height("composer"),
        )
    };
    let small = measure(12);
    let large = measure(22);
    assert!(large.0 > small.0, "table height: {small:?} vs {large:?}");
    assert!(large.1 > small.1, "code height: {small:?} vs {large:?}");
    assert_eq!((small.2, small.3), (large.2, large.3));
    assert_eq!(measure(12), small);
}

#[cfg(debug_assertions)]
#[gpui::test]
fn wide_table_keeps_columns_aligned_and_position_while_streaming(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let row = "| src/lib.rs | 甲 | 乙 | 丙 | 丁 | 戊 | 己 |\n";
    ui.session(|session, _, cx| {
        let mut frame = session.frame.clone();
        let table = format!("a|b|c|d|e|f|g\n--|--|--|--|--|--|--\n{}", row.repeat(100));
        frame.live = vec![Block::assistant(table)];
        session.update(frame, cx);
        session.list.scroll_to(gpui::ListOffset {
            item_ix: 0,
            // Keep just one continuation visible. All continuations share a selector.
            offset_in_item: px(80.),
        });
        assert!(matches!(session.activity.item(1), Item::Slice(_, _)));
    });
    let first = "table-grid-0-true-0";
    let next = "table-grid-0-false-0";
    let top = ui.bounds(first);
    let second = ui.bounds(next);
    assert_eq!(top.bottom(), second.top());
    ui.scroll(
        top.center(),
        gpui::ScrollDelta::Pixels(point(px(-36.), px(0.))),
    );
    let left = ui.bounds(first).left();
    assert!(left < top.left());
    assert_eq!(left, ui.bounds(next).left());
    ui.update_frame(|frame| {
        Arc::make_mut(&mut frame.live[0]).body.push_str(row);
    });
    assert_eq!(ui.bounds(next).origin, point(left, second.top()));
    ui.session(|session, _, _| session.list.set_follow_mode(gpui::FollowMode::Tail));
    let card = ui.bounds("composer");
    ui.session(|session, _, _| {
        let last = session
            .list
            .bounds_for_item(session.list.item_count() - 1)
            .unwrap();
        assert!(card.top() < session.list.viewport_bounds().bottom());
        assert!((card.top() - last.bottom() - px(16.)).abs() <= px(1.));
    });
}

#[gpui::test]
#[ignore = "manual headless GPUI frame benchmark"]
fn measure_streaming_frames(cx: &mut TestAppContext) {
    use crate::desktop::sample_history;
    use std::time::Instant;
    let mut ui = Ui::new(cx);
    for (scene, start, append) in [
        (
            "prose",
            "一段 **说明** 和 `code`。\n\n".repeat(500),
            "追加一段。\n\n",
        ),
        (
            "table",
            sample_history::table(),
            sample_history::TABLE_APPEND,
        ),
    ] {
        ui.session(|session, _, cx| {
            let mut frame = session.frame.clone();
            frame.start_turn();
            frame.live = vec![Block::assistant(start)];
            session.update(frame, cx);
            session.list.set_follow_mode(gpui::FollowMode::Tail);
        });
        let mut samples = vec![];
        for i in 0..13 {
            let start = Instant::now();
            ui.update_frame(|frame| {
                Arc::make_mut(&mut frame.live[0]).body.push_str(append);
            });
            if i >= 2 {
                samples.push(start.elapsed());
            }
        }
        samples.sort_unstable();
        eprintln!(
            "{scene} update + redraw median {:?}, max {:?}",
            samples[5], samples[10]
        );
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn answer_selection_tracks_words_lines_and_rendered_blocks(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton::Left, MouseDownEvent};

    let mut ui = Ui::new(cx);
    ui.update_frame(|frame| {
        frame.live = vec![Block::assistant("**alpha** beta\nsecond\n\n中文 end")];
    });
    let first = ui.bounds("text-0-0-0");
    let second = ui.bounds("text-0-0-1");
    let start = first.origin + point(px(1.), px(5.));
    let end = second.origin + point(px(1.), px(5.));
    let down = |position, click_count| MouseDownEvent {
        position,
        button: Left,
        click_count,
        ..Default::default()
    };
    let selected = |ui: &mut Ui| ui.session(|c, _, _| c.reading.selected(0).map(str::to_owned));
    ui.cx.simulate_event(down(end, 2));
    assert_eq!(selected(&mut ui).as_deref(), Some("中文"));
    ui.cx.simulate_mouse_move(start, Left, Default::default());
    ui.cx.simulate_mouse_up(start, Left, Default::default());
    // A new drag originating outside the answer must not move the previous selection.
    ui.cx.simulate_mouse_move(end, Left, Default::default());
    assert_eq!(
        selected(&mut ui).as_deref(),
        Some("alpha beta\nsecond\n中文")
    );
    let original = selected(&mut ui);
    ui.cx.simulate_keystrokes("secondary-c");
    assert_eq!(cx.read_from_clipboard().unwrap().text(), original);
    assert_eq!(selected(&mut ui), None);
    assert!(!ui.visible("selection-copy"));
    assert!(ui.visible("copied-toast"));

    ui.cx.simulate_event(down(start, 3));
    ui.cx.simulate_mouse_up(start, Left, Default::default());
    assert_eq!(selected(&mut ui).as_deref(), Some("alpha beta\n"));
    ui.cx.simulate_click(
        end,
        Modifiers {
            shift: true,
            ..Default::default()
        },
    );
    assert_eq!(selected(&mut ui).as_deref(), Some("alpha beta\nsecond\n"));
    ui.cx.simulate_keystrokes("secondary-a secondary-c");
    crate::ui::assert_clipboard(&ui.cx, "alpha beta\nsecond\n中文 end");
    ui.cx.simulate_keystrokes("escape");
    assert_eq!(selected(&mut ui), None);
}

#[cfg(debug_assertions)]
#[gpui::test]
fn repeated_select_all_includes_list_markers_and_streamed_items(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.update_frame(|frame| {
        frame.live = vec![Block::assistant("- [x] 一\n- 二")];
    });
    ui.click("text-0-0-1");
    ui.cx.simulate_keystrokes("secondary-a");
    ui.session(|session, _, cx| {
        assert_eq!(session.reading.selected(0), Some("☑  一\n•  二"));
        let mut frame = session.frame.clone();
        Arc::make_mut(&mut frame.live[0]).body.push_str("\n- 三");
        session.update(frame, cx);
    });
    ui.cx.simulate_keystrokes("secondary-a secondary-c");
    crate::ui::assert_clipboard(&ui.cx, "☑  一\n•  二\n•  三");
}

#[cfg(debug_assertions)]
#[gpui::test]
fn answer_selection_copies_virtual_pages_once_and_follows_new_text(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let row = "| src/lib.rs | **中文** |\n";
    ui.session(|session, _, cx| {
        let mut frame = session.frame.clone();
        let table = format!(
            "File|Label\n--|--\n{}\n```rs\n    let answer = 42;\n```\n\nDone",
            row.repeat(60)
        );
        frame.live = vec![Block::assistant(table)];
        session.update(frame, cx);
        session.list.scroll_to(gpui::ListOffset::default());
        assert!(matches!(session.activity.item(1), Item::Slice(_, _)));
    });
    let header = ui.bounds("text-0-0-0");
    ui.cx.simulate_click(header.center(), Default::default());
    ui.cx.simulate_keystrokes("secondary-a secondary-c");
    let expected = format!(
        "File\tLabel\n{}    let answer = 42;\nDone",
        "src/lib.rs\t中文\n".repeat(60)
    );
    crate::ui::assert_clipboard(&ui.cx, &expected);
    ui.session(|session, _, _| assert!(!session.reading.has_anchor()));
    // Start a new selection and keep it through a streaming update.
    ui.cx.simulate_click(header.center(), Default::default());
    ui.cx.simulate_keystrokes("secondary-a");
    ui.session(|session, _, cx| {
        let mut frame = session.frame.clone();
        Arc::make_mut(&mut frame.live[0]).body.push_str(" now");
        session.update(frame, cx);
        assert_eq!(session.reading.selected(0), Some(expected.as_str()));
    });
    ui.cx.simulate_keystrokes("secondary-a secondary-c");
    crate::ui::assert_clipboard(&ui.cx, &(expected + " now"));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn jump_to_latest_floats_above_the_composer(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|session, _, cx| crate::desktop::sample_history::populate(session, cx));
    ui.step(|_, _, _| {});
    let button = ui.bounds("jump-latest");
    let composer = ui.bounds("composer");
    assert!(button.bottom() < composer.top());
    let header = ui.bounds("session-header");
    ui.session(|session, _, _| {
        assert_eq!(session.reading.glass.header.get(), Some(header));
        assert_eq!(session.reading.glass.latest.get(), Some(button));
        assert_eq!(session.list.viewport_bounds().top(), header.top());
        assert!(
            session
                .list
                .bounds_for_item(400)
                .unwrap()
                .intersects(&header)
        );
    });
    ui.cx.simulate_click(button.center(), Default::default());
    ui.session(|session, _, _| assert!(session.list.is_following_tail()));
    assert!(!ui.visible("jump-latest"));
    ui.session(|session, _, _| assert!(session.reading.glass.latest.get().is_none()));
    assert_eq!(ui.cx.debug_bounds("composer"), Some(composer));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn compacting_is_a_transient_activity_even_without_new_messages(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.update_frame(|frame| {
        Arc::make_mut(&mut frame.history).blocks =
            vec![Block::user("hello"), Block::assistant("ok")];
    });
    for next in [
        AppPhase::Idle,
        AppPhase::Running {
            turn_id: TurnId::next(),
        },
    ] {
        ui.session(|session, _, cx| {
            let mut frame = session.frame.clone();
            frame.levels.phase = AppPhase::Compacting { id: TurnId::next() };
            session.update(frame, cx);
            assert_eq!(session.list.item_count(), 3);
            assert_eq!(session.activity.item(2), Item::Compacting);
        });
        let status = ui.bounds("compacting");
        assert!(status.top() >= ui.bounds("user-bubble-0").bottom());
        assert!(status.bottom() <= ui.bounds("composer").top());
        assert!(ui.visible("process-shimmer"));
        ui.session(|session, _, cx| {
            let mut frame = session.frame.clone();
            frame.levels.phase = next;
            session.update(frame, cx);
            assert_eq!(session.list.item_count(), 2);
        });
        assert!(!ui.visible("compacting"));
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn long_user_messages_fold_by_visible_lines_and_copy_in_full(cx: &mut TestAppContext) {
    use crate::runtime::preferences::Appearance;
    let mut ui = Ui::new(cx);
    let six = "一\n二\n三\n四\n五\n六";
    let long = format!("{six}\n七\n八\n九");
    for appearance in [Appearance::Light, Appearance::Dark] {
        ui.set_appearance(appearance);
        for size in [crate::minimum_size(), gpui::size(px(1080.), px(760.))] {
            ui.cx.simulate_resize(size);
            let mut show = |text: &str| {
                ui.update_frame(|frame| {
                    Arc::make_mut(&mut frame.history).blocks = vec![Block::user(text)];
                });
                (
                    ui.bounds("user-bubble-0"),
                    ui.cx.debug_bounds("user-toggle-0"),
                )
            };
            let (full, toggle) = show(six);
            assert!(toggle.is_none());
            let (wrapped, toggle) = show(&"这是一段没有换行的消息。".repeat(45));
            assert!(toggle.is_some());
            assert!(wrapped.size.height <= full.size.height + px(1.));
            let (folded, _) = show(&long);
            assert_eq!(full.size.height, folded.size.height);
            let toggle = ui.bounds("user-toggle-0");
            ui.cx.simulate_click(toggle.center(), Default::default());
            let expanded = ui.bounds("user-bubble-0");
            assert!(expanded.size.height > folded.size.height);
            ui.click("user-toggle-0");
            assert_eq!(ui.bounds("user-bubble-0").size, folded.size);
            ui.hover(folded.center());
            ui.click("message-copy-0");
            crate::ui::assert_clipboard(&ui.cx, &long);
        }
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn wrapped_paste_pages_are_bounded_and_can_be_collapsed(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.update_frame(|frame| {
        Arc::make_mut(&mut frame.history).blocks = vec![Block::user("中".repeat(3_333_334))];
    });
    let bubble = ui.bounds("user-bubble-0");
    let line_height = ui.step(|d, _, _| d.theme.session_size + 9.);
    assert!(bubble.size.height <= px(6. * line_height + 19.));
    let toggle = ui.bounds("user-toggle-0");
    ui.cx.simulate_click(toggle.center(), Default::default());
    let next = ui.bounds("user-next-0");
    ui.cx.simulate_click(next.center(), Default::default());
    // The first character crossing the byte limit starts on the next page.
    assert!(ui.visible("text-0-8190-0"));
    ui.click("user-prev-0");
    assert!(ui.visible("text-0-0-0"));
    ui.click("user-toggle-0");
    assert!(!ui.visible("user-next-0"));
    assert_eq!(ui.bounds("user-bubble-0").size, bubble.size);
}

#[cfg(debug_assertions)]
#[gpui::test]
fn resize_indicator_stays_on_hover_and_fades_after_leaving(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.update_frame(|frame| {
        frame.live.push(Block::user("Hello"));
    });
    let handle = ui.bounds("session-right");
    ui.hover_for(handle.center(), 1000);
    assert!(ui.visible("session-width-indicator"));
    let away = point(px(1.), px(1.));
    ui.hover_for(away, 60);
    assert!(ui.visible("session-width-indicator"));
    ui.hover_for(handle.center(), 500);
    assert!(ui.visible("session-width-indicator"));
    ui.hover_for(away, 120);
    assert!(!ui.visible("session-width-indicator"));
    assert_eq!(ui.cx.debug_bounds("session-right"), Some(handle));

    let button = gpui::MouseButton::Left;
    let start = handle.center();
    let end = start - point(px(20.), px(0.));
    ui.hover(start);
    ui.cx.simulate_mouse_down(start, button, Default::default());
    ui.cx.simulate_mouse_move(end, button, Default::default());
    ui.advance_frame(500);
    assert!(ui.visible("session-width-indicator"));
    ui.cx.simulate_mouse_up(end, button, Default::default());
    ui.advance_frame(500);
    assert!(ui.visible("session-width-indicator"));
    let resized = ui.bounds("session-right");
    assert!(resized.left() < handle.left() && resized.contains(&end));
    ui.step(|_, _, cx| cx.set_reduce_motion(true));
    ui.hover(away);
    assert!(!ui.visible("session-width-indicator"));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn transcript_extends_behind_usage_and_clears_the_draft_at_the_tail(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, _, cx| {
        d.git_branch = Some("meta".into());
        cx.set_reduce_motion(true);
    });
    let list = ui.session(|session, _, cx| {
        let mut frame = session.frame.clone();
        let code = format!("```text\n{}```", "Scheduler._prepare_batch\n".repeat(80));
        Arc::make_mut(&mut frame.history).blocks = vec![Block::assistant(code)];
        session.update(frame, cx);
        session.list.clone()
    });
    for size in [crate::minimum_size(), gpui::size(px(1440.), px(900.))] {
        ui.cx.simulate_resize(size);
        for (draft, expanded) in [
            ("", false),
            ("first\nsecond\nthird", false),
            ("expanded", true),
        ] {
            ui.session(|session, _, cx| {
                session.composer.expanded = expanded;
                session.set_draft(draft, cx);
                list.scroll_to(gpui::ListOffset::default());
            });
            let usage = ui.bounds("composer-usage");
            let viewport = list.viewport_bounds();
            assert_eq!(viewport.bottom(), size.height);
            assert!(usage.bottom() < viewport.bottom());
            // Sample the code background below the transparent usage row.
            let sample = point(usage.center().x, usage.bottom() + px(3.));
            ui.step(|d, w, _| {
                let p = sample.scale(w.scale_factor());
                let row = usage.scale(w.scale_factor());
                let code = gpui::Background::from(gpui::rgb(d.theme.faint));
                let quads = w.painted_quads();
                assert!(quads.iter().any(|q| q.background == code
                    && q.bounds.contains(&p)
                    && q.content_mask.bounds.contains(&p)));
                assert!(!quads.iter().any(|q| q.bounds == row));
                assert!(quads.iter().any(|q| q.background.as_solid().is_none()
                    && q.bounds.top() < row.top()
                    && q.bounds.contains(&p)));
                list.set_follow_mode(gpui::FollowMode::Tail);
            });
            if expanded {
                assert!(ui.visible("format-bar"));
                continue;
            }
            let card = ui.bounds("composer");
            let last = list.bounds_for_item(list.item_count() - 1).unwrap();
            assert!((card.top() - last.bottom() - px(16.)).abs() <= px(1.));
        }
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn compacted_history_keeps_earlier_turns_read_only_and_folds_the_summary(cx: &mut TestAppContext) {
    use crate::model::Projection;
    use oven_app::{ContextArchive, HistoryEntry};
    use oven_llm::Message;

    if !runtime::tests::in_test_home(
        "desktop::gpui_tests::reading::compacted_history_keeps_earlier_turns_read_only_and_folds_the_summary",
    ) {
        return;
    }
    let directory = oven_app::dirs::sessions_dir()
        .unwrap()
        .join("compact.assets/contexts/1");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("last"), 1u32.to_le_bytes()).unwrap();
    for (page, question) in [("0", "oldest question"), ("1", "old question")] {
        let data = [
            Message::user_text(question),
            Message::assistant_text("old answer"),
        ]
        .into_iter()
        .map(|m| {
            let mut row = serde_json::to_value(m).unwrap();
            row["timestamp"] = 1.into();
            row["type"] = "message".into();
            row.to_string()
        })
        .collect::<Vec<_>>()
        .join("\n");
        std::fs::write(directory.join(page), data).unwrap();
    }
    let mut ui = Ui::new(cx);
    let entry = |message| HistoryEntry {
        timestamp: 1,
        message: Arc::new(message),
        model: None,
        thinking_ms: None,
    };
    let mut state = fixture::state();
    state.levels.session.id = Some("compact".into());
    state.levels.session.persisted = true;
    state.levels.session.archive = Some(ContextArchive {
        segments: 1,
        first_prompt: "old question".into(),
    });
    state.history = vec![
        entry(Message::user_text("preamble\n\nsummary")),
        entry(Message::user_text("new question")),
        entry(Message::assistant_text("new answer")),
    ]
    .into();
    let mut frame = Projection::new(state, None).snapshot();
    ui.session(|s, _, cx| {
        s.update(frame.clone(), cx);
        assert_eq!(s.activity.turns.len(), 1);
    });
    ui.cx.run_until_parked();
    ui.session(|s, _, _| {
        s.archive.attach(&mut frame, &s.frame);
        assert!(Arc::ptr_eq(&frame.history, &s.frame.history));
        assert_eq!(s.activity.turns.len(), 2);
        assert_eq!(s.frame.history.message_count, 3);
        assert!(
            s.frame.history.blocks[..3]
                .iter()
                .all(|b| b.message_index.is_none())
        );
        assert_eq!(s.frame.history.blocks[3].message_index, Some(1));
        assert!(s.archive.expanded.is_none());
        // The first page follows the tail, which can leave navigation above the viewport.
        s.list.scroll_to(gpui::ListOffset::default());
    });
    for (selector, first) in [
        ("archive-earlier", "oldest question"),
        ("archive-newer", "old question"),
    ] {
        ui.click(selector);
        ui.cx.run_until_parked();
        ui.session(|s, _, _| {
            assert_eq!(s.frame.history.blocks[0].body, first);
            assert_eq!(s.frame.history.blocks.len(), 5);
            assert_eq!(s.frame.history.blocks[3].message_index, Some(1));
        });
    }
    for expected in [Some(2), None] {
        ui.click("context-compacted");
        ui.session(|s, _, _| assert_eq!(s.archive.expanded, expected));
    }
}

#[test]
fn preflight_compaction_echoes_the_pending_prompt_once_throughout_the_transition() {
    use crate::model::Projection;
    use oven_app::{CommandResult, ContextArchive, HistoryEntry, Input, QueuedInput};
    use oven_llm::Message;
    let history = |text: &str| {
        Arc::from([HistoryEntry {
            timestamp: 1,
            message: Arc::new(Message::user_text(text)),
            model: None,
            thinking_ms: None,
        }])
    };
    let mut state = fixture::state();
    state.history = history("old");
    let mut projection = Projection::new(state.clone(), None);
    let input = QueuedInput::new(Input::Chat("pending".into()));
    projection.applied(Ok(CommandResult::Submitted(input)));
    let id = TurnId::next();
    for phase in [
        AppPhase::Preparing,
        AppPhase::Compacting { id },
        AppPhase::Preparing,
        AppPhase::Running { turn_id: id },
    ] {
        state.levels.phase = phase;
        projection.reconcile(&state);
        let frame = projection.snapshot();
        assert_eq!(frame.history.blocks.len(), 2);
        assert_eq!(frame.history.blocks[1].body, "pending");
        assert_eq!(
            frame.history.blocks[0].summary,
            state.levels.session.archive.is_some()
        );
        if matches!(state.levels.phase, AppPhase::Compacting { .. }) {
            state.levels.session.archive = Some(ContextArchive {
                segments: 1,
                first_prompt: "old".into(),
            });
            state.history = history("summary");
        }
    }
}
