use super::{Field, Key, Locale};
use crate::runtime::preferences::General;
use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};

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
async fn search_keeps_long_pastes_and_caret_on_one_line(cx: &mut TestAppContext) {
    let (field, mut cx) = field(cx, false).await;
    cx.update(|w, cx| {
        field.update(cx, |f, cx| {
            f.hint = Key::Search;
            f.paste(&"长文本 abc\r\n".repeat(160), w, cx);
        });
    });
    cx.update(|w, _| w.refresh());
    field.read_with(&cx, |f, _| {
        assert_eq!(f.text, "长文本 abc ".repeat(160));
        let caret = f
            .layout
            .as_ref()
            .unwrap()
            .position_for_index(f.cursor)
            .unwrap();
        assert!(f.scroll.offset().x < px(0.), "{caret:?} {:?}", f.bounds());
        assert!(caret.x >= f.bounds().left() && caret.x <= f.bounds().right());
        assert!(caret.y >= f.bounds().top() && caret.y + px(21.) <= f.bounds().bottom());
    });
    cx.simulate_keystrokes("home");
    field.read_with(&cx, |f, _| assert_eq!(f.scroll.offset().x, px(0.)));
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
