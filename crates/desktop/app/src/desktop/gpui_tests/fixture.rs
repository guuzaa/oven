use super::*;

use crate::model::{Frame, Projection};
#[cfg(debug_assertions)]
use crate::runtime::preferences::{Appearance, General};
use crate::ui::input::Field;
#[cfg(debug_assertions)]
use gpui::MouseButton;
use gpui::{Bounds, Pixels, Point};
use oven_app::{AgentId, AgentMode, AppLevels, AppPhase, AppState};
use tokio::sync::mpsc::{self, UnboundedReceiver};

pub(in crate::desktop) const BUTTON_PNG: &[u8] =
    include_bytes!("../../../tests/scenarios/button.png");

pub(in crate::desktop) fn button_image() -> oven_llm::ImageRef {
    oven_app::images::from_bytes(BUTTON_PNG).unwrap()
}

pub(super) fn image(width: u32, height: u32, value: u8) -> oven_llm::ImageRef {
    oven_app::images::from_rgba(width, height, vec![value; (width * height * 4) as usize]).unwrap()
}

pub(super) fn a11y_tree(window: &mut VisualTestContext) -> serde_json::Value {
    window.update(|w, cx| {
        w.simulate_next_frame(cx);
        serde_json::from_str(&w.debug_a11y_tree_json().unwrap()).unwrap()
    })
}

#[cfg(debug_assertions)]
pub(super) fn a11y_labels(tree: &serde_json::Value) -> Vec<&str> {
    tree["nodes"]
        .as_object()
        .unwrap()
        .values()
        .filter_map(|node| node["aria"]["label"].as_str())
        .collect()
}

#[cfg(debug_assertions)]
pub(super) use crate::model::history_entry;

#[cfg(debug_assertions)]
pub(in crate::desktop) fn set_appearance(cx: &mut gpui::App, appearance: Appearance) {
    cx.set_global(General {
        appearance,
        ..Default::default()
    });
}

pub(super) fn deferred(
    id: oven_app::InputId,
    label: impl Into<String>,
    delivery: Option<oven_app::Delivery>,
) -> oven_app::QueuedInputView {
    oven_app::QueuedInputView {
        id,
        label: label.into(),
        deferred: true,
        delivery,
    }
}

pub(super) fn openai_model(id: &str, vision: bool) -> oven_app::ModelChoice {
    oven_app::ModelChoice {
        id: id.into(),
        provider: "openai".into(),
        supports_vision: Some(vision),
        effort_support: Default::default(),
    }
}

pub(super) fn summary(root: std::path::PathBuf, id: &str) -> oven_client::Summary {
    oven_client::Summary {
        root,
        id: id.into(),
        title: None,
        active: true,
        persisted: true,
        waiting: false,
        end: None,
        message_count: 0,
    }
}

pub(super) fn saved(
    title: impl Into<String>,
    modified: std::time::SystemTime,
) -> runtime::SavedSession {
    runtime::SavedSession {
        title: title.into(),
        custom_title: None,
        modified,
    }
}

#[cfg(debug_assertions)]
#[track_caller]
pub(super) fn assert_chat(rx: &mut UnboundedReceiver<Command>, expected: &str) {
    let Ok(Command::Submit {
        input: oven_app::Input::Chat(text),
    }) = rx.try_recv()
    else {
        panic!("expected a chat message");
    };
    assert_eq!(text, expected);
}

#[track_caller]
pub(super) fn assert_slash(
    rx: &mut UnboundedReceiver<Command>,
    expected_name: &str,
    expected_args: &str,
) {
    let Ok(Command::Submit {
        input: oven_app::Input::Slash { name, args },
    }) = rx.try_recv()
    else {
        panic!("expected /{expected_name} {expected_args}");
    };
    assert_eq!(
        (name.as_str(), args.as_str()),
        (expected_name, expected_args)
    );
}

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

impl Desktop {
    pub(in crate::desktop) fn open_settings_section(
        &mut self,
        section: Section,
        cx: &mut Context<Self>,
    ) {
        self.show_settings(cx);
        self.show_section(section, cx);
    }
}

impl Session {
    pub(in crate::desktop) fn scroll_to(&self, item_ix: usize, offset_in_item: Pixels) {
        self.list.scroll_to(gpui::ListOffset {
            item_ix,
            offset_in_item,
        });
    }

    pub(in crate::desktop) fn set_draft(&self, text: impl Into<String>, cx: &mut gpui::App) {
        self.composer
            .draft
            .update(cx, |field, cx| field.set(text.into(), cx));
    }

    pub(in crate::desktop) fn draft<'a>(&self, cx: &'a gpui::App) -> &'a Field {
        self.composer.draft.read(cx)
    }
}

impl Frame {
    pub(in crate::desktop) fn mark_saved(&mut self, id: impl Into<String>) {
        self.levels.session.id = Some(id.into());
        self.levels.session.persisted = true;
    }

    pub(super) fn set_background_agent(&mut self, label: &str, status: oven_app::NodeStatus) {
        self.levels.subagents = Arc::new(vec![oven_app::NodeInfo {
            id: AgentId(42),
            dialog: Default::default(),
            name: "explore#1".into(),
            role: "explore".into(),
            label: label.into(),
            background: true,
            parent: self.levels.agent_id,
            status,
            usage: Default::default(),
            tool_calls: 0,
            steps: 0,
            started_at: 0,
            finished_at: None,
        }]);
    }

    pub(in crate::desktop) fn start_turn(&mut self) {
        self.levels.phase = AppPhase::Running {
            turn_id: TurnId::next(),
        };
    }
}

impl Block {
    pub(in crate::desktop) fn user(body: impl Into<String>) -> Arc<Self> {
        Arc::new(Self::new(BlockKind::User, body))
    }

    pub(in crate::desktop) fn assistant(body: impl Into<String>) -> Arc<Self> {
        Arc::new(Self::new(BlockKind::Assistant, body))
    }
}

impl Ui {
    pub fn new(cx: &mut TestAppContext) -> Self {
        let (view, mut cx) = desktop(cx);
        view.update(&mut cx, add_session);
        Self { view, cx }
    }

    pub fn with_size(cx: &mut TestAppContext, size: gpui::Size<Pixels>) -> Self {
        let ui = Self::new(cx);
        ui.cx.simulate_resize(size);
        ui
    }

    pub fn with_reduced_motion(cx: &mut TestAppContext, reduced: bool) -> Self {
        let mut ui = Self::new(cx);
        ui.step(|_, _, cx| cx.set_reduce_motion(reduced));
        ui
    }

    #[track_caller]
    pub fn bounds(&mut self, selector: &'static str) -> Bounds<Pixels> {
        self.cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"))
    }

    pub fn visible(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }

    #[track_caller]
    pub fn click(&mut self, selector: &'static str) {
        let target = self.bounds(selector).center();
        self.cx.simulate_click(target, Default::default());
    }

    pub fn scroll(&mut self, position: Point<Pixels>, delta: gpui::ScrollDelta) {
        self.cx.simulate_event(gpui::ScrollEvent {
            position,
            delta,
            ..Default::default()
        });
    }

    pub fn press_and_settle(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    pub fn update_frame(&mut self, edit: impl FnOnce(&mut Frame)) {
        self.session(|session, _, cx| {
            let mut frame = session.frame.clone();
            edit(&mut frame);
            session.update(frame, cx);
        });
    }

    pub fn edit_draft<R>(
        &mut self,
        edit: impl FnOnce(&mut Field, &mut Window, &mut Context<Field>) -> R,
    ) -> R {
        self.session(|s, w, cx| s.composer.draft.update(cx, |field, cx| edit(field, w, cx)))
    }

    pub fn capture_commands(
        &mut self,
        setup: impl FnOnce(&mut Session, &mut Window, &mut Context<Desktop>),
    ) -> UnboundedReceiver<Command> {
        let (tx, rx) = mpsc::unbounded_channel();
        self.session(|session, w, cx| {
            session.tx = tx;
            setup(session, w, cx);
        });
        rx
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

#[cfg(debug_assertions)]
impl Ui {
    pub fn advance_frame(&mut self, ms: u64) {
        self.cx
            .executor()
            .advance_clock(std::time::Duration::from_millis(ms));
        self.cx.update(|w, cx| w.simulate_next_frame(cx));
    }

    #[track_caller]
    pub fn assert_visible(&mut self, selectors: &[&'static str]) {
        for selector in selectors {
            assert!(self.visible(selector), "missing {selector}");
        }
    }

    #[track_caller]
    pub fn assert_hidden(&mut self, selectors: &[&'static str]) {
        for selector in selectors {
            assert!(!self.visible(selector), "unexpected {selector}");
        }
    }

    #[track_caller]
    pub fn click_and_wait(&mut self, selector: &'static str, ms: u64) {
        self.click(selector);
        self.advance_frame(ms);
    }

    pub fn hover_for(&mut self, position: Point<Pixels>, ms: u64) {
        self.hover(position);
        self.advance_frame(ms);
    }

    pub fn click_count(&mut self, position: Point<Pixels>, click_count: usize) {
        self.cx.simulate_event(gpui::MouseDownEvent {
            position,
            button: MouseButton::Left,
            click_count,
            ..Default::default()
        });
        self.cx
            .simulate_mouse_up(position, MouseButton::Left, Default::default());
    }

    pub fn hover(&mut self, position: Point<Pixels>) {
        self.cx
            .simulate_mouse_move(position, None, Default::default());
    }

    pub fn drag(&mut self, start: Point<Pixels>, end: Point<Pixels>) {
        let button = MouseButton::Left;
        self.cx
            .simulate_mouse_down(start, button, Default::default());
        self.cx.simulate_mouse_move(end, button, Default::default());
        self.cx.simulate_mouse_up(end, button, Default::default());
    }

    pub fn set_appearance(&mut self, appearance: Appearance) {
        self.cx.update(|_, cx| set_appearance(cx, appearance));
    }

    pub fn show_settings(&mut self, section: Section) {
        self.step(|d, _, cx| d.open_settings_section(section, cx));
    }
}
