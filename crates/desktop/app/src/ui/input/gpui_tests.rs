use super::{Field, Key, Locale, Path, Theme};
use crate::runtime::preferences::General;
use gpui::{
    Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, WindowAppearance, point, px,
};

async fn field(cx: &mut TestAppContext, secret: bool) -> (Entity<Field>, VisualTestContext) {
    cx.set_global(Locale::En);
    cx.set_global(General::default());
    let window = cx
        .update(|cx| {
            cx.open_window(Default::default(), move |w, cx| {
                let hint = if secret {
                    Key::ApiCredential
                } else {
                    Key::Draft
                };
                let field = Field::new(hint, secret, cx);
                field.read(cx).focus.clone().focus(w, cx);
                field
            })
        })
        .await
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    (window.root(&mut cx).unwrap(), cx)
}

#[gpui::test]
async fn file_highlights_track_edits_selection_and_undo(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, false).await;
    let source = "/* 中文 */ return 42;";
    field.update(&mut cx, |f, cx| {
        f.hint = Key::FileContents;
        f.set_file(Path::new("main.cpp"), source.into(), cx);
    });
    let check = |cx: &mut VisualTestContext, expected: &str| {
        field.update(cx, |f, _| {
            let theme = Theme::new(WindowAppearance::Light);
            let syntax = f.file_syntax.as_mut().unwrap();
            let mut runs = syntax.highlights(&f.text, theme);
            assert!(runs.any(|(range, _)| &f.text[range] == expected));
        });
    };
    check(&mut cx, "return");
    cx.simulate_keystrokes("secondary-a secondary-c");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().as_deref(),
        Some(source)
    );
    cx.simulate_input("7");
    check(&mut cx, "7");
    cx.simulate_keystrokes("secondary-z");
    check(&mut cx, "return");
}

#[gpui::test]
async fn deleting_a_grapheme_can_be_undone(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, false).await;
    // Given a multi-codepoint grapheme between two letters.
    cx.simulate_input("a👩‍💻b");
    // When Backspace deletes it in one operation.
    cx.simulate_keystrokes("left backspace");
    field.read_with(&cx, |f, _| assert_eq!(f.text, "ab"));
    // Then Undo restores the whole grapheme.
    cx.simulate_keystrokes("secondary-z");
    field.read_with(&cx, |f, _| assert_eq!(f.text, "a👩‍💻b"));
}

fn open_selection_menu(field: &Entity<Field>, cx: &mut VisualTestContext) {
    cx.simulate_input("sample");
    cx.simulate_keystrokes("shift-home");
    let pos = field.read_with(cx, |f, _| {
        assert_eq!(f.selection(), 0..6);
        f.bounds().origin + point(px(5.), px(10.))
    });
    cx.simulate_mouse_down(pos, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(pos, MouseButton::Right, Modifiers::default());
}

#[gpui::test]
async fn selection_menu_dismisses_without_losing_selection(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, false).await;
    // Given the context menu for a selection.
    open_selection_menu(&field, &mut cx);
    field.read_with(&cx, |f, _| {
        assert_eq!(f.menu_actions(), &[Key::Cut, Key::Copy, Key::Paste])
    });
    // When Escape dismisses the menu.
    cx.simulate_keystrokes("escape");
    field.read_with(&cx, |f, _| {
        // Then the selection remains intact.
        assert!(f.menu_actions().is_empty());
        assert_eq!(f.selection(), 0..6);
    });
}

#[gpui::test]
async fn credential_menu_only_offers_paste(cx: &mut TestAppContext) {
    // Given a credential field.
    let (field, mut cx) = field(cx, true).await;
    // When the selection is right-clicked.
    open_selection_menu(&field, &mut cx);
    // Then only Paste is available.
    field.read_with(&cx, |f, _| assert_eq!(f.menu_actions(), &[Key::Paste]));
}

#[gpui::test]
async fn cancelling_ime_restores_selected_text_and_direction(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let (field, mut cx) = field(cx, false).await;
    cx.simulate_input("🙂甲乙");
    cx.simulate_keystrokes("shift-left shift-left");
    cx.update(|w, cx| {
        field.update(cx, |f, cx| {
            for via_mark in [true, false] {
                f.replace_and_mark_text_in_range(None, "n", None, w, cx);
                f.replace_and_mark_text_in_range(None, "ni", None, w, cx);
                assert_eq!(f.text, "🙂ni");
                if via_mark {
                    f.replace_and_mark_text_in_range(None, "", None, w, cx);
                } else {
                    f.replace_text_in_range(None, "", w, cx);
                }
                assert!(!f.composing());
                assert_eq!(f.text, "🙂甲乙");
                assert_eq!((f.anchor, f.cursor), (f.text.len(), "🙂".len()));
            }
        })
    });
    cx.simulate_keystrokes("secondary-z");
    field.read_with(&cx, |f, _| assert!(f.text.is_empty()));
}

#[gpui::test]
async fn pasted_form_values_stay_on_one_line(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, false).await;
    for hint in [
        Key::Search,
        Key::Endpoint,
        Key::ModelId,
        Key::WebAddress,
        Key::ShortcutSearch,
        Key::NoteSearch,
        Key::FilterModels,
        Key::FilterProviders,
    ] {
        field.update(&mut cx, |f, _| f.hint = hint);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
            "中文\r\nabc\r模型\n🙂".into(),
        ));
        cx.simulate_keystrokes("secondary-a secondary-v");
        field.read_with(&cx, |f, _| assert_eq!(f.text, "中文 abc 模型 🙂"));
    }
}

#[gpui::test]
async fn dragging_to_the_far_half_of_a_character_includes_it(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, false).await;
    cx.simulate_input("甲乙🙂正文");
    let [start, middle, end] = field.read_with(&cx, |f, _| {
        let layout = f.layout.as_ref().unwrap();
        [0, "甲".len(), "甲乙".len()]
            .map(|i| layout.position_for_index(i).unwrap() + point(px(0.), px(8.)))
    });
    let near_end = point(end.x - (end.x - middle.x) * 0.2, end.y);
    for (from, to) in [(start, near_end), (near_end, start)] {
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        cx.simulate_keystrokes("secondary-c");
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some("甲乙")
        );
    }
}

#[gpui::test]
async fn single_line_fields_scroll_long_values_to_the_caret(cx: &mut TestAppContext) {
    for hint in [
        Key::Search,
        Key::ApiCredential,
        Key::Endpoint,
        Key::ModelId,
        Key::RenameSession,
    ] {
        let (field, mut cx) = field(cx, hint == Key::ApiCredential).await;
        cx.update(|w, cx| {
            field.update(cx, |f, cx| {
                f.hint = hint;
                f.paste(&"长文本abc0123456789".repeat(160), w, cx);
            });
        });
        cx.update(|w, _| w.refresh());
        field.read_with(&cx, |f, _| {
            assert_eq!(f.text, "长文本abc0123456789".repeat(160));
            let layout = f.layout.as_ref().unwrap();
            let caret = layout.position_for_index(f.visual(f.cursor)).unwrap();
            assert_eq!(caret.y, layout.position_for_index(0).unwrap().y);
            assert!(f.scroll.offset().x < px(0.), "{caret:?} {:?}", f.bounds());
            assert!(caret.x >= f.bounds().left() && caret.x <= f.bounds().right());
            assert!(caret.y >= f.bounds().top() && caret.y + px(21.) <= f.bounds().bottom());
        });
        cx.simulate_keystrokes("home");
        field.read_with(&cx, |f, _| assert_eq!(f.scroll.offset().x, px(0.)));
    }
}

#[gpui::test]
async fn horizontal_thumb_scrolls_masked_text_without_moving_the_caret(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, true).await;
    cx.update(|_, cx| cx.set_reduce_motion(true));
    cx.simulate_resize(gpui::size(px(280.), px(100.)));
    let area = field.read_with(&cx, |f, _| f.bounds());
    let thumb = |cx: &mut VisualTestContext| field_thumb(&field, cx);
    let edge = point(area.center().x, area.bottom() - px(2.));
    cx.simulate_input("short");
    cx.simulate_mouse_move(edge, None, Default::default());
    assert!(thumb(&mut cx).is_none());
    cx.simulate_input(&"0123456789".repeat(100));
    cx.update(|w, _| w.refresh());
    cx.simulate_mouse_move(edge, None, Default::default());
    let end = thumb(&mut cx).expect("scrollbar at the bottom of a long credential");
    assert!(end.left() > area.center().x);
    assert_eq!(end.size.height, px(4.));
    let start = point(area.left(), end.center().y);
    cx.simulate_mouse_down(end.center(), MouseButton::Left, Default::default());
    cx.simulate_mouse_move(start, MouseButton::Left, Default::default());
    cx.simulate_mouse_up(start, MouseButton::Left, Default::default());
    assert!(thumb(&mut cx).unwrap().right() < area.center().x);
    field.read_with(&cx, |f, _| {
        assert_eq!(f.scroll.offset().x, px(0.));
        assert_eq!(f.caret(), Some(f.text.len()));
        assert_eq!(f.bounds(), area);
    });
    cx.simulate_click(point(area.center().x, end.center().y), Default::default());
    assert!((thumb(&mut cx).unwrap().center().x - area.center().x).abs() <= px(1.));
    cx.simulate_keystrokes("secondary-a backspace");
    assert!(thumb(&mut cx).is_none());
}

fn field_thumb(
    field: &Entity<Field>,
    cx: &mut VisualTestContext,
) -> Option<gpui::Bounds<gpui::Pixels>> {
    let area = field.read_with(cx, |f, _| f.bounds());
    cx.update(|w, _| {
        w.painted_quads()
            .into_iter()
            .map(|q| q.bounds.map(|v| px(v.as_f32() / w.scale_factor())))
            .find(|rect| {
                rect.bottom() == area.bottom()
                    && rect.size.height <= px(4.)
                    && rect.size.width >= px(24.)
                    && rect.size.width < area.size.width
            })
    })
}

#[gpui::test]
async fn horizontal_thumb_follows_the_wheel_and_disappears_when_text_fits(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, false).await;
    cx.update(|_, cx| cx.set_reduce_motion(false));
    cx.simulate_resize(gpui::size(px(220.), px(100.)));
    field.update(&mut cx, |f, cx| {
        f.hint = Key::Search;
        f.set("abcdef".repeat(10), cx);
    });
    cx.simulate_keystrokes("home");
    let advance = |cx: &mut VisualTestContext, ms| {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(ms));
        cx.update(|w, cx| w.simulate_next_frame(cx));
    };
    let area = field.read_with(&cx, |f, _| f.bounds());
    let position = area.center();
    let edge = point(position.x, area.bottom() - px(2.));
    cx.simulate_mouse_move(position, None, Default::default());
    advance(&mut cx, 1000);
    advance(&mut cx, 120);
    assert!(field_thumb(&field, &mut cx).is_none());
    cx.simulate_mouse_move(edge, None, Default::default());
    advance(&mut cx, 120);
    let mut previous = field_thumb(&field, &mut cx).unwrap();
    assert_eq!(previous.size.height, px(4.));
    cx.simulate_mouse_move(position, None, Default::default());
    advance(&mut cx, 120);
    assert!(field_thumb(&field, &mut cx).is_none());
    for delta in [
        gpui::ScrollDelta::Lines(point(-2., 0.)),
        gpui::ScrollDelta::Pixels(point(px(-30.), px(0.))),
    ] {
        cx.simulate_event(gpui::ScrollEvent {
            position,
            delta,
            ..Default::default()
        });
        advance(&mut cx, 250);
        advance(&mut cx, 120);
        let after = field_thumb(&field, &mut cx).unwrap();
        assert!(after.left() > previous.left());
        assert_eq!(after.size.width, previous.size.width);
        assert_eq!(after.size.height, px(2.));
        previous = after;
    }
    advance(&mut cx, 1000);
    advance(&mut cx, 120);
    assert!(field_thumb(&field, &mut cx).is_none());
    cx.simulate_mouse_move(edge, None, Default::default());
    advance(&mut cx, 120);
    assert!(field_thumb(&field, &mut cx).is_some());
    cx.simulate_resize(gpui::size(px(1200.), px(100.)));
    advance(&mut cx, 120);
    assert!(field_thumb(&field, &mut cx).is_none());
    field.read_with(&cx, |f, _| assert_eq!(f.caret(), Some(0)));
}

#[gpui::test]
async fn multiline_draft_scrolls_to_follow_the_caret(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, false).await;
    // Given a draft taller than its viewport.
    field.update(&mut cx, |f, cx| f.set("line\n".repeat(30), cx));
    cx.simulate_keystrokes("secondary-home");
    field.read_with(&cx, |f, _| {
        assert_eq!(f.cursor, 0);
        assert_eq!(f.scroll.offset().y, px(0.));
    });
    // When the caret jumps to the end.
    cx.simulate_keystrokes("secondary-end");
    // The caret changes the scroll offset during paint. Measure the next layout.
    cx.update(|window, _| window.refresh());
    field.read_with(&cx, |f, _| {
        // Then the complete last line is visible.
        assert_eq!(f.cursor, f.text.len());
        assert!(f.scroll.offset().y < px(0.));
        let caret = f
            .layout
            .as_ref()
            .unwrap()
            .position_for_index(f.cursor)
            .unwrap();
        assert!(caret.y >= f.bounds().top() && caret.y + px(22.) <= f.bounds().bottom() + px(1.));
    });
}

#[gpui::test]
async fn scrolling_a_long_draft_preserves_the_insertion_point(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, false).await;
    // Given a draft taller than its viewport.
    field.update(&mut cx, |f, cx| f.set("line\n".repeat(30), cx));
    cx.simulate_keystrokes("secondary-home");
    cx.update(|window, _| window.refresh());
    let position = field.read_with(&cx, |f, _| f.bounds().center());
    // When the wheel moves the viewport away from the caret.
    cx.simulate_event(gpui::ScrollEvent {
        position,
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-60.))),
        ..Default::default()
    });
    field.read_with(&cx, |f, _| {
        assert!(f.scroll.offset().y < px(0.));
        assert_eq!(f.selection(), 0..0);
    });
    // Then typing still inserts at the start and reveals the caret.
    cx.simulate_input("x");
    field.read_with(&cx, |f, _| {
        assert!(f.text.starts_with("xline"));
        assert_eq!(f.scroll.offset().y, px(0.));
    });
}

#[gpui::test]
async fn credential_shortcuts_keep_secrets_off_the_clipboard(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, true).await;
    // Given a virtual clipboard with unrelated text.
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("original".into()));
    cx.simulate_input("secret");
    // When the user tries to copy and cut a credential.
    cx.simulate_keystrokes("secondary-a secondary-c secondary-x");
    field.read_with(&cx, |f, _| {
        // Then neither the field nor the clipboard changes.
        assert_eq!(f.text, "secret");
        assert_eq!(f.selection(), 0..6);
    });
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().as_deref(),
        Some("original")
    );
    cx.simulate_keystrokes("secondary-v");
    field.read_with(&cx, |f, _| assert_eq!(f.text, "original"));
}

#[gpui::test]
async fn vertical_navigation_recovers_the_column_after_a_short_line(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, false).await;
    cx.simulate_input("abcd\nx\nabcd");
    cx.simulate_keystrokes("secondary-home end down down");
    field.read_with(&cx, |f, _| assert_eq!(f.caret(), Some(f.text.len())));
    cx.simulate_keystrokes("shift-up shift-up");
    field.read_with(&cx, |f, _| assert_eq!(f.selection(), 4..f.text.len()));
    cx.simulate_keystrokes("left down left down");
    field.read_with(&cx, |f, _| assert_eq!(f.caret(), Some(7)));
}

#[gpui::test]
async fn clicking_rendered_markdown_edits_the_matching_source_byte(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, false).await;
    cx.simulate_input("## **A中文**\nend");
    let pos = field.read_with(&cx, |f, _| {
        let layout = f.layout.as_ref().unwrap();
        let i = f.visual("## **A".len());
        assert_eq!(i, 1);
        layout.position_for_index(i).unwrap() + point(px(1.), px(6.))
    });
    cx.simulate_click(pos, Default::default());
    cx.simulate_input("🦀");
    field.read_with(&cx, |f, _| {
        assert_eq!(f.text, "## **A🦀中文**\nend");
        assert_eq!(f.visual(f.cursor), "A🦀".len());
    });
    cx.simulate_keystrokes("secondary-a secondary-c");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().as_deref(),
        Some("## **A🦀中文**\nend")
    );
}

#[gpui::test]
async fn selecting_rendered_markdown_does_not_reflow_it(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, false).await;
    let raw = "## **alpha**\n_中文_ and `code`";
    let visible = "alpha\n中文 and code";
    cx.simulate_input(raw);
    let points = |cx: &VisualTestContext| {
        field.read_with(cx, |f, _| {
            assert_eq!(f.visual(f.text.len()), visible.len());
            let layout = f.layout.as_ref().unwrap();
            [0, 3, visible.find("code").unwrap()]
                .map(|i| layout.position_for_index(i).unwrap() + point(px(1.), px(6.)))
        })
    };
    let [start, mid, end] = points(&cx);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    assert_eq!(points(&cx), [start, mid, end]);
    cx.simulate_mouse_move(mid, MouseButton::Left, Modifiers::default());
    field.read_with(&cx, |f, _| assert_eq!(&f.text[f.selection()], "alp"));
    cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
    assert_eq!(points(&cx), [start, mid, end]);
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    assert_eq!(points(&cx), [start, mid, end]);
    cx.simulate_event(gpui::MouseDownEvent {
        position: mid,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    cx.simulate_mouse_up(mid, MouseButton::Left, Modifiers::default());
    field.read_with(&cx, |f, _| assert_eq!(&f.text[f.selection()], "alpha"));
    assert_eq!(points(&cx), [start, mid, end]);
    cx.simulate_keystrokes("secondary-a secondary-c");
    assert_eq!(points(&cx), [start, mid, end]);
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().as_deref(),
        Some(raw)
    );
}

#[gpui::test]
async fn arrows_and_deletion_skip_hidden_delimiters(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, false).await;
    cx.simulate_input("A**中🦀**");
    cx.simulate_keystrokes("left");
    field.read_with(&cx, |f, _| assert_eq!(f.caret(), Some("A**中".len())));
    cx.simulate_keystrokes("end backspace");
    field.read_with(&cx, |f, _| assert_eq!(f.text, "A**中**"));
    cx.simulate_keystrokes("backspace");
    field.read_with(&cx, |f, _| assert_eq!(f.text, "A"));
    cx.simulate_keystrokes("secondary-z home right delete");
    field.read_with(&cx, |f, _| assert_eq!(f.text, "A"));
}

#[gpui::test]
async fn heading_sizes_change_without_moving_selection_or_hit_targets(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, false).await;
    let source = "# Sample\n## Sample\n### Sample\nSample";
    cx.simulate_input(source);
    cx.simulate_keystrokes("secondary-home");
    let measure = |cx: &VisualTestContext| {
        field.read_with(cx, |f, _| {
            let layout = f.layout.as_ref().unwrap();
            let mut widths = Vec::new();
            let mut heights = Vec::new();
            for (start, _) in source.match_indices("Sample") {
                let at = f.visual(start);
                let left = layout.position_for_index(at).unwrap();
                let right = layout.position_for_index(at + 6).unwrap();
                widths.push(right.x - left.x);
                heights.push(layout.line_height(at));
                assert_eq!(f.index(left + point(px(1.), px(8.))), start);
                assert_eq!(f.index(right + point(px(1.), px(8.))), start + 6);
            }
            assert!(
                widths.windows(2).all(|pair| pair[0] > pair[1]),
                "{widths:?}"
            );
            assert!(
                heights.windows(2).all(|pair| pair[0] > pair[1]),
                "{heights:?}"
            );
            (widths, heights)
        })
    };
    let metrics = measure(&cx);
    cx.simulate_keystrokes("secondary-a");
    assert_eq!(metrics, measure(&cx));
    cx.simulate_keystrokes("secondary-home down down down");
    field.read_with(&cx, |f, _| assert_eq!(f.caret(), source.rfind("Sample")));
    cx.simulate_keystrokes("up up");
    cx.simulate_input("中");
    field.read_with(&cx, |f, _| {
        assert_eq!(f.text, "# Sample\n## 中Sample\n### Sample\nSample")
    });
}

#[gpui::test]
async fn blank_lines_between_headings_remain_editable(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, false).await;
    cx.simulate_input("# 一\n\n## 二\n\n");
    cx.simulate_keystrokes("secondary-home down");
    field.read_with(&cx, |f, _| {
        assert_eq!(f.caret(), Some("# 一\n".len()));
        let layout = f.layout.as_ref().unwrap();
        let blank = layout.position_for_index(f.visual(f.cursor)).unwrap();
        assert_eq!(f.index(blank + point(px(100.), px(10.))), f.cursor);
    });
    cx.simulate_input("正文");
    field.read_with(&cx, |f, _| assert_eq!(f.text, "# 一\n正文\n## 二\n\n"));
}

#[gpui::test]
async fn releasing_outside_finishes_the_drag_even_without_a_last_move(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, false).await;
    cx.simulate_input("🦀中文");
    let bounds = field.read_with(&cx, |f, _| f.bounds());
    let right = bounds.origin + point(px(140.), px(8.));
    let left = bounds.origin + point(-px(20.), px(8.));
    cx.simulate_mouse_down(right, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(left, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(right, MouseButton::Left, Modifiers::default());
    field.read_with(&cx, |f, _| assert_eq!(f.selection(), 0..f.text.len()));
}

#[gpui::test]
async fn rich_checkbox_click_toggles_source_without_touching_the_margin(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, false).await;
    let source = "- **一**\n- [ ] 二🦀";
    cx.simulate_input(source);
    let pos = field.read_with(&cx, |f, _| {
        let layout = f.layout.as_ref().unwrap();
        let i = f.visual(source.find("- [").unwrap());
        assert_eq!(i, "• 一\n".len());
        layout.position_for_index(i).unwrap() + point(px(2.), px(8.))
    });
    cx.simulate_click(pos - point(px(6.), px(0.)), Default::default());
    field.read_with(&cx, |f, _| assert_eq!(f.text, source));
    cx.simulate_click(pos, Default::default());
    field.read_with(&cx, |f, _| assert_eq!(f.text, "- **一**\n- [x] 二🦀"));
    cx.simulate_keystrokes("secondary-a secondary-c");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().as_deref(),
        Some("- **一**\n- [x] 二🦀")
    );
    cx.simulate_keystrokes("secondary-z");
    field.read_with(&cx, |f, _| assert_eq!(f.text, source));
}

#[gpui::test]
async fn rich_markers_are_atomic_for_caret_and_deletion(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, false).await;
    cx.simulate_input("- [x] **二**");
    cx.simulate_keystrokes("home right");
    field.read_with(&cx, |f, _| assert_eq!(f.caret(), Some(5)));
    cx.simulate_keystrokes("left");
    field.read_with(&cx, |f, _| assert_eq!(f.caret(), Some(0)));
    cx.simulate_keystrokes("right right backspace");
    field.read_with(&cx, |f, _| assert_eq!(f.text, "**二**"));
    cx.simulate_keystrokes("secondary-z home delete");
    field.read_with(&cx, |f, _| assert_eq!(f.text, "**二**"));
}

#[gpui::test]
async fn nested_task_click_undo_redo_and_copy_keep_markdown(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, false).await;
    let raw = "> - [ ] 父🦀\n>   - [X] ~~子~~\n\n---\n\n`- [ ]`";
    cx.simulate_input(raw);
    cx.simulate_keystrokes("secondary-home");
    let pos = field.read_with(&cx, |f, _| {
        let at = f.visual(raw.find("- [X]").unwrap());
        f.layout.as_ref().unwrap().position_for_index(at).unwrap() + point(px(2.), px(8.))
    });
    cx.simulate_click(pos, Default::default());
    let unchecked = raw.replace("[X]", "[ ]");
    for (keys, expected) in [
        ("secondary-a secondary-c", unchecked.as_str()),
        ("secondary-z secondary-a secondary-c", raw),
        ("secondary-shift-z secondary-a secondary-c", &unchecked),
    ] {
        cx.simulate_keystrokes(keys);
        field.read_with(&cx, |f, _| assert_eq!(f.text, expected, "{keys}"));
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some(expected)
        );
    }
}

#[gpui::test]
async fn draft_keeps_pipe_and_math_syntax_editable_as_text(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, false).await;
    let raw = "| A | B |\n| --- | --- |\n| 中 | $x^2$ |\n\n$$\\frac{1}{2}$$";
    cx.simulate_input(raw);
    field.read_with(&cx, |f, _| {
        assert_eq!(f.visual(raw.len()), raw.len());
        assert_eq!(f.text, raw);
    });
    cx.simulate_keystrokes("backspace secondary-z secondary-a secondary-c");
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().as_deref(),
        Some(raw)
    );
}

#[gpui::test]
async fn block_layout_keeps_hit_testing_and_selection_in_source_coordinates(
    cx: &mut TestAppContext,
) {
    let (field, mut cx) = field(cx, false).await;
    let raw = "## 中文\n- [ ] 任务\n> 引用\n```rs\n代码🦀\n```\n正文";
    field.update(&mut cx, |f, cx| {
        f.expanded.set(true);
        f.fill_height.set(true);
        f.set(raw.to_owned(), cx);
    });
    cx.simulate_keystrokes("secondary-home");
    let points = field.read_with(&cx, |f, _| {
        let layout = f.layout.as_ref().unwrap();
        ["中文", "任务", "引用", "代码", "正文"].map(|word| {
            let at = raw.find(word).unwrap();
            let p = layout.position_for_index(f.visual(at)).unwrap() + point(px(1.), px(9.));
            assert_eq!(f.index(p), at, "{word}");
            p
        })
    });
    assert!(points.windows(2).all(|pair| pair[0].y < pair[1].y));
    cx.simulate_mouse_down(points[0], MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(points[4], MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(points[4], MouseButton::Left, Modifiers::default());
    field.read_with(&cx, |f, _| {
        assert_eq!(&f.text[f.selection()], &raw[3..raw.find("正文").unwrap()])
    });
    cx.simulate_click(points[3], Modifiers::default());
    cx.simulate_input("改");
    field.read_with(&cx, |f, _| {
        assert_eq!(f.text, raw.replace("代码", "改代码"))
    });
}

#[gpui::test]
async fn heading_and_ordered_prefixes_exit_in_one_step(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, false).await;
    for (raw, keys, expected) in [
        ("## **标题**", "home backspace", "**标题**"),
        ("12. 正文", "home right right right right backspace", "正文"),
        ("> ## 标题", "home right right backspace", "> 标题"),
        (
            "1. **标题**",
            "home right right right backspace",
            "**标题**",
        ),
    ] {
        cx.simulate_keystrokes("secondary-a");
        cx.simulate_input(raw);
        cx.simulate_keystrokes(keys);
        field.read_with(&cx, |f, _| assert_eq!(f.text, expected));
        cx.simulate_keystrokes("secondary-z");
        field.read_with(&cx, |f, _| assert_eq!(f.text, raw));
    }
}
