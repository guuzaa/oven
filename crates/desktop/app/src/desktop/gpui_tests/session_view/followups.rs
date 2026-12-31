use super::{AppPhase, Arc, Block, TestAppContext, Ui, fixture, px};
use crate::{
    runtime::preferences::{Appearance, General},
    ui,
};
use gpui::{EntityInputHandler, ListState, ScrollDelta, point, size};
use oven_app::{Command, InputId};
use tokio::sync::mpsc;

fn stream(ui: &mut Ui) -> ListState {
    ui.session(|s, _, cx| {
        let mut f = s.frame.clone();
        f.start_turn();
        f.levels.provider.has_api_key = true;
        f.live = vec![Block::assistant("正在检查代码。\n\n".repeat(128))];
        s.update(f, cx);
        s.list.clone()
    })
}

fn queue(ui: &mut Ui, count: usize, text: &str) {
    ui.update_frame(|f| {
        f.queued_inputs = Arc::new(
            (0..count)
                .map(|i| {
                    fixture::deferred(
                        InputId::next(),
                        format!("{i} {text}"),
                        Some(oven_app::Delivery::NextTurn),
                    )
                })
                .collect(),
        );
    });
}

fn append(ui: &mut Ui) {
    ui.update_frame(|f| {
        Arc::make_mut(&mut f.live[0])
            .body
            .push_str(&"追加一段文字。\n\n".repeat(12));
    });
    ui.advance_frame(16);
}

fn assert_following_answer(ui: &mut Ui, list: &ListState) {
    let first = ui.session(|s, _, _| s.activity.response_len());
    let end = list.bounds_for_item(first - 1).unwrap().bottom();
    let start = list.bounds_for_item(first).unwrap().top();
    let bottom = ui.bounds("composer").top() - px(crate::desktop::view::TRANSCRIPT_GAP);
    let height = bottom - list.viewport_bounds().top() - px(ui::HEADER);
    assert_eq!(end, start);
    assert!(
        (bottom - end - height * 0.30).abs() <= px(2.),
        "{end:?}, {bottom:?}, {height:?}"
    );
    assert!(ui.visible("jump-latest"));
    ui.session(|s, _, _| assert!(s.reading.glass.hidden_waiting.get() > 0));
}

#[gpui::test]
fn waiting_bubbles_share_the_list_and_follow_the_answer_at_both_window_sizes(
    cx: &mut TestAppContext,
) {
    for appearance in [Appearance::Light, Appearance::Dark] {
        for window in [crate::minimum_size(), size(px(1080.), px(760.))] {
            let mut ui = Ui::new(cx);
            ui.step(|_, _, cx| cx.global_mut::<General>().appearance = appearance);
            ui.cx.simulate_resize(window);
            let list = stream(&mut ui);
            let composer = ui.bounds("composer");
            queue(&mut ui, 1, "再加个测试");
            append(&mut ui);
            assert!(list.is_following_tail());
            assert!(!ui.visible("jump-latest"));
            assert!(ui.bounds("waiting-message-0").bottom() <= composer.top());
            queue(&mut ui, 15, "补充说明");
            append(&mut ui);
            assert_eq!(ui.cx.debug_bounds("composer"), Some(composer));
            assert_following_answer(&mut ui, &list);
            append(&mut ui);
            assert_following_answer(&mut ui, &list);
            ui.click_and_wait("jump-latest", 16);
            assert!(list.is_following_tail());
            assert!(ui.bounds("waiting-message-14").bottom() <= composer.top());
            append(&mut ui);
            assert!(ui.visible("waiting-message-14"));
            assert!(!ui.visible("jump-latest"));
        }
    }
}

#[gpui::test]
fn scrolling_waiting_messages_uses_the_history_threshold_while_output_grows(
    cx: &mut TestAppContext,
) {
    for window in [crate::minimum_size(), size(px(1080.), px(760.))] {
        let mut ui = Ui::with_size(cx, window);
        let list = stream(&mut ui);
        queue(&mut ui, 15, "下一轮");
        let end = || {
            list.bounds_for_item(list.item_count() - 1)
                .unwrap()
                .bottom()
        };
        let tail = end();
        for (delta, distance, visible) in [
            (120., 120., false),
            (1., 121., true),
            (-72., 49., true),
            (-1., 48., false),
            (-48., 0., false),
        ] {
            ui.scroll(
                list.viewport_bounds().center(),
                ScrollDelta::Pixels(point(px(0.), px(delta))),
            );
            ui.advance_frame(16);
            append(&mut ui);
            assert_eq!(end() - tail, px(distance));
            assert_eq!(ui.visible("jump-latest"), visible);
            ui.session(|s, _, _| assert_eq!(s.reading.glass.hidden_waiting.get(), 0));
        }
        assert!(list.is_following_tail());
    }
}

#[gpui::test]
fn a_single_tall_bubble_yields_to_the_answer_until_the_reader_scrolls(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let list = stream(&mut ui);
    queue(&mut ui, 1, &"比较长的一条消息\n".repeat(48));
    assert!(list.is_following_tail());
    append(&mut ui);
    assert_following_answer(&mut ui, &list);
    ui.scroll(
        list.viewport_bounds().center(),
        ScrollDelta::Pixels(point(px(0.), px(240.))),
    );
    ui.advance_frame(16);
    let top = list.logical_scroll_top();
    append(&mut ui);
    assert_eq!(list.logical_scroll_top(), top);
    queue(&mut ui, 0, "");
    assert_eq!(list.logical_scroll_top(), top);
}

#[gpui::test]
fn expanded_waiting_message_keeps_its_page_when_the_answer_adds_another_block(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::new(cx);
    stream(&mut ui);
    queue(&mut ui, 1, &"长段落\n".repeat(1600));
    ui.click("user-toggle-1");
    assert!(ui.visible("user-next-1"));
    ui.update_frame(|f| {
        f.live.push(Block::assistant("接下来"));
    });
    assert!(ui.visible("user-next-2"));
    assert!(!ui.visible("user-next-1"));
    ui.update_frame(|f| {
        f.levels.phase = AppPhase::Idle;
        Arc::make_mut(&mut f.history).blocks.append(&mut f.live);
    });
    assert!(ui.visible("user-next-2"));
}

#[gpui::test]
fn completing_the_answer_resumes_tail_following(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let list = stream(&mut ui);
    queue(&mut ui, 12, "下一轮");
    append(&mut ui);
    assert_following_answer(&mut ui, &list);
    ui.update_frame(|f| {
        f.levels.phase = AppPhase::Idle;
        Arc::make_mut(&mut f.history).blocks.append(&mut f.live);
    });
    ui.advance_frame(16);
    assert!(list.is_following_tail());
    assert!(ui.visible("waiting-message-11"));
    assert!(!ui.visible("jump-latest"));
}

#[gpui::test]
fn rapid_output_leaves_time_to_see_each_send_and_manual_scroll_cancels_the_return(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::new(cx);
    let list = stream(&mut ui);
    queue(&mut ui, 15, "补充说明");
    append(&mut ui);
    assert_following_answer(&mut ui, &list);
    let (tx, _commands) = mpsc::unbounded_channel();
    ui.session(|s, _, _| s.tx = tx);
    for (i, selector) in [
        "waiting-message-15",
        "waiting-message-16",
        "waiting-message-17",
    ]
    .into_iter()
    .enumerate()
    {
        ui.session(|s, _, cx| {
            s.set_draft(format!("新的消息 {i}"), cx);
            s.send(cx);
        });
        append(&mut ui);
        ui.advance_frame(280);
        assert!(list.is_following_tail());
        assert!(ui.visible(selector));
        if i == 1 {
            ui.advance_frame(250);
            assert_following_answer(&mut ui, &list);
        }
    }
    ui.scroll(
        list.viewport_bounds().center(),
        ScrollDelta::Pixels(point(px(0.), px(180.))),
    );
    ui.advance_frame(16);
    let reading = list.logical_scroll_top();
    assert!(reading.item_ix >= ui.session(|s, _, _| s.activity.response_len()));
    ui.advance_frame(700);
    append(&mut ui);
    let first = ui.session(|s, _, _| s.activity.response_len());
    assert_eq!(
        reading.offset_in_item,
        list.logical_scroll_top().offset_in_item
    );
    assert!(list.logical_scroll_top().item_ix >= first);
}

#[gpui::test]
fn typing_at_the_end_of_a_long_chat_keeps_the_whole_reply_selectable(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let mut answer = "连续长段落 👩‍💻 混合文字。".repeat(400);
    ui.step(|d, _, cx| {
        cx.set_reduce_motion(false);
        d.observe_composer(d.active.unwrap(), cx);
    });
    ui.session(|s, _, cx| {
        crate::desktop::sample_history::populate(s, cx);
        let mut f = s.frame.clone();
        let b = Arc::make_mut(&mut f.live[0]);
        b.running = true;
        b.body = answer.clone();
        s.update(f, cx);
        s.list.set_follow_mode(gpui::FollowMode::Tail);
    });
    for (marked, n) in [("n", 1), ("ni", 25), ("你", 49)] {
        let extra = (n..n + 24)
            .map(|i| format!("\n{i}. **检查第 {i} 项**"))
            .collect::<String>();
        answer.push_str(&extra.replace("**", "").replace(". ", ".  "));
        ui.session(|s, w, cx| {
            let mut f = s.frame.clone();
            Arc::make_mut(&mut f.live[0]).body.push_str(&extra);
            s.update(f, cx);
            s.composer.draft.update(cx, |field, cx| {
                if marked == "你" {
                    field.replace_text_in_range(None, marked, w, cx);
                } else {
                    field.replace_and_mark_text_in_range(None, marked, None, w, cx);
                }
            });
        });
        ui.advance_frame(16);
        ui.session(|s, _, cx| {
            assert_eq!(s.draft(cx).text, marked);
            assert!(s.list.is_following_tail());
        });
    }
    ui.session(|s, _, _| {
        assert!(s.activity.response_len() > 1008);
        s.scroll_to(1000, px(0.));
    });
    ui.advance_frame(16);
    let point = ui.session(|s, _, _| s.list.viewport_bounds().center());
    ui.cx.simulate_click(point, Default::default());
    ui.cx.simulate_keystrokes("secondary-a secondary-c");
    crate::ui::assert_clipboard(&ui.cx, &answer);
}

#[gpui::test]
fn streaming_long_code_preserves_composition_queue_actions_and_full_selection(
    cx: &mut TestAppContext,
) {
    for (appearance, window) in [
        (Appearance::Light, crate::minimum_size()),
        (Appearance::Dark, size(px(1080.), px(760.))),
    ] {
        let mut ui = Ui::new(cx);
        let (tx, mut commands) = mpsc::unbounded_channel();
        ui.step(|d, _, cx| {
            cx.set_reduce_motion(false);
            cx.global_mut::<General>().appearance = appearance;
            let id = d.active.unwrap();
            d.sessions.get_mut(&id).unwrap().tx = tx;
            d.observe_composer(id, cx);
        });
        ui.cx.simulate_resize(window);
        let list = stream(&mut ui);
        let mut code = format!("let msg = \"{}\";\n\n", "换行 🦀 ".repeat(28)).repeat(64);
        let turn_id = ui.session(|s, _, cx| {
            let mut frame = s.frame.clone();
            let row = Arc::make_mut(&mut frame.live[0]);
            row.running = true;
            row.body = format!("```rust\n{code}");
            s.update(frame, cx);
            s.frame.levels.phase.turn_id().unwrap()
        });
        queue(&mut ui, 1, "换个方向");
        let stop = ui.bounds("cancel");
        let id = ui.session(|s, w, cx| {
            s.composer.draft.update(cx, |f, cx| {
                f.replace_and_mark_text_in_range(None, "ni", None, w, cx)
            });
            s.frame.queued_inputs[0].id
        });
        ui.advance_frame(16);
        assert!(!ui.visible("cancel"));
        assert_eq!(ui.bounds("send"), stop);
        ui.session(|s, _, cx| assert!(!s.can_submit_message(cx)));
        ui.cx.simulate_event(super::key("enter"));
        assert!(commands.try_recv().is_err());
        for delta in ["let next = ", "\"新", "内容\";"] {
            code.push_str(delta);
            ui.update_frame(|frame| {
                Arc::make_mut(&mut frame.live[0]).body.push_str(delta);
            });
            ui.advance_frame(16);
        }
        ui.session(|s, w, cx| {
            s.composer
                .draft
                .update(cx, |f, cx| f.replace_text_in_range(None, "你", w, cx));
        });
        ui.cx.simulate_input("好");
        assert_eq!(ui.bounds("send"), stop);
        ui.click("deliver-now-0");
        assert_eq!(
            commands.try_recv().unwrap(),
            Command::DeliverNow { id, turn_id }
        );
        ui.session(|s, _, cx| {
            assert_eq!(s.draft(cx).text, "你好");
            s.scroll_transcript_by(px(410.));
        });
        ui.advance_frame(16);
        ui.cx
            .simulate_click(list.viewport_bounds().center(), Default::default());
        ui.cx.simulate_keystrokes("secondary-a secondary-c");
        crate::ui::assert_clipboard(&ui.cx, &code);
    }
}
