use super::{active, bounds, observe, toolbar};
use crate::{
    desktop::{Item, gpui_tests::fixture::Ui, sample_history},
    model::{Row, RowKind},
};
use gpui::{FollowMode, TestAppContext, px};
use oven_app::{AppPhase, TurnId};
use std::sync::Arc;

fn append(ui: &mut Ui, chunk: &str) {
    ui.chat(|chat, _, cx| {
        let mut frame = chat.frame.clone();
        Arc::make_mut(&mut frame.live[0]).body.push_str(chunk);
        chat.update(frame, cx);
    });
}

#[gpui::test]
fn history_stays_at_same_pixel(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.chat(|chat, _, cx| sample_history::populate(chat, cx));
    let (recording, baseline) = observe(&mut ui);
    let row = ui.chat(|chat, _, _| Arc::downgrade(&chat.frame.history.rows[400]));
    let initial = recording.take("initial reading position");
    let (anchor, top) = initial.last().unwrap().anchor.as_ref().unwrap();
    assert!(anchor.ptr_eq(&row));
    for chunk in [
        "\n\n# 新章节",
        &"\n\n继续输出 **测试**".repeat(500),
        "\n\n完成",
    ] {
        append(&mut ui, chunk);
        let samples = recording.take("reading while streaming");
        for sample in &samples {
            assert!(!sample.following && sample.matches(baseline), "{samples:?}");
            let (anchor, y) = sample.anchor.as_ref().expect("visible reading anchor");
            assert!(
                anchor.ptr_eq(&row) && (*y - *top).abs() <= px(1.),
                "expected message 400 at y={top:?}, {samples:?}"
            );
        }
    }
}

#[gpui::test]
fn streaming_markdown_follows_tail(cx: &mut TestAppContext) {
    let mut ui = active(cx);
    ui.chat(|chat, _, cx| {
        let mut frame = chat.frame.clone();
        frame.levels.phase = AppPhase::Running {
            turn_id: TurnId::next(),
        };
        frame
            .live
            .push(Arc::new(Row::new(RowKind::Assistant, "Answer")));
        chat.update(frame, cx);
        chat.list.set_follow_mode(FollowMode::Tail);
    });
    let (recording, baseline) = observe(&mut ui);
    for chunk in [
        "\n\n```rust\n",
        &"let a = 1;\n".repeat(60),
        "```\n\n**Done**",
    ] {
        append(&mut ui, chunk);
        toolbar(&mut ui.cx, "cancel");
        let samples = recording.take("append markdown");
        assert!(
            samples
                .iter()
                .all(|s| s.following && !s.empty && s.matches(baseline)),
            "{samples:?}"
        );
        ui.chat(|chat, _, _| {
            let list = &chat.list;
            let last = list.bounds_for_item(list.item_count() - 1).unwrap();
            let viewport = list.viewport_bounds();
            assert!(
                last.bottom() <= viewport.bottom() + px(1.) && last.bottom() > viewport.top(),
                "{last:?}, {viewport:?}"
            );
        });
    }
}

#[gpui::test]
fn thought_tool_and_answer(cx: &mut TestAppContext) {
    let mut ui = active(cx);
    let (recording, baseline) = observe(&mut ui);
    let turn_id = TurnId::next();
    for (kind, body) in [
        (RowKind::Thinking(None), "检查项目"),
        (RowKind::Tool("Read README.md".into()), "Oven"),
        (RowKind::Assistant, "## 结果\n\n读取完成"),
    ] {
        let thinking = matches!(kind, RowKind::Thinking(_));
        ui.chat(|chat, _, cx| {
            let mut frame = chat.frame.clone();
            frame.levels.phase = AppPhase::Running { turn_id };
            if let Some(previous) = frame.live.last_mut() {
                Arc::make_mut(previous).running = false;
            }
            let mut row = Row::new(kind, body);
            row.running = true;
            frame.live.push(Arc::new(row));
            chat.update(frame, cx);
        });
        ui.chat(|chat, _, _| {
            let count = if chat.frame.live.len() == 3 { 2 } else { 1 };
            assert_eq!(chat.list.item_count(), count + 1);
            assert!(chat.list.bounds_for_item(count).unwrap().size.height > px(0.));
        });
        toolbar(&mut ui.cx, "cancel");
        assert!(ui.cx.debug_bounds("send").is_none());
        if thinking {
            bounds(&mut ui.cx, "thought-icon");
        } else {
            assert!(ui.cx.debug_bounds("thought-icon").is_none());
            bounds(&mut ui.cx, "process-toggle");
            assert!(ui.cx.debug_bounds("activity-toggle").is_none());
        }
        recording.stable(body, baseline);
    }
    ui.chat(|chat, _, cx| {
        let mut frame = chat.frame.clone();
        frame.levels.phase = AppPhase::Idle;
        Arc::make_mut(frame.live.last_mut().unwrap()).running = false;
        Arc::make_mut(&mut frame.history)
            .rows
            .append(&mut frame.live);
        chat.update(frame, cx);
    });
    ui.chat(|chat, _, _| {
        assert_eq!(chat.list.item_count(), 3);
        assert!(matches!(
            chat.activity.item(1),
            Item::Summary {
                thoughts: 1,
                tools: 1,
                open: false,
                ..
            }
        ));
        assert!(chat.list.bounds_for_item(2).is_some());
    });
    toolbar(&mut ui.cx, "send");
    assert!(ui.cx.debug_bounds("cancel").is_none());
    recording.stable("fold completed activity", baseline);
}
