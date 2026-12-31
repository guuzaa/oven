use super::{Arc, TestAppContext, Ui, point, px};

#[gpui::test]
fn scanning_the_outline_keeps_selection_and_does_not_fetch_deferred_history(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::with_size(cx, gpui::size(px(1500.), px(900.)));
    let (sender, requests) = tokio::sync::watch::channel(usize::MAX);
    let list = ui.session(|s, _, cx| {
        crate::desktop::sample_history::populate(s, cx);
        let mut frame = s.frame.clone();
        let history = Arc::make_mut(&mut frame.history);
        history.message_count = history.blocks.len();
        let deferred = Arc::make_mut(&mut history.blocks[377]);
        deferred.body = "尚未加载完的 **长回答**。\n\n```rust\nlet n = ".into();
        deferred.message_index = Some(377);
        history.deferred = Arc::from([377]);
        Arc::make_mut(&mut history.blocks[401]).body = "alpha beta".into();
        Arc::make_mut(&mut history.blocks[395]).body =
            "# 结果\n\n- **第一项**\n- 第二项\n\n```rust\nlet n = 2;\n```".into();
        s.viewport = Some(sender);
        s.update(frame, cx);
        s.list.clone()
    });
    let before = ui.bounds("text-401-0-0");
    let position = before.origin + point(px(4.), px(8.));
    ui.click_count(position, 2);
    ui.session(|s, _, _| assert_eq!(s.reading.selected(401), Some("alpha")));
    assert!(!requests.has_changed().unwrap());
    let offset = list.logical_scroll_top();
    for (marker, ms) in [
        ("turn-marker-204", 16),
        ("turn-marker-195", 16),
        ("turn-marker-201", 16),
        ("turn-marker-197", 750),
        ("turn-marker-188", 750),
    ] {
        let target = ui.bounds(marker);
        ui.hover(target.center());
        ui.advance_frame(ms);
        ui.cx.run_until_parked();
        if ms > 16 {
            assert!(ui.visible("turn-preview"), "{marker}");
            assert!(ui.visible("turn-preview-body"), "{marker}");
        }
        assert!(!requests.has_changed().unwrap());
        assert_eq!(list.logical_scroll_top(), offset);
        assert_eq!(ui.cx.debug_bounds("text-401-0-0"), Some(before));
        ui.session(|s, _, _| assert_eq!(s.reading.selected(401), Some("alpha")));
    }
    // Navigating there should request the missing page, unlike a hover.
    ui.click_and_wait("turn-marker-188", 16);
    assert_eq!(*requests.borrow(), 377);
}
