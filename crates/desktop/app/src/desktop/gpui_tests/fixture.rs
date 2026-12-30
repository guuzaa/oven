use super::*;

use crate::model::Projection;
use oven_app::{AgentId, AgentMode, AppLevels, AppPhase, AppState};

pub(super) fn state() -> AppState {
    AppState {
        modes: Arc::new(vec![AgentMode::Agent, AgentMode::Ptc]),
        plugins: Default::default(),
        bundled_commands: Default::default(),
        plugin_review: None,
        plugin_notice: None,
        plugin_status: Default::default(),
        plugin_progress: Default::default(),
        revision: 0,
        pending_request: None,
        queued_inputs: Default::default(),
        levels: AppLevels {
            ptc_isolation: None,
            permissions: Default::default(),
            phase: AppPhase::Idle,
            agent_id: AgentId(1),
            subagents: Arc::default(),
            watches: Arc::default(),
            last_manual_watch: None,
            watch_available: true,
            mode: AgentMode::Agent,
            planning: false,
            ask_restricted: false,
            model: "openai/example".into(),
            reasoning_effort: None,
            provider: Default::default(),
            configured_providers: vec![],
            provider_settings: Default::default(),
            todos: Default::default(),
            last_turn_usage: Default::default(),
            context_breakdown: None,
            context_tokens: 0,
            context_window: None,
            session: Default::default(),
            models: vec![],
        },
        turn_changes: Default::default(),
        deferred_history: Default::default(),
        history: Arc::default(),
    }
}

pub(in crate::desktop) fn add_session(
    d: &mut Desktop,
    cx: &mut Context<Desktop>,
) -> LocalSessionId {
    let id = d.navigation.begin(None).unwrap();
    assert!(d.navigation.finish(id, None));
    let root = std::path::PathBuf::from("fixture");
    d.sidebar.merge_recent(vec![root.clone()]);
    let frame = Projection::new(state(), None).snapshot();
    let (tx, _) = tokio::sync::mpsc::unbounded_channel();
    let session = Session::new(id, root, None, frame, (tx, ready(())), None, cx);
    d.sessions.insert(id, session);
    d.active = Some(id);
    d.navigation.touch(id);
    d.refocus = true;
    cx.notify();
    id
}

pub(in crate::desktop) struct Ui {
    view: Entity<Desktop>,
    pub cx: VisualTestContext,
}
impl Ui {
    pub fn new(cx: &mut TestAppContext) -> Self {
        let (view, mut cx) = desktop(cx);
        view.update(&mut cx, add_session);
        Self { view, cx }
    }

    #[cfg(debug_assertions)]
    pub fn advance_frame(&mut self, ms: u64) {
        self.cx
            .executor()
            .advance_clock(std::time::Duration::from_millis(ms));
        self.cx.update(|w, cx| w.simulate_next_frame(cx));
    }

    pub fn session<R>(
        &mut self,
        f: impl FnOnce(&mut Session, &mut Window, &mut Context<Desktop>) -> R,
    ) -> R {
        self.step(|d, w, cx| {
            let session = d.sessions.get_mut(&d.active.unwrap()).unwrap();
            f(session, w, cx)
        })
    }

    pub fn step<R>(
        &mut self,
        f: impl FnOnce(&mut Desktop, &mut Window, &mut Context<Desktop>) -> R,
    ) -> R {
        self.cx.update(|w, cx| w.simulate_next_frame(cx));
        self.cx.update(|w, cx| {
            self.view.update(cx, |d, cx| {
                let value = f(d, w, cx);
                cx.notify();
                value
            })
        })
    }
}
