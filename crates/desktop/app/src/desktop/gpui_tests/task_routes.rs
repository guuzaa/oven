use super::{AppPhase, Arc, TestAppContext, TurnId, Ui, fixture};
use crate::model::Projection;
use oven_app::{
    AgentEvent, AgentEventEnvelope, AgentId, AppEventKind, HistoryEntry, NodeInfo, NodeStatus,
    ToolCallId, ToolEvent, ToolResult, ToolView,
};
use oven_llm::{ContentBlock, Message, ToolUse};
use tokio::sync::mpsc;

fn node(parent: AgentId, id: u64, call: ToolCallId) -> NodeInfo {
    let mut node = NodeInfo {
        id: AgentId(id),
        parent,
        role: "explore".into(),
        name: "explore#1".into(),
        label: "same question".into(),
        dialog: Default::default(),
        status: NodeStatus::Completed,
        background: false,
        usage: Default::default(),
        tool_calls: 0,
        steps: 1,
        started_at: 1,
        finished_at: Some(2),
    };
    Arc::make_mut(&mut node.dialog).spawn_call = Some(call);
    node
}

const FIRST: &str = "task-open-agent-81";
const SECOND: &str = "task-open-agent-82";

fn click_agent(ui: &mut Ui, selector: &'static str, id: u64) {
    let target = ui.cx.debug_bounds(selector).unwrap();
    ui.cx.simulate_click(target.center(), Default::default());
    ui.session(|s, _, _| assert_eq!(s.selected_child().map(|n| n.id), Some(AgentId(id))));
}

#[gpui::test]
fn task_links_follow_the_call_across_reverse_completion_commit_and_session_switch(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::new(cx);
    ui.cx
        .simulate_resize(gpui::size(gpui::px(1440.), gpui::px(820.)));
    let mut state = fixture::state();
    let parent = state.levels.agent_id;
    let turn_id = TurnId::next();
    let a = ToolCallId::next();
    let b = ToolCallId::next();
    state.levels.phase = AppPhase::Running { turn_id };
    state.levels.subagents = Arc::new(vec![node(parent, 82, b), node(parent, 81, a)]);
    let mut projection = Projection::new(state.clone(), None);
    let mut send = |tool| {
        projection.event(&AppEventKind::Agent(AgentEventEnvelope {
            agent_id: parent,
            turn_id,
            at: 1,
            elapsed_ms: 0,
            event: AgentEvent::Tool(tool),
        }))
    };
    for call_id in [a, b] {
        send(ToolEvent::Started {
            name: "task".into(),
            call_id,
            view: ToolView::named("same question"),
        });
    }
    for call_id in [b, a] {
        send(ToolEvent::Finished {
            name: "task".into(),
            call_id,
            detail: None,
            duration_ms: 1,
            result: ToolResult::Success {
                output: "same answer".into(),
            },
        });
    }
    let (tx, mut commands) = mpsc::unbounded_channel();
    let owner = ui.step(|d, _, cx| {
        let s = d.active_session_mut().unwrap();
        s.tx = tx;
        s.update(projection.snapshot(), cx);
        d.active.unwrap()
    });
    let first = ui.cx.debug_bounds(FIRST).unwrap();
    let second = ui.cx.debug_bounds(SECOND).unwrap();
    assert!(first.top() < second.top());
    click_agent(&mut ui, SECOND, 82);

    let tool = |id, name| {
        ContentBlock::ToolUse(ToolUse::new(
            id,
            name,
            serde_json::json!({"description":"same question"}),
        ))
    };
    state.history = [
        Message::user_text("delegate"),
        Message::assistant(vec![
            tool("a", "task"),
            tool("plain", "file_read"),
            tool("b", "task"),
        ]),
        Message::tool_result("a", "same answer", false),
        Message::tool_result("plain", "explore#1", false),
        Message::tool_result("b", "same answer", false),
        Message::assistant_text("done"),
    ]
    .into_iter()
    .map(|message| HistoryEntry {
        message: Arc::new(message),
        timestamp: 1,
        model: None,
        thinking_ms: None,
    })
    .collect();
    state.levels.phase = AppPhase::Idle;
    let nodes = Arc::make_mut(&mut state.levels.subagents);
    Arc::make_mut(&mut nodes[0].dialog).spawn_position = Some((1, 2));
    Arc::make_mut(&mut nodes[1].dialog).spawn_position = Some((1, 0));
    projection.reconcile(&state);
    ui.step(|d, _, cx| {
        fixture::add_session(d, cx);
        d.sessions
            .get_mut(&owner)
            .unwrap()
            .update(projection.snapshot(), cx);
        d.activate(owner, cx);
    });
    click_agent(&mut ui, FIRST, 81);
    click_agent(&mut ui, SECOND, 82);
    assert!(commands.try_recv().is_err());

    let nodes = Arc::make_mut(&mut state.levels.subagents);
    nodes.remove(0);
    nodes[0].dialog = Default::default();
    projection.reconcile(&state);
    ui.session(|s, _, cx| s.update(projection.snapshot(), cx));
    assert!(ui.cx.debug_bounds(SECOND).is_none());
    assert!(ui.cx.debug_bounds(FIRST).is_none());
}
