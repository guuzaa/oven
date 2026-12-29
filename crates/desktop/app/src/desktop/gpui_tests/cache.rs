use super::{AppPhase, Arc, Context, Desktop, TestAppContext, TurnId, Ui, fixture, questions};
use oven_app::{AgentId, NodeInfo, NodeStatus};
use tokio::sync::{mpsc, watch};

#[gpui::test]
fn live_cache_evicts_only_settled_chats_and_keeps_approvals_local(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (tx, commands) = mpsc::unbounded_channel();
    let (worker_visible, _worker_watch) = watch::channel(true);
    let (approver_visible, _approver_watch) = watch::channel(true);
    let saved = |d: &mut Desktop, cx: &mut Context<Desktop>| {
        let previous = d.active;
        let id = fixture::add_session(d, cx);
        let session = d.sessions.get_mut(&id).unwrap();
        session.tx = tx.clone();
        session.frame.levels.session.id = Some(format!("saved-{id:?}"));
        session.frame.levels.session.persisted = true;
        // Undo the fixture's direct selection to exercise the real switch.
        d.active = previous;
        d.activate(id, cx);
        id
    };
    let (worker, approver) = ui.step(|d, _, cx| {
        let worker = d.active.unwrap();
        let session = d.sessions.get_mut(&worker).unwrap();
        session.tx = tx.clone();
        session.visible = Some(worker_visible);
        let mut frame = session.frame.clone();
        frame.levels.session.id = Some("worker".into());
        frame.levels.session.persisted = true;
        assert!(frame.levels.phase.is_idle());
        frame.levels.subagents = Arc::new(vec![NodeInfo {
            id: AgentId(42),
            dialog: Default::default(),
            name: "explore#1".into(),
            role: "explore".into(),
            label: "review".into(),
            background: true,
            parent: frame.levels.agent_id,
            status: NodeStatus::Running {
                turn_id: TurnId::next(),
            },
            usage: Default::default(),
            tool_calls: 0,
            steps: 0,
            started_at: 0,
            finished_at: None,
        }]);
        d.apply_frame(worker, frame, cx);
        let approver = saved(d, cx);
        d.sessions.get_mut(&approver).unwrap().visible = Some(approver_visible);
        (worker, approver)
    });
    let request = questions::request_approval(&mut ui, approver);
    ui.step(|d, _, cx| {
        let draft = saved(d, cx);
        d.sessions[&draft]
            .composer
            .draft
            .update(cx, |f, cx| f.set("private draft".into(), cx));
        let oldest_idle = saved(d, cx);
        for _ in 0..5 {
            saved(d, cx);
        }
        assert_eq!(d.sessions.len(), 5);
        assert!(!d.sessions.contains_key(&oldest_idle));
        for id in [worker, approver] {
            assert!(d.sessions.contains_key(&id), "evicted busy chat {id:?}");
            assert!(!d.sessions[&id].detached());
        }
        d.activate(approver, cx);
        assert_eq!(d.sessions[&approver].pending().unwrap().id, request);
        assert!(
            d.sessions[&approver]
                .composer
                .draft
                .read(cx)
                .text
                .is_empty()
        );
        d.activate(draft, cx);
        assert!(d.sessions[&draft].pending().is_none());
        assert_eq!(
            d.sessions[&draft].composer.draft.read(cx).text,
            "private draft"
        );
        assert!(commands.is_empty());

        let mut done = d.sessions[&worker].frame.clone();
        Arc::make_mut(&mut done.levels.subagents)[0].status = NodeStatus::Completed;
        d.apply_frame(worker, done, cx);
        let mut idle = d.sessions[&approver].frame.clone();
        idle.levels.phase = AppPhase::Idle;
        idle.pending = None;
        d.apply_frame(approver, idle, cx);
        for _ in 0..5 {
            saved(d, cx);
        }
        assert_eq!(d.sessions.len(), 5);
        assert!(!d.sessions.contains_key(&worker));
        assert!(!d.sessions.contains_key(&approver));
        assert_eq!(
            d.sessions[&draft].composer.draft.read(cx).text,
            "private draft"
        );
        assert!(commands.is_empty());
    });
}
