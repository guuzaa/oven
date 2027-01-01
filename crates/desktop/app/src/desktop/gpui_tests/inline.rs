use super::*;
use crate::ui::input::inline::{Item as InlineItem, OBJECT};
use gpui::{MouseButton::Left, MouseDownEvent};

#[gpui::test]
fn quoting_multiple_passages_focuses_the_draft_without_scrolling(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|session, _, cx| {
        let mut frame = session.frame.clone();
        frame.live = vec![Block::assistant(format!(
            "alpha beta\n\n中文 text\n\n{}",
            "More text\n\n".repeat(60)
        ))];
        session.update(frame, cx);
        session.list.scroll_to(gpui::ListOffset::default());
        session.set_draft("关于", cx);
    });
    for (i, block) in ["text-0-0-0", "text-0-0-1"].into_iter().enumerate() {
        let before = ui.bounds(block);
        let position = before.origin + point(px(4.), px(7.));
        ui.click_count(position, 2);
        if i == 0 {
            ui.click("selection-quote");
        } else {
            ui.cx
                .simulate_mouse_down(position, gpui::MouseButton::Right, Default::default());
            ui.cx
                .simulate_mouse_up(position, gpui::MouseButton::Right, Default::default());
            ui.cx.simulate_keystrokes("down down enter");
        }
        ui.session(|session, w, cx| {
            let f = session.draft(cx);
            assert_eq!(f.items.len(), i + 1);
            assert!(f.focus.is_focused(w));
            assert!(!session.reading.has_anchor());
            assert!(!session.list.is_following_tail());
            assert!(session.submission().is_none());
        });
        assert_eq!(ui.cx.debug_bounds(block), Some(before));
    }
    ui.cx.simulate_input("为什么？");
    ui.session(|c, _, cx| {
        let f = c.draft(cx);
        let oven_app::Input::Chat(message) = f.fragment(0..f.text.len()).input(&c.root) else {
            panic!()
        };
        assert_eq!(message, "关于\n> alpha\n> 中文\n为什么？");
    });
    ui.click("quote-0");
    assert!(!ui.visible("edit-paste"));
    ui.session(|c, _, _| {
        assert_eq!(c.reading.markers((0, 0, 0), "alpha beta"), vec![0..5]);
        assert_eq!(c.reading.markers((0, 0, 1), "中文 text"), vec![0..6]);
    });
    assert!(!ui.visible("text-preview"));
}

#[gpui::test]
fn inline_cut_paste_undo_and_ime(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.edit_draft(|f, w, cx| {
        f.focus.focus(w, cx);
        f.set("👩‍💻".into(), cx);
        f.insert_item(InlineItem::Quote("a\nb".into()), cx);
        f.insert_item(
            InlineItem::File {
                path: "abc.md".into(),
                bytes: None,
            },
            cx,
        );
    });
    ui.cx.simulate_keystrokes("left backspace");
    ui.session(|session, _, cx| assert_eq!(session.draft(cx).items.len(), 1));
    ui.cx
        .simulate_keystrokes("secondary-z secondary-a secondary-x");
    crate::ui::assert_clipboard(&ui.cx, "👩‍💻a\nbabc.md");
    ui.session(|session, _, cx| assert!(session.draft(cx).text.is_empty()));
    ui.cx.simulate_keystrokes("secondary-v");
    ui.edit_draft(|f, w, cx| {
        assert_eq!(f.items.len(), 2);
        assert_eq!(f.text, format!("👩‍💻{OBJECT}{OBJECT}"));
        f.replace_and_mark_text_in_range(Some(5..6), "zh", None, w, cx);
        f.replace_text_in_range(None, "中", w, cx);
        assert_eq!(f.items.len(), 1);
        assert_eq!(f.items[0].at, "👩‍💻中".len());
    });
    ui.cx.simulate_keystrokes("secondary-z");
    ui.session(|session, _, cx| assert_eq!(session.draft(cx).items.len(), 2));
}

fn long_reply_at_tail(ui: &mut Ui) -> gpui::ListState {
    ui.session(|session, _, cx| {
        cx.set_reduce_motion(false);
        let mut frame = session.frame.clone();
        Arc::make_mut(&mut frame.history).blocks = vec![
            Block::user("Question"),
            Block::assistant("Long reply\n\n".repeat(160)),
        ];
        session.update(frame, cx);
        session.list.scroll_to_end();
        session.list.clone()
    })
}

fn jump_to_long_reply(ui: &mut Ui, list: &gpui::ListState) {
    ui.session(|_, _, _| {
        list.scroll_to(gpui::ListOffset {
            item_ix: 1,
            offset_in_item: -px(crate::ui::HEADER),
        })
    });
}

#[gpui::test]
fn wheel_scroll_from_a_long_reply_crosses_the_header_inset(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let list = long_reply_at_tail(&mut ui);
    jump_to_long_reply(&mut ui, &list);
    let top = || list.bounds_for_item(1).unwrap().top();
    let start = top();
    assert_eq!(start, list.viewport_bounds().top() + px(crate::ui::HEADER));
    ui.scroll(
        list.viewport_bounds().center(),
        gpui::ScrollDelta::Lines(point(0., -4.)),
    );
    ui.advance_frame(16);
    let moved = start - top();
    assert!(moved > px(0.) && moved < px(crate::ui::HEADER));
    ui.advance_frame(400);
    assert!((start - top() - px(80.)).abs() < px(0.1));
    assert!(!list.is_following_tail());
}

fn scroll_from_header_inset(ui: &mut Ui, list: &gpui::ListState, item: usize, step: usize) {
    use gpui::ScrollDelta::{Lines, Pixels};

    let anchor = list.logical_scroll_top();
    assert_eq!(anchor.item_ix, item, "step {step}");
    assert_eq!(anchor.offset_in_item, -px(crate::ui::HEADER), "step {step}");
    let top = || list.bounds_for_item(item).unwrap().top();
    let start = top();
    // A small first step still ends above the row start. Passing that negative
    // offset directly to GPUI's forward seek used to panic.
    let (delta, ms) = match step % 4 {
        0 => (Lines(point(0., -1.)), 16),
        1 => (Pixels(point(px(0.), px(-6.))), 8),
        2 => (Lines(point(0., -1.)), 1),
        _ => (Lines(point(0., 1.)), 16),
    };
    ui.scroll(list.viewport_bounds().center(), delta);
    ui.advance_frame(ms);
    let moved = start - top();
    assert!(
        moved.abs() < px(crate::ui::HEADER),
        "step {step}: {moved:?}"
    );
    match delta {
        Pixels(amount) => assert!((moved + amount.y).abs() < px(0.1), "step {step}: {moved:?}"),
        Lines(lines) => assert!(moved * lines.y < px(0.), "step {step}: {moved:?}"),
    }
}

#[gpui::test]
fn immediate_scroll_after_repeated_long_reply_jumps(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let list = long_reply_at_tail(&mut ui);
    for step in 0..24 {
        ui.session(|session, _, _| session.list.scroll_to_end());
        jump_to_long_reply(&mut ui, &list);
        scroll_from_header_inset(&mut ui, &list, 1, step);
        ui.advance_frame(400);
    }
}

#[gpui::test]
fn immediate_scroll_after_repeated_outline_jumps(cx: &mut TestAppContext) {
    let mut ui = Ui::with_size(cx, gpui::size(px(1500.), px(900.)));
    let (list, targets) = ui.session(|session, _, cx| {
        cx.set_reduce_motion(false);
        crate::desktop::sample_history::populate(session, cx);
        let targets = [
            ("turn-marker-201", 201),
            ("turn-marker-198", 198),
            ("turn-marker-205", 205),
            ("turn-marker-199", 199),
            ("turn-marker-203", 203),
            ("turn-marker-200", 200),
        ]
        .map(|(marker, turn)| (marker, session.activity.turns[turn].item));
        (session.list.clone(), targets)
    });
    // Jump again before the previous wheel animation can settle.
    for (step, (marker, item)) in targets.into_iter().cycle().take(120).enumerate() {
        ui.click(marker);
        scroll_from_header_inset(&mut ui, &list, item, step);
    }
    ui.advance_frame(400);
}

#[gpui::test]
fn reopening_a_quote_near_the_start_of_a_reply_keeps_it_below_the_header(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|c, _, cx| {
        let mut frame = c.frame.clone();
        Arc::make_mut(&mut frame.history).blocks = vec![
            Block::user("Question"),
            Block::assistant(format!(
                "Intro\n\nQuoted text\n\n{}",
                "More text\n\n".repeat(100)
            )),
        ];
        c.update(frame, cx);
        c.list.scroll_to(Default::default());
    });
    let block = "text-1-0-1";
    let position = ui.bounds(block).origin + point(px(5.), px(8.));
    ui.click_count(position, 2);
    ui.click("selection-quote");
    ui.session(|c, _, _| c.list.scroll_to_end());
    assert!(!ui.visible(block));
    ui.click_and_wait("quote-0", 32);
    let top = ui.session(|c, _, _| c.list.viewport_bounds().top());
    let quoted = ui.bounds(block);
    assert!((quoted.top() - top - px(crate::ui::HEADER + 24.)).abs() < px(1.));
}

#[gpui::test]
fn long_answers_scroll_in_full_without_a_fold_control(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_accessibility_activation();
    for body in [
        "一段中文回答。\n\n```rs\nlet a = 1;\n```\n\n```rs\nlet b = 2;\n```\n\n".repeat(64),
        "## **标题**\n\n一段很长的中文回答，带有 `code`。\n\n".repeat(200),
        "- **中文** · [link](src/main.rs) 👩‍💻\n".repeat(350),
        format!("```rs\n{}```\n", "let value = 0;\n".repeat(500)),
        format!("|a|b|\n|---|---|\n{}", "|中文|long cell|\n".repeat(160)),
        "**一段长中文** [abc](src/lib.rs) 👩‍💻".repeat(250),
    ] {
        ui.update_frame(|frame| {
            Arc::make_mut(&mut frame.history).blocks =
                vec![Block::user("变更"), Block::assistant(body)];
        });
        ui.session(|session, _, _| session.list.scroll_to(Default::default()));
        ui.advance_frame(16);
        if let Some(code) = ui.cx.debug_bounds("code-block-1-0") {
            assert!(code.size.height > px(160.));
        }
        ui.click("jump-latest");
        assert!(!ui.visible("fold-answer-1"));
        ui.session(|session, _, _| {
            assert!(session.list.is_following_tail());
            assert_eq!(session.list.item_count(), session.activity.len());
        });
        assert!(!ui.visible("jump-latest"));
    }
}

#[gpui::test]
fn export_preserves_all_answer_blocks_across_render_slices(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("response.md");
    let answer = "**Result** 中文\n\n".repeat(100);
    ui.session(|session, _, cx| {
        session.root = temp.path().to_path_buf();
        let mut frame = session.frame.clone();
        let mut first = Block::new(BlockKind::Assistant, "# Introduction");
        first.message_index = Some(3);
        let mut last = Block::new(BlockKind::Assistant, answer.clone());
        last.message_index = Some(3);
        Arc::make_mut(&mut frame.history).blocks = vec![
            Block::user("Question"),
            Arc::new(first),
            Arc::new(Block::new(BlockKind::Thinking(None), "secret")),
            Arc::new(last),
        ];
        session.update(frame, cx);
    });
    let list = ui.session(|session, _, _| {
        assert!(session.activity.len() > 5);
        session.list.scroll_to(Default::default());
        session.list.clone()
    });
    ui.assert_visible(&["text-1-0-0", "text-3-0-0"]);
    ui.session(|_, _, _| list.scroll_to_end());
    let last = list.bounds_for_item(list.item_count() - 1).unwrap();
    assert!(!ui.visible("message-more-3"));
    ui.hover_for(last.center(), 500);
    ui.click("message-more-3");
    ui.cx.simulate_keystrokes("up enter");
    assert!(cx.did_prompt_for_new_path());
    cx.simulate_new_path_selection(|_| Some(path.clone()));
    ui.cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        format!("# Introduction\n\n{answer}")
    );
    std::fs::write(&path, "old content".repeat(500)).unwrap();
    ui.click("message-more-3");
    ui.cx.simulate_keystrokes("up enter");
    cx.simulate_new_path_selection(|_| Some(path.clone()));
    ui.cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        format!("# Introduction\n\n{answer}")
    );
    assert!(list.is_following_tail());
}

#[gpui::test]
fn history_image_preview_blocks_draft_edits_and_restores_focus(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let square = fixture::image(320, 320, 230);
    let wide = fixture::image(320, 120, 180);
    ui.update_frame(|frame| {
        frame.live = vec![Arc::new(Block::with_images(
            r#"对比 [Image 1] [Image 2] @"示例 文档.txt""#.into(),
            vec![square.clone(), wide],
        ))];
    });
    ui.cx.simulate_input("草稿");
    ui.cx.run_until_parked();
    let first = ui.bounds("history-image-0-0");
    let second = ui.bounds("history-image-0-1");
    let bubble = ui.bounds("user-bubble-0");
    assert_eq!(first.size, gpui::size(px(86.), px(20.)));
    assert_eq!(first.size, second.size);
    assert_eq!(first.top(), second.top());
    assert!(first.right() < second.left());
    let file = ui.bounds("user-file-0-27");
    assert!(bubble.contains(&first.center()) && bubble.contains(&second.center()));
    assert!(bubble.contains(&file.center()));
    assert!(second.right() < file.left() || second.bottom() < file.top());
    ui.click("history-image-0-0");
    let original = ui.bounds("image-preview-content");
    ui.scroll(
        original.center(),
        gpui::ScrollDelta::Lines(gpui::point(0., 3.)),
    );
    assert!(ui.bounds("image-preview-content").size.width > original.size.width);
    ui.click("reset-image");
    assert_eq!(ui.bounds("image-preview-content"), original);
    ui.click("zoom-in");
    let enlarged = ui.bounds("image-preview-content");
    assert!(enlarged.size.width > original.size.width);
    let start = enlarged.center();
    let end = start + gpui::point(px(48.), px(26.));
    ui.drag(start, end);
    assert_eq!(ui.bounds("image-preview-content").center(), end);
    ui.cx.simulate_keystrokes("right");
    let next = ui.bounds("image-preview-content");
    assert_eq!(next.size, gpui::size(px(320.), px(120.)));
    assert_eq!(next.center(), original.center());
    ui.click("next-image");
    assert_eq!(ui.bounds("image-preview-content"), original);
    ui.cx
        .write_to_clipboard(gpui::ClipboardItem::new_string("隐藏输入".into()));
    ui.cx.simulate_keystrokes("secondary-v");
    ui.step(|d, w, cx| {
        assert_eq!(d.preview.as_ref().and_then(|p| p.current()), Some(&square));
        let field = d.active_session().unwrap().draft(cx);
        assert!(!field.focus.is_focused(w));
        assert_eq!(field.text, "草稿");
    });
    ui.cx.simulate_keystrokes("escape");
    ui.step(|d, w, cx| {
        assert!(d.preview.is_none());
        assert!(d.active_session().unwrap().draft(cx).focus.is_focused(w));
    });
    ui.cx.simulate_input("继续");
    ui.session(|s, _, cx| assert_eq!(s.draft(cx).text, "草稿继续"));
}

#[gpui::test]
fn inline_media_requires_explicit_remote_load(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("pic.png"), fixture::BUTTON_PNG).unwrap();
    ui.session(|session, _, cx| {
        session.root = temp.path().to_path_buf();
        let mut frame = session.frame.clone();
        let body = "![local](pic.png)\n\n![network](https://example.invalid/pic.png)";
        frame.live = vec![Block::assistant(body)];
        session.update(frame, cx);
    });
    ui.cx.run_until_parked();
    ui.step(|_, _, _| {});
    ui.assert_visible(&["answer-image-0-0", "load-media-0-1"]);
    ui.click("answer-image-0-0");
    ui.step(|s, _, _| assert!(s.preview.is_some()));
}

#[gpui::test]
fn inline_long_paste_preserves_every_line_and_restores(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let mut rx = ui.capture_commands(|session, w, cx| {
        session.frame.levels.provider.has_api_key = true;
        session.composer.draft.update(cx, |f, cx| {
            f.focus.focus(w, cx);
        });
    });
    let short = "一\n二\n三\n四\n五\n六";
    let long = format!("{short}\n七\n```\n  🦀\n```");
    ui.cx
        .write_to_clipboard(gpui::ClipboardItem::new_string(short.into()));
    ui.cx.simulate_keystrokes("secondary-v");
    ui.session(|session, _, cx| assert_eq!(session.draft(cx).text, short));
    ui.cx.simulate_keystrokes("secondary-a");
    ui.cx
        .write_to_clipboard(gpui::ClipboardItem::new_string(long.clone()));
    ui.cx.simulate_keystrokes("secondary-v");
    ui.session(|session, _, cx| {
        let f = session.draft(cx);
        assert_eq!(f.text, OBJECT);
        assert!(matches!(&f.items[0].item,InlineItem::Paste{text,lines:10} if text.as_ref()==long));
    });
    ui.click("paste-0");
    ui.step(|d, _, _| {
        assert_eq!(
            d.text_preview.as_ref().map(|p| p.text.as_ref()),
            Some(long.as_str())
        )
    });
    ui.click_and_wait("edit-paste", 320);
    ui.session(|c, w, cx| {
        assert!(c.composer.expanded);
        let field = c.draft(cx);
        assert_eq!(field.text, long);
        assert!(field.items.is_empty());
        assert!(field.focus.is_focused(w));
    });
    ui.cx.simulate_keystrokes("secondary-z escape");
    ui.session(|c, _, cx| assert_eq!(c.draft(cx).text, OBJECT));
    ui.cx.simulate_keystrokes("secondary-a secondary-c");
    crate::ui::assert_clipboard(&ui.cx, &long);
    ui.cx.simulate_keystrokes("backspace secondary-z");
    ui.session(|session, _, cx| {
        session.send(cx);
        let Command::Submit {
            input: oven_app::Input::Chat(text),
        } = rx.try_recv().unwrap()
        else {
            panic!()
        };
        assert_eq!(text, long);
        session.settle_submission(true, 0, &[], cx);
        let field = session.draft(cx);
        assert!(matches!(
            &field.items[0].item,
            InlineItem::Paste { lines: 10, .. }
        ));
    });
    ui.click("remove-paste-0");
    ui.cx
        .write_to_clipboard(gpui::ClipboardItem::new_string("甲".repeat(4097)));
    ui.cx.simulate_keystrokes("secondary-v");
    ui.session(|session, _, cx| {
        let f = session.draft(cx);
        assert!(matches!(
            &f.items[0].item,
            InlineItem::Paste { lines: 1, .. }
        ));
    });
    ui.click("paste-0");
    ui.click("copy-preview");
    assert!(ui.visible("copied-toast"));
    crate::ui::assert_clipboard(&ui.cx, &"甲".repeat(4097));
    ui.cx.simulate_keystrokes("escape");
}

#[gpui::test]
fn external_drop_inserts_mixed_files_once_and_focuses_draft(cx: &mut TestAppContext) {
    use gpui::{ExternalPaths, FileDropEvent};
    let mut ui = Ui::new(cx);
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("测试 图片.png");
    ui.session(|s, _, _| s.root = dir.path().to_owned());
    let file = dir.path().join("文档 01.txt");
    std::fs::write(&image, fixture::BUTTON_PNG).unwrap();
    std::fs::write(&file, "正文").unwrap();
    ui.step(|d, w, cx| {
        d.observe_composer(d.active.unwrap(), cx);
        d.focus.focus(w, cx);
    });
    let position = ui.bounds("composer").center();
    ui.cx.simulate_keystrokes("left");
    let paths = ExternalPaths(vec![file.clone(), image].into());
    ui.cx.simulate_event(FileDropEvent::Entered {
        position,
        paths: paths.clone(),
    });
    ui.cx.simulate_event(FileDropEvent::Exited);
    ui.cx
        .simulate_event(FileDropEvent::Entered { position, paths });
    ui.cx.simulate_event(FileDropEvent::Pending { position });
    ui.cx.simulate_event(FileDropEvent::Submit { position });
    ui.cx.simulate_event(FileDropEvent::Ended);
    ui.cx.run_until_parked();
    ui.session(|s, w, cx| {
        let f = s.draft(cx);
        assert!(f.focus.is_focused(w));
        assert_eq!(f.items.len(), 2);
        assert!(matches!(&f.items[0].item, InlineItem::File { path, .. } if path == &file));
        assert!(matches!(&f.items[1].item, InlineItem::Image(_)));
    });
    ui.cx.simulate_keystrokes("secondary-z");
    ui.session(|s, _, cx| assert!(s.draft(cx).text.is_empty()));
}

#[gpui::test]
fn external_image_paste_replaces_selection_only_on_success(cx: &mut TestAppContext) {
    use gpui::{ClipboardEntry, ClipboardItem, Image, ImageFormat};
    let mut ui = Ui::new(cx);
    ui.step(|d, _, cx| d.observe_composer(d.active.unwrap(), cx));
    ui.cx.simulate_input("原文");
    ui.cx.simulate_keystrokes("secondary-a");
    let png = fixture::BUTTON_PNG;
    for bytes in [&b"invalid"[..], png] {
        ui.cx.write_to_clipboard(ClipboardItem {
            entries: vec![ClipboardEntry::Image(Image::from_bytes(
                ImageFormat::Png,
                bytes.to_vec(),
            ))],
        });
        ui.press_and_settle("secondary-v");
        ui.session(|s, _, cx| {
            let f = s.draft(cx);
            if bytes == png {
                assert_eq!(f.text, OBJECT);
                assert_eq!(f.images().count(), 1);
                assert_eq!(f.caret(), Some(OBJECT.len()));
            } else {
                assert_eq!(f.text, "原文");
                assert_eq!(f.selection(), 0..f.text.len());
            }
        });
    }
    ui.cx.simulate_keystrokes("secondary-z");
    ui.session(|s, _, cx| assert_eq!(s.draft(cx).text, "原文"));
}

#[gpui::test]
fn inline_async_order_and_ime(cx: &mut TestAppContext) {
    use crate::ui::input::inline::Fragment;
    let mut ui = Ui::new(cx);
    ui.session(|session, w, cx| {
        session.composer.draft.update(cx, |f, cx| {
            f.set("前".into(), cx);
            let a = f.begin_import(None);
            let b = f.begin_import(None);
            let mut first = Fragment::default();
            first.push(InlineItem::File {
                path: "a".into(),
                bytes: None,
            });
            let mut second = Fragment::default();
            second.push(InlineItem::File {
                path: "b".into(),
                bytes: None,
            });
            f.finish_import(b, Ok(second), cx);
            assert!(f.items.is_empty());
            f.replace_and_mark_text_in_range(None, "hou", None, w, cx);
            f.finish_import(a, Ok(first), cx);
            assert!(f.items.is_empty());
            f.replace_text_in_range(None, "后", w, cx);
            let oven_app::Input::Chat(text) = f.fragment(0..f.text.len()).input(&session.root)
            else {
                panic!()
            };
            assert_eq!(text, "前@\"a\" @\"b\"后");
            assert_eq!(f.caret(), Some(f.text.len()));
        });
    });
}

#[gpui::test]
fn inline_wraps_without_overlapping_at_minimum_size(cx: &mut TestAppContext) {
    let mut ui = Ui::with_size(cx, crate::minimum_size());
    ui.edit_draft(|f, w, cx| {
        f.focus.focus(w, cx);
        f.set("中👩‍💻文".repeat(3), cx);
        for _ in 0..5 {
            f.insert_item(InlineItem::Quote("quote".into()), cx);
        }
    });
    ui.step(|_, _, _| {});
    let bounds = ui.bounds("composer");
    let mut last = None;
    for selector in ["quote-0", "quote-1", "quote-2", "quote-3", "quote-4"] {
        let rect = ui.bounds(selector);
        assert!(
            rect.is_contained_within(&bounds),
            "{selector} {rect:?} {bounds:?}"
        );
        if let Some(prev) = last {
            assert!(!rect.intersects(&prev));
        }
        last = Some(rect);
    }
}

#[gpui::test]
fn copying_selected_text_dismisses_actions_and_restarts_feedback(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.update_frame(|frame| {
        frame.live = vec![Block::assistant("alpha beta")];
    });
    for context_menu in [false, true] {
        let pos = ui.bounds("text-0-0-0").origin + point(px(4.), px(7.));
        ui.click_count(pos, 2);
        assert!(ui.visible("selection-copy"));
        if context_menu {
            ui.cx
                .simulate_mouse_down(pos, gpui::MouseButton::Right, Default::default());
            ui.cx
                .simulate_mouse_up(pos, gpui::MouseButton::Right, Default::default());
            ui.cx.simulate_keystrokes("down enter");
        } else {
            ui.click("selection-copy");
        }
        crate::ui::assert_clipboard(&ui.cx, "alpha");
        ui.session(|session, _, _| assert!(!session.reading.has_anchor()));
        assert!(!ui.visible("selection-copy"));
        assert!(ui.visible("copied-toast"));
        ui.advance_frame(900);
        assert!(ui.visible("copied-toast"));
    }
    ui.advance_frame(700);
    assert!(!ui.visible("copied-toast"));
}

#[gpui::test]
fn expanded_composer_floats_over_the_new_session_intro(cx: &mut TestAppContext) {
    for reduced_motion in [false, true] {
        let mut ui = Ui::with_size(cx, crate::minimum_size());
        ui.step(|_, _, cx| cx.set_reduce_motion(reduced_motion));
        ui.advance_frame(320);
        let intro = ui.bounds("intro");
        let compact = ui.bounds("composer");
        ui.click("expand-composer");
        for ms in [48, 320] {
            ui.advance_frame(ms);
            let card = ui.bounds("composer");
            assert!(card.top() < compact.top());
            assert_eq!(card.bottom(), compact.bottom());
            assert_eq!(ui.cx.debug_bounds("intro"), Some(intro));
        }
        assert!(ui.bounds("composer").top() < intro.top());
        ui.cx.simulate_input("one\ntwo\nthree");
        ui.advance_frame(32);
        assert_eq!(ui.cx.debug_bounds("intro"), Some(intro));
        ui.cx.simulate_keystrokes("secondary-a backspace escape");
        for ms in [48, 320] {
            ui.advance_frame(ms);
            assert_eq!(ui.cx.debug_bounds("intro"), Some(intro));
        }
        assert_eq!(ui.cx.debug_bounds("composer"), Some(compact));
    }
}

#[gpui::test]
fn rich_draft_formats_and_sends_the_same_markdown_when_expanded(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let mut rx = ui.capture_commands(|c, w, cx| {
        c.frame.levels.provider.has_api_key = true;
        c.composer.draft.update(cx, |f, cx| {
            f.focus.focus(w, cx);
            f.set("需求🦀".into(), cx);
        });
    });
    ui.cx.simulate_keystrokes("secondary-a");
    ui.click("format-bold");
    ui.session(|c, w, cx| {
        let draft = c.draft(cx);
        assert_eq!(draft.text, "**需求🦀**");
        assert_eq!(&draft.text[draft.selection()], "需求🦀");
        assert!(draft.focus.is_focused(w));
    });
    ui.cx.simulate_keystrokes("end");
    ui.click_and_wait("expand-composer", 320);
    ui.cx.simulate_keystrokes("enter");
    ui.click("format-task");
    ui.cx.simulate_input("支持导出");
    ui.cx.simulate_keystrokes("escape");
    ui.session(|c, _, cx| {
        assert!(!c.composer.expanded);
        assert_eq!(c.draft(cx).text, "**需求🦀**\n- [ ] 支持导出");
        assert!(c.submission().is_none());
    });
    ui.cx.simulate_keystrokes("secondary-z secondary-z");
    ui.session(|c, _, cx| assert_eq!(c.draft(cx).text, "**需求🦀**\n"));
    ui.cx
        .simulate_keystrokes("secondary-shift-z secondary-shift-z");
    ui.click_and_wait("expand-composer", 320);
    assert!(rx.try_recv().is_err());
    ui.cx.simulate_keystrokes("secondary-enter");
    fixture::assert_chat(&mut rx, "**需求🦀**\n- [ ] 支持导出");
    ui.session(|c, _, cx| {
        assert!(!c.composer.expanded);
        assert!(c.draft(cx).text.is_empty());
    });
}

#[gpui::test]
fn rich_draft_preserves_items_and_composition_across_modes(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.edit_draft(|f, w, cx| {
        f.set("## **标题**\n".into(), cx);
        f.insert_item(InlineItem::Quote("原文".into()), cx);
        f.focus.focus(w, cx);
    });
    ui.click_and_wait("expand-composer", 320);
    ui.cx.simulate_keystrokes("secondary-a");
    ui.click("format-bullet");
    ui.session(|c, _, cx| {
        let f = c.draft(cx);
        assert_eq!(f.text, format!("- ## **标题**\n- {OBJECT}"));
        assert_eq!(f.items[0].at, f.text.find(OBJECT).unwrap());
    });
    ui.cx.simulate_keystrokes("secondary-z end");
    ui.edit_draft(|f, w, cx| {
        assert_eq!(f.text, format!("## **标题**\n{OBJECT}"));
        f.replace_and_mark_text_in_range(None, "拼", None, w, cx);
    });
    ui.click("format-bold");
    ui.cx.simulate_keystrokes("secondary-enter");
    ui.session(|c, w, cx| {
        assert!(c.composer.expanded);
        c.composer.draft.update(cx, |f, cx| {
            assert_eq!(f.text, format!("## **标题**\n{OBJECT}拼"));
            f.replace_text_in_range(None, "拼音", w, cx);
        });
    });
    ui.cx.simulate_keystrokes("escape");
    ui.click("remove-quote-0");
    ui.session(|c, _, cx| {
        let f = c.draft(cx);
        assert_eq!(f.text, "## **标题**\n拼音");
        assert!(f.items.is_empty());
    });
}

#[gpui::test]
fn markdown_source_is_opt_in_and_keeps_the_selection(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_input("**abc**");
    ui.cx.simulate_keystrokes("secondary-a");
    assert!(!ui.visible("markdown-source"));
    ui.click_and_wait("expand-composer", 320);
    ui.click("markdown-source");
    ui.session(|c, _, cx| {
        let f = c.draft(cx);
        assert_eq!(f.selection(), 0..7);
    });
    ui.cx.simulate_keystrokes("end left");
    ui.session(|c, _, cx| assert_eq!(c.draft(cx).caret(), Some(6)));
    ui.click("markdown-source");
    ui.cx.simulate_keystrokes("end left");
    ui.session(|c, _, cx| {
        let f = c.draft(cx);
        assert_eq!(f.caret(), Some(4));
        assert_eq!(f.text, "**abc**");
    });
}

#[gpui::test]
fn draft_shortcuts_only_format_selected_text(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let open = ui.step(|d, _, _| d.sidebar.open);
    ui.cx.simulate_input("中文🦀");
    ui.cx.simulate_keystrokes("shift-home");
    for (key, expected) in [
        ("secondary-b", "**中文🦀**"),
        ("secondary-i", "*中文🦀*"),
        ("secondary-e", "`中文🦀`"),
    ] {
        ui.cx.simulate_keystrokes(key);
        ui.session(|c, _, cx| {
            let draft = c.draft(cx);
            assert_eq!(draft.text, expected);
            assert_eq!(&draft.text[draft.selection()], "中文🦀");
        });
        ui.cx.simulate_keystrokes(key);
        ui.session(|c, _, cx| assert_eq!(c.draft(cx).text, "中文🦀"));
    }
    ui.step(|d, _, _| assert_eq!(d.sidebar.open, open));
    ui.cx.simulate_keystrokes("end secondary-b");
    ui.step(|d, _, _| assert_ne!(d.sidebar.open, open));
}

#[gpui::test]
fn numbered_draft_continues_and_converts_in_one_undo_step(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_input("甲\n乙");
    ui.cx.simulate_keystrokes("secondary-a");
    ui.click("format-ordered");
    ui.session(|c, _, cx| assert_eq!(c.draft(cx).text, "1. 甲\n2. 乙"));
    ui.click("format-task");
    ui.session(|c, _, cx| assert_eq!(c.draft(cx).text, "- [ ] 甲\n- [ ] 乙"));
    ui.cx.simulate_keystrokes("secondary-z end");
    ui.click_and_wait("expand-composer", 320);
    ui.cx.simulate_keystrokes("enter");
    ui.session(|c, _, cx| assert_eq!(c.draft(cx).text, "1. 甲\n2. 乙\n3. "));
    ui.cx.simulate_keystrokes("enter");
    ui.session(|c, _, cx| assert_eq!(c.draft(cx).text, "1. 甲\n2. 乙\n"));
}

fn assert_draft_selection(ui: &mut Ui, expected: &str) {
    ui.session(|c, _, cx| {
        let f = c.draft(cx);
        assert_eq!(&f.text[f.selection()], expected);
    });
}

#[gpui::test]
fn markdown_toolbar_fits_both_themes_and_source_preserves_unicode(cx: &mut TestAppContext) {
    use crate::desktop::commands::ThemeChoice;
    use runtime::preferences::Appearance;
    let mut ui = Ui::new(cx);
    let raw = "## **标题**\n> ~~旧~~ `代码`\n\n```rust\nlet s = \"中文🦀\";\n```";
    ui.cx.simulate_input(raw);
    ui.click_and_wait("expand-composer", 320);
    for appearance in [Appearance::Light, Appearance::Dark] {
        ui.cx.dispatch_action(ThemeChoice(appearance));
        for size in [crate::minimum_size(), gpui::size(px(1080.), px(760.))] {
            ui.cx.simulate_resize(size);
            let bar = ui.bounds("format-bar");
            let mut last = bar.left();
            for id in [
                "format-heading",
                "format-strike",
                "format-fence",
                "format-ordered",
                "format-task",
                "markdown-source",
            ] {
                let button = ui.bounds(id);
                assert!(button.is_contained_within(&bar));
                assert!(button.left() >= last);
                assert!(button.size.width >= px(22.));
                last = button.right();
            }
            ui.cx.simulate_keystrokes("secondary-a");
            ui.click("markdown-source");
            assert_draft_selection(&mut ui, raw);
            ui.click("markdown-source");
        }
    }
}

#[gpui::test]
fn enter_after_formatted_list_text_keeps_closing_markers_on_the_line(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_input("1. **好**");
    ui.click_and_wait("expand-composer", 320);
    ui.cx.simulate_keystrokes("left right enter");
    ui.session(|c, _, cx| assert_eq!(c.draft(cx).text, "1. **好**\n2. "));
    ui.cx.simulate_keystrokes("secondary-z shift-enter");
    ui.session(|c, _, cx| assert_eq!(c.draft(cx).text, "1. **好**\n"));
}

#[gpui::test]
fn heading_menu_changes_level_and_returns_to_body_without_losing_selection(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_input("标题🦀");
    ui.cx.simulate_keystrokes("secondary-a");
    ui.click("format-heading");
    ui.click("format-heading-1");
    ui.session(|c, _, cx| {
        let f = c.draft(cx);
        assert_eq!(f.text, "# 标题🦀");
        assert_eq!(&f.text[f.selection()], "标题🦀");
    });
    ui.click_and_wait("expand-composer", 320);
    for (button, expected) in [
        ("format-heading-3", "### 标题🦀"),
        ("format-heading-2", "## 标题🦀"),
        ("format-paragraph", "标题🦀"),
    ] {
        ui.click("format-heading");
        ui.click(button);
        ui.session(|c, _, cx| {
            let f = c.draft(cx);
            assert_eq!(f.text, expected);
            assert_eq!(&f.text[f.selection()], "标题🦀");
        });
    }
    ui.cx.simulate_keystrokes("secondary-z");
    ui.click("format-heading");
    ui.cx.simulate_keystrokes("down enter");
    ui.session(|c, _, cx| assert_eq!(c.draft(cx).text, "### 标题🦀"));
    ui.click("format-heading");
    ui.cx.simulate_keystrokes("escape");
    assert!(!ui.visible("format-heading-1"));
    ui.session(|c, _, _| assert!(c.composer.expanded));
}

#[gpui::test]
fn dragging_past_the_left_edge_includes_the_first_character(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_input("## **开头**\n第二行");
    for expanded in [false, true] {
        if expanded {
            ui.click_and_wait("expand-composer", 320);
        }
        let (bounds, second) = ui.edit_draft(|f, w, cx| {
            let bounds = f.bounds();
            let second = f.bounds_for_range(6..7, bounds, w, cx).unwrap();
            (bounds, second.center())
        });
        let start = bounds.origin + point(px(160.), px(10.));
        let outside = point(bounds.left() - px(48.), start.y);
        ui.cx.simulate_mouse_down(start, Left, Default::default());
        ui.cx.simulate_mouse_move(second, Left, Default::default());
        assert_draft_selection(&mut ui, "头");
        ui.cx.simulate_mouse_move(outside, Left, Default::default());
        assert_draft_selection(&mut ui, "开头");
        ui.cx.simulate_mouse_up(outside, Left, Default::default());
        assert_draft_selection(&mut ui, "开头");
    }
}

#[gpui::test]
fn drag_from_composer_padding_selects_the_whole_line(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_input("第一行\nHello🦀");
    let bounds = ui.session(|c, _, cx| c.draft(cx).bounds());
    let card = ui.bounds("composer");
    let left = point(card.left() + px(6.), bounds.top() + px(31.));
    let end = point(bounds.left() + px(160.), left.y);
    ui.drag(left, end);
    assert_draft_selection(&mut ui, "Hello🦀");
}

#[gpui::test]
fn attachment_preview_blocks_external_files_even_after_restore(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("workspace");
    std::fs::create_dir(&project).unwrap();
    let file = tmp.path().join("外部 资料.txt");
    let moved = tmp.path().join("移动后.txt");
    std::fs::write(&file, "第一版").unwrap();
    ui.session(|c, _, cx| {
        c.root = project;
        let mut frame = c.frame.clone();
        frame.live = vec![Block::user(format!("@{}", serde_json::json!(file)))];
        c.update(frame, cx);
        c.composer.draft.update(cx, |f, cx| {
            f.insert_item(
                InlineItem::File {
                    path: file.clone(),
                    bytes: None,
                },
                cx,
            )
        });
    });
    for target in ["user-file-0-0", "attachment-file-0", "retry-attachment"] {
        ui.click(target);
        ui.cx.run_until_parked();
        ui.step(|d, _, _| assert!(d.text_preview.as_ref().unwrap().text.is_empty()));
        assert!(ui.visible("retry-attachment"));
        if target == "user-file-0-0" {
            ui.cx.simulate_keystrokes("escape");
            std::fs::rename(&file, &moved).unwrap();
        } else if target == "attachment-file-0" {
            std::fs::rename(&moved, &file).unwrap();
        }
    }
    ui.session(|c, _, cx| assert_eq!(c.draft(cx).items.len(), 1));
}

#[gpui::test]
fn attachment_reopens_workspace_file_without_overwriting_edits(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let tmp = tempfile::tempdir().unwrap();
    let path = std::path::Path::new("文档.txt");
    let file = tmp.path().join(path);
    std::fs::write(&file, "original").unwrap();
    ui.session(|c, _, cx| {
        c.root = tmp.path().into();
        let mut frame = c.frame.clone();
        frame.live = vec![Arc::new(Block::new(BlockKind::User, r#"@"文档.txt""#))];
        c.update(frame, cx);
    });
    ui.click("user-file-0-0");
    ui.cx.run_until_parked();
    ui.session(|c, _, cx| {
        assert_eq!(c.dock.docs[path].original.as_deref(), Some("original"));
        c.dock.docs[path]
            .field
            .update(cx, |f, cx| f.set("unsaved".into(), cx));
    });
    std::fs::write(&file, "changed").unwrap();
    ui.click("user-file-0-0");
    ui.cx.run_until_parked();
    ui.session(|c, _, cx| assert_eq!(c.dock.docs[path].field.read(cx).text, "unsaved"));
    std::fs::remove_file(file).unwrap();
    ui.click("user-file-0-0");
    ui.cx.run_until_parked();
    assert!(ui.visible("retry-attachment"));
    ui.session(|c, _, cx| assert_eq!(c.dock.docs[path].field.read(cx).text, "unsaved"));
}

#[gpui::test]
fn inline_code_never_opens_a_matching_file(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("std.mem"), "local").unwrap();
    ui.session(|c, _, cx| {
        c.root = tmp.path().into();
        let mut frame = c.frame.clone();
        frame.live = vec![Block::assistant("`std.mem`")];
        c.update(frame, cx);
    });
    for saved in [false, true] {
        if saved {
            ui.update_frame(|frame| {
                Arc::make_mut(&mut frame.history).blocks = std::mem::take(&mut frame.live);
            });
        }
        let pos = ui.bounds("text-0-0-0").origin + point(px(5.), px(8.));
        ui.cx.simulate_click(pos, Default::default());
        ui.cx.run_until_parked();
        ui.session(|c, _, _| assert!(c.dock.docs.is_empty()));
    }
}

#[gpui::test]
fn answer_links_open_workspace_documents(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let tmp = tempfile::tempdir().unwrap();
    let name = "项目 notes.md";
    std::fs::write(tmp.path().join(name), "hello").unwrap();
    ui.session(|c, _, cx| {
        c.root = tmp.path().to_path_buf();
        let mut frame = c.frame.clone();
        frame.live = vec![Block::assistant("[说明](./项目%20notes.md#L1)")];
        c.update(frame, cx);
    });
    let pos = ui.bounds("text-0-0-0").origin + point(px(5.), px(8.));
    ui.cx.simulate_click(pos, Default::default());
    ui.cx.run_until_parked();
    ui.session(|c, _, _| {
        assert!(c.dock.open);
        assert!(c.dock.active == Some(crate::desktop::Tool::Document(name.into())));
        assert_eq!(
            c.dock.docs[std::path::Path::new(name)].original.as_deref(),
            Some("hello")
        );
    });
}

#[gpui::test]
fn quote_identity_includes_location_and_survives_scrolling_and_undo(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|c, _, cx| {
        let mut frame = c.frame.clone();
        Arc::make_mut(&mut frame.history).blocks = vec![
            Block::user("question"),
            Block::assistant(format!("same same\n\n{}", "more text\n\n".repeat(160))),
        ];
        c.update(frame, cx);
        c.list.scroll_to(Default::default());
    });
    for (x, count) in [(4., 1), (4., 1), (48., 2)] {
        let position = ui.bounds("text-1-0-0").origin + point(px(x), px(9.));
        ui.click_count(position, 2);
        ui.click("selection-quote");
        ui.session(|c, _, cx| assert_eq!(c.draft(cx).items.len(), count));
    }
    ui.click("remove-quote-0");
    ui.session(|c, _, _| assert_eq!(c.reading.markers((1, 0, 0), "same same"), vec![5..9]));
    ui.cx.simulate_keystrokes("secondary-z");
    ui.session(|c, _, _| {
        assert_eq!(c.reading.markers((1, 0, 0), "same same"), vec![0..4, 5..9]);
        c.list.scroll_to_end();
    });
    ui.click_and_wait("expand-composer", 320);
    ui.click_and_wait("quote-1", 320);
    ui.session(|c, _, _| assert!(!c.composer.expanded && !c.list.is_following_tail()));
    assert!(ui.bounds("text-1-0-0").top() >= px(crate::ui::HEADER));
}

#[gpui::test]
fn backward_quote_marks_only_selected_parts_and_falls_back_when_stale(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.update_frame(|frame| {
        frame.live = vec![Block::assistant("alpha **beta**\n\n中文 end")];
    });
    let first = ui.bounds("text-0-0-0").origin + point(px(57.), px(8.));
    let second = ui.bounds("text-0-0-1").origin + point(px(2.), px(8.));
    ui.cx.simulate_event(MouseDownEvent {
        position: second,
        button: Left,
        click_count: 2,
        ..Default::default()
    });
    ui.cx.simulate_mouse_move(first, Left, Default::default());
    ui.cx.simulate_mouse_up(first, Left, Default::default());
    ui.click("selection-quote");
    ui.session(|c, _, cx| {
        assert_eq!(c.reading.markers((0, 0, 0), "alpha beta"), vec![6..10]);
        assert_eq!(c.reading.markers((0, 0, 1), "中文 end"), vec![0..6]);
        let mut frame = c.frame.clone();
        frame.live = vec![Block::assistant("other body")];
        c.update(frame, cx);
    });
    ui.click("quote-0");
    ui.step(|s, _, _| assert_eq!(s.text_preview.as_ref().unwrap().text.as_ref(), "beta\n中文"));
}

#[gpui::test]
fn outline_preview_includes_multiple_answer_blocks_and_live_text(cx: &mut TestAppContext) {
    use crate::{desktop::commands::ThemeChoice, runtime::preferences::Appearance};
    use gpui::size;

    for appearance in [Appearance::Light, Appearance::Dark] {
        let mut ui = Ui::new(cx);
        ui.cx.dispatch_action(ThemeChoice(appearance));
        ui.update_frame(|frame| {
            let reply = |text| {
                let mut block = Block::new(BlockKind::Assistant, text);
                block.message_index = Some(1);
                Arc::new(block)
            };
            Arc::make_mut(&mut frame.history).blocks = vec![
                Block::user("示例"),
                reply("## 标题"),
                reply("**第二段** `code`"),
                Block::user("继续"),
            ];
            frame.live = vec![Block::assistant("- 正在输出")];
        });
        for size in [crate::minimum_size(), size(px(1080.), px(760.))] {
            ui.cx.simulate_resize(size);
            for (selector, height) in [("turn-marker-0", 38.), ("turn-marker-1", 19.)] {
                let marker = ui.bounds(selector);
                ui.hover_for(marker.center(), 1000);
                let panel = ui.bounds("turn-preview");
                let body = ui.bounds("turn-preview-body");
                assert!(panel.left() >= px(0.) && panel.right() <= size.width);
                assert!(panel.top() >= px(0.) && panel.bottom() <= size.height);
                assert!((px(height)..=px(60.)).contains(&body.size.height));
                ui.hover_for(point(px(0.), px(0.)), 16);
            }
        }
    }
}

#[gpui::test]
fn long_answer_retains_selectable_headings_and_inline_formatting(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let detail = "上下文占用的分项统计".repeat(22);
    let source = format!(
        "## 工作区改动总结\n共 38 个文件修改，见 `README.md`。**{detail}**\n### 核心功能\n\n{}",
        "内容\n\n".repeat(24)
    );
    ui.session(|session, _, cx| {
        let mut frame = session.frame.clone();
        Arc::make_mut(&mut frame.history).blocks =
            vec![Block::user("变更"), Block::assistant(source.clone())];
        session.update(frame, cx);
        session.list.scroll_to(Default::default());
    });
    for (selector, expected) in [
        ("text-1-0-0", "工作区改动总结".to_owned()),
        (
            "text-1-0-1",
            format!("共 38 个文件修改，见 README.md。{detail}"),
        ),
    ] {
        let position = ui.bounds(selector).origin + point(px(3.), px(8.));
        ui.click_count(position, 3);
        ui.session(|c, _, _| assert_eq!(c.reading.selected(1), Some(expected.as_str())));
    }
}

#[gpui::test]
fn expanded_typing_keeps_markdown_shortcuts_atomic(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.click_and_wait("expand-composer", 320);
    let check = |ui: &mut Ui, expected: &str| {
        ui.session(|c, _, cx| {
            let f = c.draft(cx);
            assert_eq!(f.text, expected);
            assert!(f.items.is_empty());
        });
    };
    ui.cx.simulate_input("[] ");
    check(&mut ui, "- [ ] ");
    ui.cx.simulate_keystrokes("secondary-z");
    check(&mut ui, "[]");
    ui.cx.simulate_keystrokes("secondary-shift-z");
    ui.cx.simulate_input("中文");
    ui.cx.simulate_keystrokes("enter tab");
    check(&mut ui, "- [ ] 中文\n  - [ ] ");
    ui.cx.simulate_keystrokes("shift-tab shift-tab");
    check(&mut ui, "- [ ] 中文\n- [ ] ");
    ui.cx.simulate_keystrokes("backspace");
    check(&mut ui, "- [ ] 中文\n");
    ui.cx.simulate_input("## ");
    ui.cx.simulate_keystrokes("backspace");
    check(&mut ui, "- [ ] 中文\n");
    ui.cx.simulate_input("```rs");
    ui.cx.simulate_keystrokes("enter");
    check(&mut ui, "- [ ] 中文\n```rs\n\n```");
    ui.cx.simulate_input("[] ");
    check(&mut ui, "- [ ] 中文\n```rs\n[] \n```");
    ui.cx.simulate_keystrokes("secondary-a");
    ui.cx.simulate_input("正文");
    ui.cx.simulate_keystrokes("secondary-shift-8");
    check(&mut ui, "- 正文");
    ui.cx.simulate_keystrokes("secondary-shift-7");
    check(&mut ui, "1. 正文");
    ui.cx.simulate_keystrokes("secondary-shift-9");
    check(&mut ui, "- [ ] 正文");
    ui.cx.simulate_keystrokes("shift-home secondary-shift-x");
    check(&mut ui, "- [ ] ~~正文~~");
}

#[gpui::test]
fn expanded_paste_and_source_mode_are_literal(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.click_and_wait("expand-composer", 320);
    let raw = "# 标题\n\n[] 示例\n> 文本\n```rust\nlet x = 1;\n```\n- 末尾";
    ui.cx
        .write_to_clipboard(gpui::ClipboardItem::new_string(raw.into()));
    ui.cx.simulate_keystrokes("secondary-v");
    ui.session(|c, _, cx| {
        let f = c.draft(cx);
        assert_eq!(f.text, raw);
        assert!(f.items.is_empty());
    });
    ui.click("markdown-source");
    ui.cx.simulate_keystrokes("enter");
    ui.cx.simulate_input("[] ");
    ui.cx.simulate_keystrokes("enter");
    ui.cx.simulate_input("```rs");
    ui.cx.simulate_keystrokes("enter");
    ui.session(|c, _, cx| assert_eq!(c.draft(cx).text, format!("{raw}\n[] \n```rs\n")));
}

#[gpui::test]
fn indent_and_undo_keep_attachments_and_ime_offsets(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.click_and_wait("expand-composer", 320);
    let raw = "# 标题\n- 一\n- **二** ";
    ui.edit_draft(|f, w, cx| {
        f.set(raw.into(), cx);
        f.insert_item(
            InlineItem::File {
                path: "测试.txt".into(),
                bytes: None,
            },
            cx,
        );
        f.focus.focus(w, cx);
    });
    ui.cx.simulate_keystrokes("tab");
    ui.edit_draft(|f, w, cx| {
        assert_eq!(f.items[0].at, raw.len() + 2);
        assert_eq!(f.caret(), Some(f.text.len()));
        f.replace_and_mark_text_in_range(None, "zhong", None, w, cx);
    });
    // Send just the key event. simulate_keystrokes would also simulate
    // the system committing a literal tab in place of the preedit.
    ui.cx.simulate_event(key("tab"));
    ui.edit_draft(|f, w, cx| {
        assert!(f.composing());
        f.replace_text_in_range(None, "中", w, cx);
        assert_eq!(f.text, format!("# 标题\n- 一\n  - **二** {OBJECT}中"));
    });
    ui.cx.simulate_keystrokes("secondary-z secondary-z");
    ui.session(|c, _, cx| {
        let f = c.draft(cx);
        assert_eq!(f.text, format!("{raw}{OBJECT}"));
        assert_eq!(f.items[0].at, raw.len());
    });
}

#[gpui::test]
fn custom_draft_keys_replace_old_dispatch_and_preserve_editing(cx: &mut TestAppContext) {
    use crate::desktop::commands::bindings;
    use oven_app::keybindings::{Client, Keymap};
    let mut ui = Ui::new(cx);
    let mut rx = ui.capture_commands(|session, _, cx| {
        session.frame.levels.provider.has_api_key = true;
        let map = Keymap::parse(
            Client::Desktop,
            r#"[desktop]
"composer.compact.send"=["mod+enter"]
"composer.compact.newline"=["enter","shift+enter"]
"draft.strike"=["f8"]
"view.sidebar"=[]
"draft.bold"=["mod+k"]
"#,
        )
        .unwrap();
        bindings::apply(map, cx).unwrap();
    });
    ui.cx.simulate_input("One");
    ui.cx
        .simulate_keystrokes("secondary-a secondary-b secondary-shift-x");
    ui.step(|d, _, cx| {
        assert!(d.sidebar.open);
        assert_eq!(d.active_session().unwrap().draft(cx).text, "One");
    });
    ui.cx.simulate_keystrokes("secondary-k");
    ui.session(|session, _, cx| assert_eq!(session.draft(cx).text, "**One**"));
    ui.cx.simulate_keystrokes("secondary-z end enter");
    ui.cx.simulate_input("Two");
    assert!(rx.try_recv().is_err());
    ui.cx.simulate_keystrokes("secondary-enter");
    fixture::assert_chat(&mut rx, "One\nTwo");
}

fn permission_fixture(
    cx: &mut TestAppContext,
) -> (Ui, tokio::sync::mpsc::UnboundedReceiver<Command>) {
    let mut ui = Ui::new(cx);
    let rx = ui.capture_commands(|c, _, cx| {
        c.frame.levels.permissions.full_access_allowed = true;
        c.set_draft("unfinished", cx);
    });
    (ui, rx)
}

#[gpui::test]
fn ptc_unavailable_is_information_only_and_keeps_saved_defaults(cx: &mut TestAppContext) {
    use crate::desktop::commands;
    use oven_app::AgentMode::{Agent, Ptc};
    use runtime::preferences::General;

    for lang in Locale::ALL {
        let (mut ui, mut rx) = permission_fixture(cx);
        ui.cx.simulate_resize(crate::minimum_size());
        ui.step(|d, _, cx| {
            cx.set_global(lang);
            d.lang = lang;
            let mut g = cx.global::<General>().clone();
            g.mode = Some(Ptc);
            cx.set_global(g);
            let c = d.active_session_mut().unwrap();
            c.frame.modes = Arc::new(vec![Agent]);
            c.select_mode(Ptc);
            assert_eq!(d.preference_modes(), &[Agent]);
            assert_eq!(Dropdown::Mode.selected(d, cx.global::<General>()), 0);
        });
        ui.cx.dispatch_action(commands::Mode(Ptc));
        ui.click("mode");
        ui.click("permission-modes");
        assert!(ui.visible("ptc-unavailable"));
        assert!(!ui.visible("mode-option-ptc"));
        ui.click("ptc-unavailable");
        for key in ["down", "up"] {
            ui.cx.simulate_keystrokes(key);
            ui.session(|c, _, _| assert_eq!(c.mode_cursor, Some(0)));
        }
        ui.cx.simulate_keystrokes("enter");
        ui.session(|c, _, cx| {
            assert!(c.mode_cursor.is_none());
            assert_eq!(c.draft(cx).text, "unfinished");
            assert_eq!(cx.global::<General>().mode, Some(Ptc));
            c.frame.modes = Arc::new(vec![Agent, Ptc]);
        });
        assert!(rx.try_recv().is_err());
        ui.click("mode");
        ui.click("permission-modes");
        assert!(!ui.visible("ptc-unavailable"));
        ui.click("mode-option-ptc");
        assert!(matches!(rx.try_recv(), Ok(Command::SetMode { mode: Ptc })));
    }
}

#[gpui::test]
fn long_notices_reveal_the_exact_message_by_mouse_and_keyboard(cx: &mut TestAppContext) {
    use crate::desktop::commands::bindings;
    use oven_app::keybindings::{Chord, Client, Shortcut};
    let text = format!(
        "Plugin updates pending (2)\n/plugins inspect first\n/plugins inspect last\n{}",
        "日志".repeat(3000)
    );
    for lang in Locale::ALL {
        let (mut ui, mut rx) = permission_fixture(cx);
        ui.cx.simulate_resize(crate::minimum_size());
        ui.step(|d, _, cx| {
            cx.set_global(lang);
            d.lang = lang;
        });
        for keyboard in [true, false] {
            ui.session(|c, _, _| {
                c.frame.notice = Some((text.clone(), std::time::Instant::now()));
                assert_eq!(c.notice(), Some("Plugin updates pending (2)"));
            });
            if keyboard {
                ui.cx.simulate_keystrokes("f6");
            } else {
                ui.click("notice-details");
            }
            assert!(ui.visible("copy-preview"));
            ui.step(|d, _, _| assert_eq!(&*d.text_preview.as_ref().unwrap().text, text));
            ui.cx.simulate_keystrokes("escape");
            assert!(!ui.visible("text-preview"));
        }
        ui.session(|c, _, cx| {
            assert_eq!(c.draft(cx).text, "unfinished");
            for message in [
                "Saved",
                "Permissions Workspace\nDetails",
                "Full Access for a long path\nConfirm within 60 seconds",
            ] {
                c.frame.notice = Some((message.to_owned(), std::time::Instant::now()));
                assert_eq!(c.notice(), Some(message));
                assert!(c.notice_details().is_none());
            }
            c.frame.notice = Some(("long ".repeat(120), std::time::Instant::now()));
            assert!(c.notice_details().is_some());
            let original = bindings::current(cx).clone();
            let mut custom = original.clone();
            custom.set(
                Shortcut::Attach,
                vec![Chord::parse(Client::Desktop, "F6").unwrap()],
            );
            cx.set_global(bindings::Bindings(custom));
            assert!(!bindings::notice_key_available(cx));
            cx.set_global(bindings::Bindings(original));
        });
        assert!(rx.try_recv().is_err());
    }
}

#[gpui::test]
fn permissions_receipts_fit_and_revoke_the_current_grant(cx: &mut TestAppContext) {
    use oven_app::{PermissionProfile as Profile, PermissionReceipt as Receipt};
    for lang in Locale::ALL {
        let (mut ui, mut rx) = permission_fixture(cx);
        ui.cx.simulate_resize(crate::minimum_size());
        ui.step(|d, _, cx| {
            cx.set_global(lang);
            d.lang = lang;
            let c = d.active_session_mut().unwrap();
            c.frame.levels.permissions.web_origins = (0..50)
                .map(|i| format!("https://site{i}.example"))
                .collect();
            c.frame.notice = Some((
                format!("Permissions Workspace\n{}", "origin ".repeat(500)),
                std::time::Instant::now(),
            ));
        });
        assert!(ui.bounds("permission-report").size.height <= px(168.));
        for receipt in [Receipt::FullAccess, Receipt::HostReview] {
            let show_receipt = |c: &mut Session| {
                c.frame.notice = Some((receipt.text().into(), std::time::Instant::now()));
            };
            ui.session(|c, _, _| {
                let settings = &mut c.frame.levels.permissions.settings;
                settings.allow_host_exception = receipt == Receipt::HostReview;
                settings.profile = if receipt == Receipt::FullAccess {
                    Profile::FullAccess
                } else {
                    Profile::Workspace
                };
                show_receipt(c);
            });
            let body = ui.bounds("permission-tip");
            let revoke = ui.bounds("permission-receipt-revoke");
            assert!(
                body.size.height <= px(44.) && body.right() <= revoke.left(),
                "{lang:?} {receipt:?} {body:?}"
            );
            ui.click("permission-receipt-details");
            assert!(ui.visible("permission-current"));
            assert!(rx.try_recv().is_err());
            ui.cx.simulate_keystrokes("escape");
            let before = ui.session(|c, _, _| {
                show_receipt(c);
                c.frame.levels.permissions.settings
            });
            ui.click("permission-receipt-revoke");
            fixture::assert_slash(&mut rx, "permissions", "workspace");
            assert!(rx.try_recv().is_err());
            ui.session(|c, _, cx| {
                assert_eq!(c.draft(cx).text, "unfinished");
                assert_eq!(c.frame.levels.permissions.settings, before);
                c.frame.levels.permissions.settings = Default::default();
                show_receipt(c);
            });
            ui.assert_hidden(&["permission-receipt-revoke", "permission-tip"]);
            ui.session(|c, _, cx| {
                c.frame.levels.permissions.settings = before;
                show_receipt(c);
                let mut frame = c.frame.clone();
                frame.levels.permissions.controller_epoch += 1;
                c.update(frame, cx);
            });
            assert!(!ui.visible("permission-tip"));
            assert!(rx.try_recv().is_err());
        }
    }
}

#[gpui::test]
fn permissions_sandbox_help_never_replays_a_command(cx: &mut TestAppContext) {
    for lang in Locale::ALL {
        let (mut ui, mut rx) = permission_fixture(cx);
        ui.step(|d, _, cx| {
            cx.set_global(lang);
            d.lang = lang;
        });
        assert!(!ui.visible("sandbox-details"));
        ui.session(|c, _, _| {
            let p = &mut c.frame.levels.permissions;
            p.sandbox_probed = true;
            p.sandbox_available = true;
            p.host_exception_allowed = true;
        });
        assert!(!ui.visible("sandbox-details"));
        ui.session(|c, _, _| c.frame.levels.permissions.sandbox_available = false);
        ui.click("sandbox-details");
        assert!(rx.try_recv().is_err());
        ui.click("permission-host");
        fixture::assert_slash(&mut rx, "permissions", "host-once");
        assert!(rx.try_recv().is_err());
        ui.session(|c, _, cx| {
            assert_eq!(c.draft(cx).text, "unfinished");
            assert_eq!(c.frame.levels.permissions.settings, Default::default());
        });
    }
}

#[gpui::test]
fn permissions_host_review_waits_for_idle_and_respects_policy(cx: &mut TestAppContext) {
    let (mut ui, mut rx) = permission_fixture(cx);
    ui.session(|c, _, _| {
        let levels = &mut c.frame.levels;
        levels.permissions.sandbox_probed = true;
        levels.permissions.host_exception_allowed = true;
        levels.phase = AppPhase::Running {
            turn_id: TurnId::next(),
        };
    });
    ui.click("sandbox-details");
    ui.click("permission-host");
    assert!(rx.try_recv().is_err());
    ui.session(|c, _, _| {
        c.frame.levels.phase = AppPhase::Idle;
        c.frame.levels.planning = true;
    });
    ui.click("permission-host");
    assert!(rx.try_recv().is_err());
    ui.session(|c, _, _| {
        c.frame.levels.planning = false;
        c.frame.levels.ask_restricted = true;
    });
    ui.click("permission-host");
    assert!(rx.try_recv().is_err());
    ui.session(|c, _, _| {
        c.frame.levels.ask_restricted = false;
        c.frame.levels.permissions.settings.approval = oven_app::ApprovalMode::Never;
    });
    assert!(ui.visible("permission-host-off"));
    assert!(!ui.visible("permission-host"));
    ui.session(|c, _, _| {
        let p = &mut c.frame.levels.permissions;
        p.settings.approval = oven_app::ApprovalMode::OnRequest;
        p.host_exception_allowed = false;
    });
    assert!(!ui.visible("permission-host"));
    ui.session(|c, _, _| {
        let p = &mut c.frame.levels.permissions;
        p.settings.profile = oven_app::PermissionProfile::ReadOnly;
        p.host_exception_allowed = true;
    });
    assert!(!ui.visible("permission-host"));
    assert!(rx.try_recv().is_err());
}

#[gpui::test]
fn permissions_picker_preserves_mode_draft_and_separates_grants(cx: &mut TestAppContext) {
    let (mut ui, mut rx) = permission_fixture(cx);
    assert!(!ui.visible("permissions"));
    ui.click("mode");
    ui.assert_visible(&["permission-modes", "permission-access", "permission-info"]);
    ui.assert_hidden(&[
        "permission-approval",
        "permission-grants",
        "permission-project",
    ]);
    ui.cx.simulate_keystrokes("escape");
    ui.click("mode");
    ui.click("permission-info");
    ui.assert_visible(&[
        "permission-current",
        "permission-approval",
        "permission-project",
    ]);
    assert!(rx.try_recv().is_err());
    ui.click("permission-approval");
    ui.click("permission-back");
    ui.assert_visible(&["permission-approval", "permission-project"]);
    ui.click("permission-approval");
    ui.click("permission-never");
    fixture::assert_slash(&mut rx, "permissions", "never");
    ui.update_frame(|frame| {
        frame.levels.permissions.web_origins =
            vec!["https://one.example".into(), "https://two.example".into()];
    });
    ui.click("mode");
    ui.click("permission-grants");
    ui.click("permission-revoke-origin-3");
    fixture::assert_slash(&mut rx, "permissions", "revoke https://two.example");
    ui.click("mode");
    ui.click("permission-grants");
    ui.click("permission-revoke-all");
    fixture::assert_slash(&mut rx, "permissions", "revoke");
    ui.click("mode");
    ui.click("permission-access");
    ui.click("permission-read");
    assert!(rx.try_recv().is_err());
    ui.click("permission-confirm-read");
    fixture::assert_slash(&mut rx, "permissions", "read-only");
    ui.session(|c, _, cx| {
        assert_eq!(c.draft(cx).text, "unfinished");
        assert_eq!(c.frame.levels.mode, oven_app::AgentMode::Agent);
        assert!(c.mode_cursor.is_none());
    });
}

#[gpui::test]
fn permissions_full_challenge_requires_a_fresh_click_and_cancels_on_escape(
    cx: &mut TestAppContext,
) {
    let (mut ui, mut rx) = permission_fixture(cx);
    for confirm in [false, true] {
        ui.click("mode");
        ui.click("permission-access");
        ui.click("permission-full");
        fixture::assert_slash(&mut rx, "permissions", "full-access-ui");
        assert!(!ui.visible("permission-confirm-full"));
        ui.update_frame(|frame| {
            frame.levels.permissions.full_access_challenge = Some(format!("token-{confirm}"));
        });
        assert!(rx.try_recv().is_err());
        if confirm {
            ui.click("permission-confirm-full");
            fixture::assert_slash(&mut rx, "permissions", "confirm-full token-true");
        } else {
            ui.cx.simulate_keystrokes("escape");
            fixture::assert_slash(&mut rx, "permissions", "cancel-full");
        }
    }
}

#[gpui::test]
fn permissions_picker_respects_the_startup_ceiling_and_controller_change(cx: &mut TestAppContext) {
    let (mut ui, mut rx) = permission_fixture(cx);
    ui.session(|c, _, _| {
        let p = &mut c.frame.levels.permissions;
        p.settings.profile = oven_app::PermissionProfile::ReadOnly;
        p.settings.approval = oven_app::ApprovalMode::Never;
        p.approval_locked = true;
    });
    ui.click("mode");
    ui.click("permission-access");
    ui.click("permission-workspace");
    ui.click("permission-full");
    ui.click("permission-back");
    ui.click("permission-info");
    ui.click("permission-approval");
    ui.click("permission-on-request");
    ui.session(|c, _, cx| {
        let mut frame = c.frame.clone();
        frame.levels.permissions.controller_epoch += 1;
        c.update(frame, cx);
        assert!(c.permission_menu.is_none());
    });
    assert!(rx.try_recv().is_err());
}

#[gpui::test]
fn permission_levels_keep_model_and_effort_clickable_in_narrow_windows(cx: &mut TestAppContext) {
    use oven_app::PermissionProfile::*;
    let mut ui = Ui::new(cx);
    for lang in Locale::ALL {
        for profile in [Workspace, ReadOnly, FullAccess, Native] {
            ui.step(|d, _, cx| {
                cx.set_global(lang);
                d.lang = lang;
                let levels = &mut d.active_session_mut().unwrap().frame.levels;
                levels.provider.has_api_key = true;
                levels.model = "deepseek/deepseek-v4-flash:responses".into();
                levels.reasoning_effort = Some(oven_llm::ReasoningEffort::Medium);
                levels.permissions.settings.profile = profile;
            });
            ui.advance_frame(16);
            let controls = ["mode", "model", "effort"].map(|id| ui.bounds(id));
            for pair in controls.windows(2) {
                assert!(
                    pair[0].right() <= pair[1].left(),
                    "{lang:?} {profile:?} {controls:?}"
                );
            }
            assert!(
                controls.iter().all(|b| b.size.width >= px(30.)),
                "{lang:?} {profile:?} {controls:?}"
            );
        }
    }
}
