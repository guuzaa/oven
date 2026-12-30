use super::{Arc, Block, BlockKind, TestAppContext, Ui, point, px, questions::toggle_composer};
use crate::desktop::sample_history;
use crate::runtime::preferences::{Appearance, General};
use gpui::{Bounds, MouseButton, Pixels, ScrollDelta, ScrollEvent, size};

fn session_area(ui: &mut Ui, list: &gpui::ListState) -> Bounds<Pixels> {
    let mut area = list.viewport_bounds();
    let right = ui.cx.debug_bounds("resize-workbench").map_or_else(
        || ui.cx.update(|w, _| w.viewport_size().width),
        |divider| divider.left(),
    );
    area.size.width = right - area.left();
    area
}

fn scrollbar(ui: &mut Ui, area: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
    ui.cx.update(|w, _| {
        w.painted_quads()
            .into_iter()
            .map(|q| q.bounds.map(|v| px(v.as_f32() / w.scale_factor())))
            .find(|rect| {
                (px(4.)..=px(8.)).contains(&rect.size.width)
                    && (rect.center().x - (area.right() - px(5.))).abs() <= px(0.5)
                    && rect.is_contained_within(&area)
            })
    })
}

fn track_opacity(ui: &mut Ui, area: Bounds<Pixels>) -> f32 {
    let track = Bounds::new(
        point(area.right() - px(10.), area.top()),
        size(px(10.), area.size.height),
    );
    ui.cx.update(|w, _| {
        w.painted_quads()
            .into_iter()
            .find(|q| q.bounds.map(|v| px(v.as_f32() / w.scale_factor())) == track)
            .and_then(|q| q.background.as_solid())
            .map_or(0., |color| color.a)
    })
}

fn track_visible(ui: &mut Ui, area: Bounds<Pixels>) -> bool {
    track_opacity(ui, area) > 0.
}

fn scroll(ui: &mut Ui, area: Bounds<Pixels>, dy: f32) {
    ui.cx.simulate_event(ScrollEvent {
        position: area.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
        ..Default::default()
    });
}

fn wheel(ui: &mut Ui, area: Bounds<Pixels>, lines: f32) {
    ui.cx.simulate_event(ScrollEvent {
        position: area.center(),
        delta: ScrollDelta::Lines(point(0., lines)),
        ..Default::default()
    });
}

#[gpui::test]
fn outline_scrollbar_requires_real_overflow(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|_, _, cx| cx.set_reduce_motion(true));
    let rail = ui.step(|s, _, _| s.session_layout.scroll.0.borrow().base_handle.clone());
    for (n, height, expected) in [
        (24, 712., false),
        (24, 700., false),
        (24, 689., false),
        (26, 700., false),
        (26, 699., false),
        (26, 697., true),
        (120, 700., true),
    ] {
        ui.cx
            .simulate_mouse_move(point(px(1.), px(1.)), None, Default::default());
        let list = ui.session(|session, _, cx| {
            let mut frame = session.frame.clone();
            Arc::make_mut(&mut frame.history).blocks = (0..n)
                .flat_map(|i| {
                    [
                        Arc::new(Block::new(BlockKind::User, format!("turn {i}"))),
                        Arc::new(Block::new(BlockKind::Assistant, "ok")),
                    ]
                })
                .collect();
            session.update(frame, cx);
            assert_eq!(session.activity.turns.len(), n);
            session.list.clone()
        });
        let chrome =
            ui.cx.update(|w, _| w.viewport_size().height) - list.viewport_bounds().size.height;
        ui.cx.simulate_resize(size(px(780.), px(height) + chrome));
        ui.advance_frame(16);
        let area = rail.bounds();
        ui.cx.simulate_mouse_move(
            point(area.right() - px(2.), area.center().y),
            None,
            Default::default(),
        );
        ui.advance_frame(1000);
        let area = rail.bounds();
        let visible = scrollbar(&mut ui, area).is_some();
        let max = rail.max_offset().y;
        assert_eq!(list.viewport_bounds().size.height, px(height));
        assert_eq!(
            visible, expected,
            "{n} turns in {height}px, overflow {max:?}"
        );
    }
    let before = rail.offset().y;
    wheel(&mut ui, rail.bounds(), 2.);
    assert!(rail.offset().y > before);
}

#[gpui::test]
fn wheel_preserves_direction_when_a_virtual_row_shrinks(cx: &mut TestAppContext) {
    const START: usize = 950;
    const DYNAMIC: usize = START + 5;
    let mut ui = Ui::new(cx);
    ui.step(|_, _, cx| cx.set_reduce_motion(false));
    let (list, original) = ui.session(|c, _, cx| {
        sample_history::populate(c, cx);
        let original = c.frame.clone();
        let mut frame = original.clone();
        Arc::make_mut(&mut frame.history).blocks[DYNAMIC] = Arc::new(Block::new(
            BlockKind::Assistant,
            format!("~~~\n{}~~~", "some code\n".repeat(12)),
        ));
        c.update(frame, cx);
        c.list.scroll_to(gpui::ListOffset {
            item_ix: START,
            offset_in_item: px(0.),
        });
        (c.list.clone(), original)
    });
    let area = session_area(&mut ui, &list);
    let bounds = || list.bounds_for_item(DYNAMIC).unwrap();
    let start = bounds();
    assert!(list.is_scrolled_to_end().is_none());
    wheel(&mut ui, area, -3.);
    ui.advance_frame(16);
    let first = start.top() - bounds().top();
    assert!(first > px(0.) && first < px(60.));
    ui.session(|c, _, cx| c.update(original, cx));
    assert!(bounds().size.height < start.size.height);
    assert!((start.top() - bounds().top() - first).abs() < px(0.1));
    wheel(&mut ui, area, -3.);
    ui.advance_frame(16);
    let next = start.top() - bounds().top();
    assert!(next > first && next <= px(120.1), "{first:?} -> {next:?}");
    ui.advance_frame(400);
    assert!((start.top() - bounds().top() - px(120.)).abs() < px(0.1));
}

#[gpui::test]
fn jump_to_latest_ignores_small_scrolls_and_stays_stable_near_the_threshold(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::new(cx);
    let list = ui.session(|c, _, cx| {
        sample_history::populate(c, cx);
        c.list.set_follow_mode(gpui::FollowMode::Tail);
        c.list.clone()
    });
    for (appearance, size) in [
        (Appearance::Light, crate::minimum_size()),
        (Appearance::Dark, size(px(1080.), px(760.))),
    ] {
        ui.step(|_, _, cx| cx.global_mut::<General>().appearance = appearance);
        ui.cx.simulate_resize(size);
        let area = session_area(&mut ui, &list);
        for (delta, visible) in [
            (2., false),
            (58., false),
            (80., true),
            (-60., true),
            (-60., false),
        ] {
            scroll(&mut ui, area, delta);
            ui.advance_frame(16);
            assert!(!list.is_following_tail());
            assert_eq!(
                ui.cx.debug_bounds("jump-latest").is_some(),
                visible,
                "{delta}"
            );
        }
        scroll(&mut ui, area, -40.);
        ui.advance_frame(16);
        assert!(list.is_following_tail());
        assert!(ui.cx.debug_bounds("jump-latest").is_none());
    }
}

#[gpui::test]
fn wheel_returns_to_the_tail_of_a_tall_last_row(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|_, _, cx| cx.set_reduce_motion(false));
    let list = ui.session(|c, _, cx| {
        sample_history::populate(c, cx);
        let mut frame = c.frame.clone();
        Arc::make_mut(&mut frame.live[0]).body = format!("~~~\n{}~~~", "last line\n".repeat(14));
        c.update(frame, cx);
        c.list.set_follow_mode(gpui::FollowMode::Tail);
        c.list.clone()
    });
    let area = session_area(&mut ui, &list);
    let bottom = || {
        list.bounds_for_item(list.item_count() - 1)
            .unwrap()
            .bottom()
    };
    let at_tail = bottom();
    assert!(list.is_following_tail());
    assert!(list.is_scrolled_to_end().is_none());
    assert!(at_tail <= ui.cx.debug_bounds("composer").unwrap().top());
    wheel(&mut ui, area, 3.);
    ui.advance_frame(400);
    assert!(!list.is_following_tail());
    assert!((bottom() - at_tail - px(60.)).abs() < px(0.1));
    assert!(ui.cx.debug_bounds("jump-latest").is_none());
    wheel(&mut ui, area, -3.);
    ui.advance_frame(400);
    assert!(
        (bottom() - at_tail).abs() < px(0.1),
        "{at_tail:?} -> {:?}",
        bottom()
    );
    assert!(list.is_following_tail());
    ui.session(|c, _, cx| {
        let mut frame = c.frame.clone();
        Arc::make_mut(&mut frame.live[0])
            .body
            .push_str("\n\n下一段");
        c.update(frame, cx);
    });
    assert!((bottom() - at_tail).abs() < px(0.1));
    assert!(list.is_following_tail());

    wheel(&mut ui, area, 1.);
    ui.advance_frame(400);
    wheel(&mut ui, area, -10.);
    ui.advance_frame(16);
    assert!(list.is_following_tail());
    wheel(&mut ui, area, 1.);
    ui.advance_frame(16);
    assert!(!list.is_following_tail());
    assert!(bottom() > at_tail);
    ui.advance_frame(400);
    assert!((bottom() - at_tail - px(20.)).abs() < px(0.1));
    assert!(ui.cx.debug_bounds("jump-latest").is_none());

    let anchor = list.logical_scroll_top();
    ui.session(|c, _, cx| {
        let mut frame = c.frame.clone();
        Arc::make_mut(&mut frame.live[0])
            .body
            .push_str(&"\n\nMore output".repeat(8));
        c.update(frame, cx);
    });
    ui.advance_frame(16);
    assert_eq!(list.logical_scroll_top(), anchor);
    assert!(ui.cx.debug_bounds("jump-latest").is_some());
}

#[gpui::test]
fn wheel_accumulates_reverses_and_yields_to_precise_input(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|_, _, cx| cx.set_reduce_motion(false));
    ui.step(sample_history::search);
    let handle = ui.step(|d, _, _| d.sidebar.result_scroll.0.borrow().base_handle.clone());
    let area = handle.bounds();
    let offset = || -handle.offset().y;
    wheel(&mut ui, area, -3.);
    assert_eq!(offset(), px(0.));
    ui.advance_frame(16);
    let first = offset();
    assert!(first > px(0.));
    wheel(&mut ui, area, -3.);
    ui.advance_frame(400);
    let total = offset();
    assert!(total > first * 2.);
    wheel(&mut ui, area, -3.);
    ui.advance_frame(400);
    assert!((offset() - total * 1.5).abs() < px(0.1));
    wheel(&mut ui, area, -6.);
    ui.advance_frame(16);
    let before = offset();
    wheel(&mut ui, area, 1.);
    ui.advance_frame(16);
    assert!(offset() < before);
    let before = offset();
    scroll(&mut ui, area, -30.);
    assert!((offset() - before - px(30.)).abs() < px(0.1));
    let stopped = offset();
    ui.advance_frame(400);
    assert_eq!(offset(), stopped);
    ui.step(|_, _, cx| cx.set_reduce_motion(true));
    wheel(&mut ui, area, 1.);
    assert!(offset() < stopped);
}

#[gpui::test]
fn wheel_track_and_drag_take_over_from_each_other(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|_, _, cx| cx.set_reduce_motion(false));
    ui.step(sample_history::search);
    let handle = ui.step(|d, _, _| d.sidebar.result_scroll.0.borrow().base_handle.clone());
    let area = handle.bounds();
    wheel(&mut ui, area, -6.);
    ui.advance_frame(32);
    let before = -handle.offset().y;
    let end = point(area.right() - px(5.), area.bottom() - px(1.));
    ui.cx.simulate_click(end, Default::default());
    ui.advance_frame(90);
    let midway = -handle.offset().y;
    assert!((midway - (before + handle.max_offset().y) * 0.5).abs() < px(1.));
    wheel(&mut ui, area, 6.);
    ui.advance_frame(32);
    let stopped = handle.offset();
    assert!(-stopped.y < midway);
    let thumb = scrollbar(&mut ui, area).unwrap();
    ui.cx
        .simulate_mouse_down(thumb.center(), MouseButton::Left, Default::default());
    ui.advance_frame(400);
    assert_eq!(handle.offset(), stopped);
    ui.cx
        .simulate_mouse_move(end, MouseButton::Left, Default::default());
    ui.cx
        .simulate_mouse_up(end, MouseButton::Left, Default::default());
    assert_eq!(-handle.offset().y, handle.max_offset().y);
}

#[gpui::test]
fn wheel_moves_expanded_draft_without_moving_transcript_or_caret(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|_, _, cx| cx.set_reduce_motion(false));
    ui.session(|c, _, cx| sample_history::populate(c, cx));
    let (list, draft) = ui.session(|c, _, _| (c.list.clone(), c.composer.draft.clone()));
    toggle_composer(&mut ui);
    ui.advance_frame(320);
    draft.update(&mut ui.cx, |f, cx| f.set("中文输入\n".repeat(100), cx));
    ui.cx.simulate_keystrokes("secondary-home");
    ui.advance_frame(1000);
    let top = list.logical_scroll_top();
    let area = draft.read_with(&ui.cx, |f, _| f.bounds());
    let caret = |ui: &Ui| draft.read_with(&ui.cx, |f, _| f.caret_bounds().unwrap().top());
    let start = caret(&ui);
    wheel(&mut ui, area, -5.);
    ui.advance_frame(32);
    let during = caret(&ui);
    assert!(during < start);
    ui.advance_frame(400);
    assert!(caret(&ui) < during);
    assert_eq!(draft.read_with(&ui.cx, |f, _| f.caret()), Some(0));
    assert_eq!(list.logical_scroll_top(), top);
}

#[gpui::test]
fn scrollbar_animates_and_reverses_without_moving_content(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|_, _, cx| cx.set_reduce_motion(false));
    ui.step(sample_history::search);
    let handle = ui.step(|d, _, _| d.sidebar.result_scroll.0.borrow().base_handle.clone());
    let area = handle.bounds();
    let offset = handle.offset();
    let edge = point(area.right() - px(5.), area.center().y);
    ui.cx.simulate_mouse_move(edge, None, Default::default());
    ui.advance_frame(60);
    let middle = scrollbar(&mut ui, area).unwrap();
    let alpha = track_opacity(&mut ui, area);
    assert_eq!(middle.size.width, px(6.));
    assert!(alpha > 0.);
    ui.advance_frame(60);
    let wide = scrollbar(&mut ui, area).unwrap();
    assert_eq!(wide.size.width, px(8.));
    assert_eq!(middle.center(), wide.center());
    assert!(track_opacity(&mut ui, area) > alpha);

    ui.cx
        .simulate_mouse_move(area.center(), None, Default::default());
    ui.advance_frame(60);
    assert_eq!(scrollbar(&mut ui, area), Some(middle));
    assert_eq!(track_opacity(&mut ui, area), alpha);
    ui.cx.simulate_mouse_move(edge, None, Default::default());
    assert_eq!(scrollbar(&mut ui, area), Some(middle));
    assert_eq!(track_opacity(&mut ui, area), alpha);
    ui.advance_frame(120);
    assert_eq!(scrollbar(&mut ui, area), Some(wide));
    ui.cx
        .simulate_mouse_move(area.center(), None, Default::default());
    ui.advance_frame(120);
    assert!(!track_visible(&mut ui, area));
    assert!(scrollbar(&mut ui, area).is_none());
    assert_eq!(handle.offset(), offset);
}

#[gpui::test]
fn transcript_and_expanded_draft_show_independent_scrollbars(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|_, _, cx| cx.set_reduce_motion(true));
    ui.session(|c, _, cx| sample_history::populate(c, cx));
    let list = ui.session(|c, _, _| c.list.clone());
    for (appearance, size) in [
        (Appearance::Light, crate::minimum_size()),
        (Appearance::Dark, size(px(1080.), px(760.))),
    ] {
        ui.step(|d, _, cx| {
            d.apply_general(
                General {
                    appearance,
                    ..Default::default()
                },
                cx,
            )
        });
        ui.cx.simulate_resize(size);
        let viewport = session_area(&mut ui, &list);
        scroll(&mut ui, viewport, -60.);
        let thumb = scrollbar(&mut ui, viewport).expect("transcript thumb");
        assert!(thumb.top() > viewport.top() + px(crate::ui::HEADER));
        assert!(thumb.bottom() < ui.cx.debug_bounds("composer").unwrap().top());
        ui.advance_frame(1000);
        assert!(scrollbar(&mut ui, viewport).is_none());
        let top = list.logical_scroll_top();

        toggle_composer(&mut ui);
        let draft = ui.session(|c, _, _| c.composer.draft.clone());
        let field = draft.read_with(&ui.cx, |f, _| f.bounds());
        scroll(&mut ui, field, -60.);
        assert!(scrollbar(&mut ui, field).is_none());
        draft.update(&mut ui.cx, |f, cx| f.set("多轮对话\n".repeat(100), cx));
        ui.cx.simulate_keystrokes("secondary-home");
        ui.advance_frame(1000);
        let field = draft.read_with(&ui.cx, |f, _| f.bounds());
        scroll(&mut ui, field, -100.);
        let first = scrollbar(&mut ui, field).expect("expanded draft thumb");
        ui.advance_frame(500);
        scroll(&mut ui, field, -100.);
        ui.advance_frame(500);
        let second = scrollbar(&mut ui, field).expect("continued scroll extends visibility");
        assert!(second.top() > first.top());
        assert_eq!(second.size.width, px(4.));
        assert!(!track_visible(&mut ui, field));
        ui.cx
            .simulate_mouse_move(second.center(), None, Default::default());
        let wide = scrollbar(&mut ui, field).unwrap();
        assert_eq!(wide.size.width, px(8.));
        assert_eq!(wide.center(), second.center());
        assert!(track_visible(&mut ui, field));
        ui.cx
            .simulate_mouse_move(field.center(), None, Default::default());
        assert_eq!(scrollbar(&mut ui, field), Some(second));
        assert!(!track_visible(&mut ui, field));
        assert_eq!(list.logical_scroll_top(), top);
        ui.advance_frame(500);
        assert!(scrollbar(&mut ui, field).is_none());

        toggle_composer(&mut ui);
        let compact = draft.read_with(&ui.cx, |f, _| f.bounds());
        assert!(compact.size.height < field.size.height);
        scroll(&mut ui, compact, -60.);
        assert!(scrollbar(&mut ui, compact).is_some());
        draft.update(&mut ui.cx, |f, cx| f.set(String::new(), cx));
        assert!(scrollbar(&mut ui, compact).is_none());
    }
}

fn grab(ui: &mut Ui, area: Bounds<Pixels>) -> Bounds<Pixels> {
    let edge = point(area.right() - px(2.), area.center().y);
    ui.cx.simulate_mouse_move(edge, None, Default::default());
    ui.advance_frame(1000);
    let thumb = scrollbar(ui, area).expect("hovering at the edge reveals the scrollbar");
    assert_eq!(thumb.size.width, px(8.));
    ui.cx
        .simulate_mouse_down(thumb.center(), MouseButton::Left, Default::default());
    thumb
}

#[gpui::test]
fn transcript_scrollbar_tracks_the_panel_edge_and_clears_the_divider(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|_, _, cx| cx.set_reduce_motion(true));
    ui.cx.simulate_resize(size(px(1600.), px(860.)));
    ui.session(|c, _, cx| sample_history::populate(c, cx));
    let list = ui.session(|c, _, _| c.list.clone());
    let left = MouseButton::Left;
    let area = session_area(&mut ui, &list);
    let thumb = grab(&mut ui, area);
    assert_eq!(thumb.right(), px(1599.));
    ui.cx
        .simulate_mouse_up(thumb.center(), left, Default::default());

    let toggle = ui.cx.debug_bounds("toggle-workbench").unwrap();
    ui.cx.simulate_click(toggle.center(), Default::default());
    let divider = ui.cx.debug_bounds("resize-workbench").unwrap();
    let area = session_area(&mut ui, &list);
    let thumb = grab(&mut ui, area);
    assert_eq!(thumb.right(), divider.left() - px(1.));
    let top = point(thumb.center().x, area.top() + px(crate::ui::HEADER));
    ui.cx.simulate_mouse_move(top, left, Default::default());
    ui.cx.simulate_mouse_up(top, left, Default::default());
    assert_eq!(list.logical_scroll_top(), gpui::ListOffset::default());
    assert_eq!(ui.cx.debug_bounds("resize-workbench"), Some(divider));

    let end = divider.center() - point(px(48.), px(0.));
    ui.cx
        .simulate_mouse_down(divider.center(), left, Default::default());
    ui.cx.simulate_mouse_move(end, left, Default::default());
    ui.cx.simulate_mouse_up(end, left, Default::default());
    let resized = ui.cx.debug_bounds("resize-workbench").unwrap();
    assert!(resized.left() < divider.left());
    let area = session_area(&mut ui, &list);
    let thumb = grab(&mut ui, area);
    assert_eq!(thumb.right(), resized.left() - px(1.));
    ui.cx
        .simulate_mouse_up(thumb.center(), left, Default::default());
}

#[gpui::test]
fn clicking_transcript_track_reaches_both_ends(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|_, _, cx| cx.set_reduce_motion(false));
    ui.session(|c, _, cx| sample_history::populate(c, cx));
    let list = ui.session(|c, _, _| c.list.clone());
    let area = session_area(&mut ui, &list);
    let x = area.right() - px(5.);
    let top = area.top() + px(crate::ui::HEADER + 1.);
    let bottom = ui.cx.debug_bounds("composer").unwrap().top()
        - px(crate::desktop::view::TRANSCRIPT_GAP + 1.);
    let initial = list.logical_scroll_top().item_ix;
    ui.cx.simulate_click(point(x, top), Default::default());
    ui.advance_frame(90);
    assert!(list.logical_scroll_top().item_ix.abs_diff(initial / 2) <= 2);
    ui.advance_frame(90);
    assert_eq!(list.logical_scroll_top(), gpui::ListOffset::default());
    ui.cx.simulate_click(point(x, bottom), Default::default());
    ui.advance_frame(90);
    assert!((400..700).contains(&list.logical_scroll_top().item_ix));
    assert!(!list.is_following_tail());
    ui.advance_frame(90);
    assert!(list.is_following_tail());
}

#[gpui::test]
fn track_click_retargets_and_yields_to_wheel_and_reduced_motion(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|_, _, cx| cx.set_reduce_motion(false));
    ui.step(sample_history::search);
    let handle = ui.step(|d, _, _| d.sidebar.result_scroll.0.borrow().base_handle.clone());
    let area = handle.bounds();
    let x = area.right() - px(5.);
    let top = point(x, area.top() + px(1.));
    let bottom = point(x, area.bottom() - px(1.));
    let max = handle.max_offset().y;
    ui.cx.simulate_click(bottom, Default::default());
    assert_eq!(handle.offset().y, px(0.));
    ui.advance_frame(90);
    assert!((handle.offset().y + max * 0.5).abs() < px(1.));
    let middle = scrollbar(&mut ui, area).unwrap();
    assert!((middle.center().y - area.center().y).abs() <= px(1.));
    ui.cx.simulate_click(top, Default::default());
    ui.advance_frame(90);
    assert!((handle.offset().y + max * 0.25).abs() < px(1.));
    scroll(&mut ui, area, -50.);
    let interrupted = handle.offset();
    ui.advance_frame(240);
    assert_eq!(handle.offset(), interrupted);
    assert!(interrupted.y < -max * 0.25);
    ui.step(|_, _, cx| cx.set_reduce_motion(true));
    ui.cx.simulate_click(bottom, Default::default());
    assert_eq!(handle.offset().y, -max);
    ui.step(|d, _, _| assert!(d.sidebar.filtering));
}

#[gpui::test]
fn dragging_expanded_draft_interrupts_track_animation(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|_, _, cx| cx.set_reduce_motion(false));
    toggle_composer(&mut ui);
    ui.advance_frame(320);
    let draft = ui.session(|c, _, _| c.composer.draft.clone());
    draft.update(&mut ui.cx, |f, cx| f.set("中文输入\n".repeat(100), cx));
    ui.cx.simulate_keystrokes("secondary-home");
    ui.advance_frame(1000);
    let area = draft.read_with(&ui.cx, |f, _| f.bounds());
    let middle = point(area.right() - px(5.), area.center().y);
    let left = MouseButton::Left;
    ui.cx.simulate_mouse_down(middle, left, Default::default());
    ui.cx
        .simulate_mouse_move(point(middle.x, middle.y + px(1.)), left, Default::default());
    ui.advance_frame(90);
    let caret = draft.read_with(&ui.cx, |f, _| f.caret_bounds().unwrap());
    assert!(caret.top() < area.top());
    let thumb = scrollbar(&mut ui, area).unwrap();
    assert!(thumb.top() > area.top() + px(3.) && thumb.center().y < middle.y);

    let target = point(middle.x, middle.y + px(48.));
    ui.cx.simulate_mouse_move(target, left, Default::default());
    ui.cx.simulate_mouse_up(target, left, Default::default());
    let moved = scrollbar(&mut ui, area).unwrap();
    assert!((moved.center().y - target.y).abs() <= px(1.));
    ui.advance_frame(240);
    assert_eq!(
        scrollbar(&mut ui, area).unwrap().center().y,
        moved.center().y
    );
    draft.read_with(&ui.cx, |f, _| {
        assert_eq!(f.caret(), Some(0));
        assert!(f.caret_bounds().unwrap().top() < caret.top());
    });
}

#[gpui::test]
fn drag_across_unmeasured_turns_and_resume_following(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|c, _, cx| sample_history::populate(c, cx));
    let list = ui.session(|c, _, _| c.list.clone());
    let area = session_area(&mut ui, &list);
    let resize = ui.cx.debug_bounds("session-right").unwrap();
    let thumb = grab(&mut ui, area);
    assert!(thumb.left() > resize.right());
    let left = MouseButton::Left;
    ui.cx
        .simulate_mouse_move(area.origin, left, Default::default());
    assert_eq!(list.logical_scroll_top(), gpui::ListOffset::default());
    let end = area.bottom_right();
    ui.cx.simulate_mouse_move(end, left, Default::default());
    assert!(list.is_following_tail());
    ui.cx
        .simulate_mouse_move(area.center(), left, Default::default());
    assert!(!list.is_following_tail());
    assert!((400..700).contains(&list.logical_scroll_top().item_ix));
    ui.cx.simulate_mouse_move(end, left, Default::default());
    ui.cx.simulate_mouse_up(end, left, Default::default());
    assert!(list.is_following_tail());
    assert!(ui.cx.debug_bounds("jump-latest").is_none());
    assert_eq!(ui.cx.debug_bounds("session-right"), Some(resize));
}

#[gpui::test]
fn dragging_draft_keeps_insertion_point_and_stops_on_release(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|c, _, cx| sample_history::populate(c, cx));
    let (list, draft) = ui.session(|c, _, _| (c.list.clone(), c.composer.draft.clone()));
    toggle_composer(&mut ui);
    ui.advance_frame(320);
    draft.update(&mut ui.cx, |f, cx| f.set("中文输入\n".repeat(100), cx));
    ui.cx.simulate_keystrokes("secondary-home");
    ui.advance_frame(1000);
    let area = draft.read_with(&ui.cx, |f, _| f.bounds());
    let top = list.logical_scroll_top();
    let thumb = grab(&mut ui, area);
    let left = MouseButton::Left;
    ui.cx
        .simulate_mouse_move(area.center(), left, Default::default());
    ui.advance_frame(1200);
    let moved = scrollbar(&mut ui, area).unwrap();
    assert_eq!(moved.size.width, px(8.));
    assert!(track_visible(&mut ui, area));
    assert!(moved.top() > thumb.top());
    assert!((moved.center().y - area.center().y).abs() <= px(1.));
    let caret = draft.read_with(&ui.cx, |f, _| f.caret_bounds().unwrap());
    assert!(caret.top() < area.top());
    ui.cx
        .simulate_mouse_up(area.center(), left, Default::default());
    ui.advance_frame(60);
    assert!(track_visible(&mut ui, area));
    assert_eq!(scrollbar(&mut ui, area).unwrap().size.width, px(6.));
    ui.advance_frame(60);
    assert!(!track_visible(&mut ui, area));
    assert_eq!(scrollbar(&mut ui, area).unwrap().size.width, px(4.));
    ui.cx
        .simulate_mouse_move(area.origin, None, Default::default());
    ui.advance_frame(1000);
    assert!(scrollbar(&mut ui, area).is_none());
    draft.read_with(&ui.cx, |f, _| {
        assert_eq!(f.caret(), Some(0));
        assert_eq!(f.caret_bounds(), Some(caret));
    });
    assert_eq!(list.logical_scroll_top(), top);
}

#[gpui::test]
fn drag_search_results_to_last_row_without_opening_it(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(sample_history::search);
    let handle = ui.step(|d, _, _| d.sidebar.result_scroll.0.borrow().base_handle.clone());
    let area = handle.bounds();
    grab(&mut ui, area);
    let end = area.bottom_right();
    ui.cx
        .simulate_mouse_move(end, MouseButton::Left, Default::default());
    ui.cx
        .simulate_mouse_up(end, MouseButton::Left, Default::default());
    assert!(handle.max_offset().y > px(0.));
    assert_eq!(handle.offset().y, -handle.max_offset().y);
    ui.step(|d, _, _| assert!(d.sidebar.filtering));
}

#[gpui::test]
fn drag_within_a_single_long_reply_accounts_for_the_composer(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let list = ui.session(|c, _, cx| {
        let mut frame = c.frame.clone();
        Arc::make_mut(&mut frame.history).blocks = vec![Arc::new(Block::new(
            BlockKind::Assistant,
            format!("~~~\n{}~~~", "some code\n".repeat(64)),
        ))];
        c.update(frame, cx);
        c.list.clone()
    });
    let area = session_area(&mut ui, &list);
    let thumb = grab(&mut ui, area);
    let max = -list.scroll_px_offset_for_scrollbar().y;
    assert!(max > px(0.) && list.is_following_tail());
    let start = point(thumb.center().x, thumb.top() + px(2.));
    let target = point(
        start.x,
        (area.top() + px(crate::ui::HEADER + 3.) + thumb.top()) * 0.5 + px(2.),
    );
    let button = MouseButton::Left;
    ui.cx
        .simulate_mouse_up(thumb.center(), button, Default::default());
    ui.cx.simulate_mouse_down(start, button, Default::default());
    assert_eq!(-list.scroll_px_offset_for_scrollbar().y, max);
    ui.cx
        .simulate_mouse_move(target, button, Default::default());
    ui.cx.simulate_mouse_up(target, button, Default::default());
    assert!(!list.is_following_tail());
    assert!((list.scroll_px_offset_for_scrollbar().y + max * 0.5).abs() < px(2.));
}
