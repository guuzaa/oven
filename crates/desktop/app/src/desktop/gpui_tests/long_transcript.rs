use super::{AppPhase, Arc, Item, TestAppContext, TurnId, Ui, fixture, point, px};
use crate::model::Projection;
use gpui::{ListOffset, ListState, Pixels, ScrollDelta, ScrollEvent};
use oven_app::{AgentEvent, AgentEventEnvelope, AppEventKind, HistoryEntry, StreamEvent};
use oven_llm::Message;

fn entry(message: Message) -> HistoryEntry {
    HistoryEntry {
        timestamp: 1,
        message: Arc::new(message),
        model: None,
        thinking_ms: None,
    }
}

fn visible_slice(ui: &mut Ui) -> (usize, usize, Pixels) {
    ui.session(|s, _, _| {
        assert!(!s.list.is_following_tail());
        let index = s.list.logical_scroll_top().item_ix;
        let Item::Slice(row, slice) = s.activity.item(index) else {
            panic!("expected a streamed page at {index}");
        };
        let bounds = s.list.bounds_for_item(index).unwrap();
        (row, slice.start, bounds.top())
    })
}

fn assert_still_reading(ui: &mut Ui, expected: (usize, usize, Pixels)) {
    let (row, start, top) = visible_slice(ui);
    assert_eq!((row, start), (expected.0, expected.1));
    assert!(
        (top - expected.2).abs() <= px(2.),
        "{top:?} vs {:?}",
        expected.2
    );
}

#[gpui::test]
fn delayed_history_page_keeps_the_current_streamed_slice(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let mut state = fixture::state();
    let turn_id = TurnId::next();
    state.levels.phase = AppPhase::Running { turn_id };
    // A pending reveal of an earlier long answer arrives after jumping to a live reply.
    let original = format!("{}。\n\n", "归档前的内容".repeat(16)).repeat(8192);
    assert!(original.len() > 2 * 1024 * 1024);
    state.history = (0..257)
        .map(|i| {
            entry(if i == 1 {
                Message::assistant_text(original.chars().take(220).collect::<String>())
            } else if i % 2 == 0 {
                Message::user_text(format!("Question {i}"))
            } else {
                Message::assistant_text(format!("Answer {i}"))
            })
        })
        .collect();
    state.deferred_history = Arc::from([1]);
    let mut projection = Projection::new(state.clone(), None);
    let agent_id = state.levels.agent_id;
    let delta = |text| {
        AppEventKind::Agent(AgentEventEnvelope {
            agent_id,
            turn_id,
            elapsed_ms: 0,
            at: 0,
            event: AgentEvent::Stream(StreamEvent::TextDelta { text }),
        })
    };
    projection.event(&delta("当前阅读的 **Markdown** 段落。\n\n".repeat(256)));
    ui.session(|s, _, cx| {
        s.update(projection.snapshot(), cx);
        s.list.scroll_to(ListOffset {
            item_ix: s.list.item_count() - 10,
            offset_in_item: px(-crate::ui::HEADER),
        });
    });
    let anchor = visible_slice(&mut ui);
    assert_eq!(anchor.0, state.history.len());
    Arc::make_mut(&mut state.history)[1] = entry(Message::assistant_text(original));
    state.deferred_history = Arc::default();
    projection.reconcile(&state);
    projection.event(&delta("另一段追加内容。\n\n".repeat(32)));
    ui.session(|s, _, cx| {
        let frame = projection.snapshot();
        assert!(s.frame.history.same_generation(&frame.history));
        assert!(frame.history.deferred.is_empty());
        s.update(frame, cx);
    });
    assert_still_reading(&mut ui, anchor);
}

fn pixels(ui: &mut Ui, list: &ListState, amount: f32) {
    ui.cx.simulate_event(ScrollEvent {
        position: list.viewport_bounds().center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(amount))),
        ..Default::default()
    });
    ui.advance_frame(16);
}

fn assert_tail(ui: &mut Ui, list: &ListState) {
    ui.advance_frame(16);
    assert!(list.is_following_tail());
    let last = list.bounds_for_item(list.item_count() - 1).unwrap();
    let composer = ui.cx.debug_bounds("composer").unwrap();
    assert!(last.bottom() > list.viewport_bounds().top() + px(crate::ui::HEADER));
    assert!(last.bottom() <= composer.top(), "{last:?} vs {composer:?}");
}

#[gpui::test]
fn precise_scroll_and_composer_growth_respect_reader_and_tail(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(gpui::size(px(1440.), px(900.)));
    let list = ui.session(|s, _, cx| {
        let mut frame = s.frame.clone();
        frame.levels.phase = AppPhase::Running {
            turn_id: TurnId::next(),
        };
        frame.live = vec![Arc::new(crate::model::Block::new(
            crate::model::BlockKind::Assistant,
            "上滚阅读中的内容。\n\n".repeat(500),
        ))];
        s.update(frame, cx);
        s.list.clone()
    });
    assert_tail(&mut ui, &list);
    pixels(&mut ui, &list, 320.);
    let anchor = visible_slice(&mut ui);
    let initial = ui.cx.debug_bounds("composer").unwrap();
    ui.session(|s, _, cx| {
        s.composer
            .draft
            .update(cx, |field, cx| field.set("一行草稿\n".repeat(4), cx));
    });
    ui.advance_frame(160);
    assert!(ui.cx.debug_bounds("composer").unwrap().top() < initial.top());
    assert_still_reading(&mut ui, anchor);
    let suffix = format!("{}。\n\n", "新段落".repeat(32)).repeat(16384);
    assert!(suffix.len() > 4 * 1024 * 1024);
    ui.session(|s, _, cx| {
        let mut frame = s.frame.clone();
        Arc::make_mut(&mut frame.live[0]).body.push_str(&suffix);
        s.update(frame, cx);
    });
    assert_still_reading(&mut ui, anchor);
    let latest = ui.cx.debug_bounds("jump-latest").unwrap();
    ui.cx.simulate_click(latest.center(), Default::default());
    assert_tail(&mut ui, &list);
    pixels(&mut ui, &list, 80.);
    assert!(!list.is_following_tail());
    pixels(&mut ui, &list, -160.);
    assert_tail(&mut ui, &list);
    ui.session(|s, _, cx| {
        let mut frame = s.frame.clone();
        Arc::make_mut(&mut frame.live[0])
            .body
            .push_str("最后一段。");
        s.update(frame, cx);
    });
    assert_tail(&mut ui, &list);
}
