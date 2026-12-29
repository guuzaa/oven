use super::{Arc, Command, TestAppContext, TurnId, Ui, point, px};
use oven_app::{AgentId, Input, NodeInfo, NodeStatus};
use serde_json::json;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

fn agent(id: u64, status: NodeStatus) -> NodeInfo {
    let response = format!(
        "任务 {id}，检查 **中文** 与 `路径`。\n\n```rust\nlet value = {id};\n```\n\n|文件|状态|\n|---|---|\n|文档|完成|\n\n"
    );
    NodeInfo {
        id: AgentId(id),
        name: format!("explore#{id}"),
        role: "explore".into(),
        label: format!("执行任务 {id}"),
        parent: AgentId(1),
        background: true,
        finished_at: (!status.is_active()).then_some(1),
        dialog: serde_json::from_value(json!({
            "model":"example",
            "queued":0,
            "exchanges":[{
                "prompt":format!("检查任务 {id}"),
                "from_user":false,
                "answer":response.repeat(12),
                "status":{"kind":"completed"},
            }]
        }))
        .unwrap(),
        status,
        usage: Default::default(),
        tool_calls: 1,
        steps: 2,
        started_at: 0,
    }
}

fn conversations(cx: &mut TestAppContext) -> (Ui, UnboundedReceiver<Command>) {
    let mut ui = Ui::new(cx);
    let (tx, commands) = unbounded_channel();
    ui.cx.simulate_resize(gpui::size(px(1440.), px(860.)));
    ui.step(|d, _, cx| {
        cx.set_reduce_motion(true);
        let s = d.active_session_mut().unwrap();
        s.tx = tx;
        let mut frame = s.frame.clone();
        frame.levels.provider.has_api_key = true;
        frame.levels.session.id = Some("driver".into());
        frame.levels.session.persisted = true;
        frame.levels.subagents = Arc::new(vec![
            agent(44, NodeStatus::Completed),
            agent(
                43,
                NodeStatus::Failed {
                    error: "测试环境未启动".into(),
                },
            ),
            agent(
                42,
                NodeStatus::Running {
                    turn_id: TurnId::next(),
                },
            ),
        ]);
        s.update(frame, cx);
        let root = s.root.clone();
        d.sidebar.activate(&root);
    });
    ui.advance_frame(160);
    (ui, commands)
}

fn click(ui: &mut Ui, selector: &'static str) {
    let bounds = ui
        .cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    ui.cx.simulate_click(bounds.center(), Default::default());
    ui.advance_frame(160);
}

fn follow_up(id: AgentId, prompt: &str, interrupt: bool) -> Command {
    Command::FollowUpSubagent {
        id,
        prompt: prompt.into(),
        interrupt,
    }
}

#[gpui::test]
fn concurrent_failures_restore_the_right_agent_without_overwriting_new_input(
    cx: &mut TestAppContext,
) {
    let (mut ui, mut commands) = conversations(cx);
    click(&mut ui, "open-subagents");
    click(&mut ui, "child-draft");
    ui.cx.simulate_input("改查路径");
    click(&mut ui, "child-redirect");
    assert_eq!(
        commands.try_recv().unwrap(),
        follow_up(AgentId(42), "改查路径", true)
    );
    click(&mut ui, "subagent-row-43");
    click(&mut ui, "child-draft");
    ui.cx.simulate_input("同时追问");
    click(&mut ui, "child-send");
    assert_eq!(
        commands.try_recv().unwrap(),
        follow_up(AgentId(43), "同时追问", false)
    );
    click(&mut ui, "child-draft");
    ui.cx.simulate_input("第二个代理的草稿");
    for error in ["Redirect declined", "Follow-up declined"] {
        ui.session(|s, _, cx| {
            let mut frame = s.frame.clone();
            frame.commands_processed += 1;
            frame.error = Some(Arc::new(error.to_owned().into()));
            s.update(frame, cx);
        });
    }
    for (selector, id, prompt) in [
        ("subagent-row-42", AgentId(42), "改查路径"),
        ("subagent-row-43", AgentId(43), "第二个代理的草稿"),
    ] {
        click(&mut ui, selector);
        click(&mut ui, "child-send");
        assert_eq!(commands.try_recv().unwrap(), follow_up(id, prompt, false));
        ui.session(|s, _, cx| {
            let mut frame = s.frame.clone();
            frame.commands_processed += 1;
            frame.error = None;
            s.update(frame, cx);
        });
    }
    assert!(commands.is_empty());
}

#[gpui::test]
fn returning_to_an_agent_restores_its_scroll_and_draft_until_the_agent_expires(
    cx: &mut TestAppContext,
) {
    use gpui::{ScrollDelta, ScrollEvent};
    let (mut ui, commands) = conversations(cx);
    click(&mut ui, "open-subagents");
    if ui.cx.debug_bounds("subagent-row-44").is_none() {
        click(&mut ui, "toggle-completed-subagents");
    }
    let completed = ui.cx.debug_bounds("subagent-row-44").unwrap();
    for row in ["subagent-row-42", "subagent-row-43"] {
        assert!(ui.cx.debug_bounds(row).unwrap().bottom() <= completed.top());
    }
    click(&mut ui, "toggle-completed-subagents");
    assert!(ui.cx.debug_bounds("subagent-row-44").is_none());
    assert!(ui.cx.debug_bounds("subagent-row-43").is_some());
    click(&mut ui, "toggle-completed-subagents");

    let position =
        |ui: &mut Ui, id| ui.session(|s, _, _| s.dock.agents.views[&id].scroll.offset().y);
    let mut readings = Vec::new();
    for (id, row, draft, amount) in [
        (AgentId(42), "subagent-row-42", "检查执行中", 260.),
        (AgentId(44), "subagent-row-44", "检查已完成", 480.),
    ] {
        click(&mut ui, row);
        click(&mut ui, "child-draft");
        ui.cx.simulate_input(draft);
        let before = position(&mut ui, id);
        let viewport = ui.cx.debug_bounds("child-conversation").unwrap();
        ui.cx.simulate_event(ScrollEvent {
            position: viewport.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(amount))),
            ..Default::default()
        });
        ui.advance_frame(160);
        let offset = position(&mut ui, id);
        let max = ui.session(|s, _, _| s.dock.agents.views[&id].scroll.max_offset().y);
        assert!(
            offset > before,
            "{id:?} before={before:?} offset={offset:?} max={max:?} viewport={viewport:?}"
        );
        readings.push((id, row, draft, offset));
    }
    for (id, row, draft, offset) in readings {
        click(&mut ui, row);
        assert!((position(&mut ui, id) - offset).abs() <= px(2.));
        ui.session(|s, _, cx| {
            assert_eq!(s.selected_child().unwrap().id, id);
            assert_eq!(s.dock.agents.views[&id].draft.read(cx).text, draft);
            assert!(s.composer.draft.read(cx).text.is_empty());
        });
    }
    ui.session(|s, _, cx| {
        let mut frame = s.frame.clone();
        Arc::make_mut(&mut frame.levels.subagents).retain(|node| node.id == AgentId(42));
        s.update(frame, cx);
        assert!(!s.dock.agents.views.contains_key(&AgentId(44)));
        assert_eq!(
            s.dock.agents.views[&AgentId(42)].draft.read(cx).text,
            "检查执行中"
        );
        let mut frame = s.frame.clone();
        frame.levels.subagents = Default::default();
        s.update(frame, cx);
        assert!(s.selected_child().is_none());
        assert!(s.dock.agents.views.is_empty());
    });
    ui.advance_frame(160);
    assert!(ui.cx.debug_bounds("child-send").is_none());
    assert!(commands.is_empty());
}

#[gpui::test]
fn minimum_window_keeps_both_send_buttons_live_without_occluding_messages(cx: &mut TestAppContext) {
    let (mut ui, mut commands) = conversations(cx);
    ui.cx.simulate_resize(crate::minimum_size());
    ui.cx.simulate_input("主线消息");
    click(&mut ui, "open-subagents");
    let driver = ui.cx.debug_bounds("composer").unwrap();
    let dock = ui.cx.debug_bounds("workbench").unwrap();
    let messages = ui.cx.debug_bounds("child-conversation").unwrap();
    let field = ui.cx.debug_bounds("child-draft").unwrap();
    let main_send = ui.cx.debug_bounds("send").unwrap();
    let badge = ui.cx.debug_bounds("open-subagents").unwrap();
    assert!(
        driver.right() <= dock.left()
            && main_send.right() <= dock.left()
            && badge.right() <= dock.left(),
        "driver={driver:?} send={main_send:?} badge={badge:?} dock={dock:?}"
    );
    assert!(
        messages.bottom() <= field.top() && messages.size.height > px(0.),
        "messages={messages:?} field={field:?}"
    );
    click(&mut ui, "child-draft");
    ui.cx.simulate_input("子任务消息");
    click(&mut ui, "send");
    assert_eq!(
        commands.try_recv().unwrap(),
        Command::Submit {
            input: Input::Chat("主线消息".into())
        }
    );
    click(&mut ui, "child-send");
    assert_eq!(
        commands.try_recv().unwrap(),
        follow_up(AgentId(42), "子任务消息", false)
    );
    assert!(commands.is_empty());
}
