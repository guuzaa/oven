use super::{Arc, Command, TestAppContext, TurnId, Ui};
use oven_app::{AgentId, Input, InputId, NodeInfo, NodeStatus, QueuedInputView};
use tokio::sync::mpsc;

fn click(ui: &mut Ui, selector: &'static str) {
    let pos = ui
        .cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"))
        .center();
    ui.cx.simulate_click(pos, Default::default());
}

fn grants(cx: &mut TestAppContext) -> (Ui, mpsc::UnboundedReceiver<Command>) {
    let mut ui = Ui::new(cx);
    let (sender, commands) = mpsc::unbounded_channel();
    ui.session(|s, _, _| {
        s.tx = sender;
        s.frame.levels.permissions.host_exception_allowed = true;
    });
    click(&mut ui, "mode");
    click(&mut ui, "permission-grants");
    assert!(ui.cx.debug_bounds("permission-host").is_some());
    (ui, commands)
}

#[gpui::test]
fn open_grants_rechecks_queued_child_and_controller_changes(cx: &mut TestAppContext) {
    let (mut ui, mut commands) = grants(cx);
    for status in [
        NodeStatus::Pending,
        NodeStatus::Running {
            turn_id: TurnId::next(),
        },
    ] {
        ui.session(|s, _, cx| {
            let mut frame = s.frame.clone();
            frame.levels.subagents = Arc::new(vec![NodeInfo {
                id: AgentId(42),
                dialog: Default::default(),
                name: "explore#1".into(),
                role: "explore".into(),
                label: "background".into(),
                background: true,
                parent: frame.levels.agent_id,
                status,
                usage: Default::default(),
                tool_calls: 0,
                steps: 0,
                started_at: 0,
                finished_at: None,
            }]);
            s.update(frame, cx);
        });
        click(&mut ui, "permission-host");
        assert!(commands.try_recv().is_err());
    }
    ui.session(|s, _, cx| {
        let mut frame = s.frame.clone();
        frame.levels.subagents = Default::default();
        frame.queued_inputs = Arc::new(vec![QueuedInputView {
            id: InputId::next(),
            label: "pending".into(),
            deferred: true,
        }]);
        s.update(frame, cx);
    });
    click(&mut ui, "permission-host");
    assert!(commands.try_recv().is_err());
    ui.session(|s, _, cx| {
        let mut frame = s.frame.clone();
        frame.queued_inputs = Default::default();
        frame.levels.session.read_only = true;
        frame.levels.permissions.controller_epoch += 1;
        frame.levels.permissions.sandbox_probed = true;
        s.update(frame, cx);
    });
    assert!(ui.cx.debug_bounds("permission-host").is_none());
    assert!(ui.cx.debug_bounds("sandbox-details").is_none());
    assert!(commands.try_recv().is_err());
}

#[gpui::test]
fn open_grants_never_arms_host_review_in_plan_or_ask(cx: &mut TestAppContext) {
    let (mut ui, mut commands) = grants(cx);
    for planning in [true, false] {
        ui.session(|s, _, cx| {
            let mut frame = s.frame.clone();
            frame.levels.planning = planning;
            frame.levels.ask_restricted = !planning;
            s.update(frame, cx);
        });
        click(&mut ui, "permission-host");
        assert!(commands.try_recv().is_err(), "plan={planning}");
    }
    ui.session(|s, _, cx| {
        let mut frame = s.frame.clone();
        frame.levels.ask_restricted = false;
        s.update(frame, cx);
    });
    click(&mut ui, "permission-host");
    assert!(matches!(commands.try_recv(), Ok(Command::Submit{
        input: Input::Slash { name, args },
    }) if name=="permissions" && args=="host-once"));
    assert!(commands.try_recv().is_err());
}
