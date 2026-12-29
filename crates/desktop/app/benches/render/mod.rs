//! Native frame sampling for render_check.py. No interaction tests run here.
use super::{Desktop, Panel, Section, Session, sample_history};
use gpui::{Context, KeyDownEvent, Keystroke, Window, px};
use oven_app::AgentMode;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

pub(in crate::desktop) mod chat;
mod search;

#[derive(Default, Clone, Copy, Debug)]
enum Scene {
    #[default]
    Intro,
    Draft,
    Mode,
    ModeMenu,
    Reading,
    Session,
    Stream,
    Table,
    Settings,
    Restore,
    Notes,
    Search,
}

#[derive(Default)]
pub(crate) struct RenderCheck {
    scene: Scene,
    pub(super) validate_only: bool,
    update: Option<(Instant, Duration)>,
    stage: Option<&'static str>,
    ticks: usize,
    redraw_pending: bool,
    awaiting_chat: Option<&'static str>,
    mode_change: Option<(AgentMode, Instant)>,
    notes_open: Option<Instant>,
    startup: Option<Instant>,
    workspace: Option<Instant>,
}

impl RenderCheck {
    pub fn new(start: Instant) -> Self {
        chat::init(start);
        Self {
            startup: Some(start),
            workspace: Some(start),
            ..Self::default()
        }
    }

    // Allow the 140 ms transition to finish without forcing extra redraws.
    fn settling(&mut self) -> bool {
        if self.ticks < 2 {
            self.ticks += 1;
            return true;
        }
        self.stage = None;
        self.ticks = 0;
        false
    }

    pub(super) fn paint_probe(
        &mut self,
        session: Option<&super::Session>,
    ) -> Option<impl gpui::IntoElement + use<>> {
        use gpui::Styled;
        let chat = chat::snapshot(session);
        if let Some(expected) = self.awaiting_chat
            && session.is_some_and(|s| {
                s.saved_id() == Some(expected) && (s.chat.ready() || s.chat.unavailable())
            })
        {
            self.awaiting_chat = None;
        }
        let startup = self.startup.take();
        let workspace = session.and_then(|_| self.workspace.take());
        let notes_ready = session
            .filter(|c| !c.notes.busy && c.notes.error.is_none())
            .and_then(|_| self.notes_open.take());
        let mode = session.map(|c| c.frame.levels.mode);
        let mode_changed = self
            .mode_change
            .filter(|(target, _)| Some(*target) == mode)
            .map(|(_, sent)| sent);
        if mode_changed.is_some() {
            self.mode_change = None;
        }
        if workspace.is_some() {
            self.stage = Some("intro");
        }
        let stage = self.stage;
        let update = self.update.take();
        if chat.is_none()
            && stage.is_none()
            && startup.is_none()
            && workspace.is_none()
            && mode_changed.is_none()
            && notes_ready.is_none()
            || matches!(stage, Some("stream" | "table")) && update.is_none()
        {
            return None;
        }
        self.redraw_pending = false;
        let validate_only = self.validate_only;
        let start = Instant::now();
        Some(
            gpui::canvas(
                |_, _, _| Instant::now(),
                move |_, laid_out, _, _| {
                    if validate_only {
                        return;
                    }
                    let end = Instant::now();
                    if let Some(snapshot) = chat {
                        snapshot.paint(start, laid_out, end);
                        return;
                    }
                    let elapsed = end - start;
                    for (label, instant) in [
                        ("startup", startup),
                        ("project", workspace),
                        ("mode-change", mode_changed),
                        ("notes-open", notes_ready),
                    ] {
                        if let Some(begin) = instant {
                            eprintln!("render {label} {}", (end - begin).as_micros());
                        }
                    }
                    if let (Some(stage), Some((sent, processing))) = (stage, update) {
                        eprintln!("render {stage}-latency {}", (end - sent).as_micros());
                        eprintln!("render {stage}-work {}", (processing + elapsed).as_micros());
                    }
                    if let Some(stage) = stage {
                        eprintln!("render {stage} {}", elapsed.as_micros());
                        eprintln!(
                            "phases {stage} {} {}",
                            (laid_out - start).as_micros(),
                            (end - laid_out).as_micros()
                        );
                    }
                },
            )
            .absolute()
            .size_full(),
        )
    }

    fn sample_stream(&mut self, session: &mut Session, cx: &mut Context<Desktop>) -> bool {
        let (stage, chunk) = if matches!(self.scene, Scene::Table) {
            ("table", sample_history::TABLE_APPEND)
        } else {
            ("stream", "\n\n追加の段落 **流式更新** `let n = 2;`")
        };
        let start = Instant::now();
        if !self.sample(stage, cx) {
            return false;
        }
        let mut frame = session.frame.clone();
        Arc::make_mut(&mut frame.live[0]).body.push_str(chunk);
        session.update(frame, cx);
        self.update = Some((start, start.elapsed()));
        true
    }

    fn sample(&mut self, stage: &'static str, cx: &mut Context<Desktop>) -> bool {
        if self.ticks == 24 {
            self.stage = None;
            self.ticks = 0;
            return false;
        }
        self.stage = Some(stage);
        self.redraw_pending = true;
        self.ticks += 1;
        cx.notify();
        true
    }
}

fn key(name: &'static str) -> KeyDownEvent {
    KeyDownEvent {
        keystroke: Keystroke::parse(name).unwrap(),
        is_held: false,
        prefer_character_input: false,
    }
}

pub(super) fn failure_context(desktop: &Desktop) -> String {
    let Some(check) = &desktop.render_check else {
        return "missing benchmark probe".into();
    };
    let scene = format!(
        "scene={:?} tick={} redraw_pending={}",
        check.scene, check.ticks, check.redraw_pending
    );
    let Some(session) = desktop.active.and_then(|id| desktop.sessions.get(&id)) else {
        return format!("{scene} no active session");
    };
    let list = &session.list;
    let count = list.item_count();
    let last = count.checked_sub(1).and_then(|i| list.bounds_for_item(i));
    format!(
        "{scene} session_error={} rows={count} top={:?} following={} last_bottom={:?} viewport={:?} notes={}",
        session.error().is_some(),
        list.logical_scroll_top(),
        list.is_following_tail(),
        last.map(|row| row.bottom()),
        list.viewport_bounds(),
        session.notes.rows.len()
    )
}

fn tail_visible(list: &gpui::ListState) -> Option<bool> {
    let last = list.bounds_for_item(list.item_count().checked_sub(1)?)?;
    let viewport = list.viewport_bounds();
    Some(
        list.is_following_tail()
            && last.bottom() > viewport.top()
            && last.bottom() <= viewport.bottom() + px(1.),
    )
}

const PARAGRAPH: &str = "\n\n继续输出 **测试** `let n = 1;`";

fn next_mode(current: AgentMode) -> AgentMode {
    if !oven_app::PTC_SUPPORTED || current == AgentMode::Ptc {
        AgentMode::Agent
    } else {
        AgentMode::Ptc
    }
}

pub(crate) fn advance(
    desktop: &mut Desktop,
    w: &mut Window,
    cx: &mut Context<Desktop>,
) -> Option<bool> {
    if chat::enabled()
        && (desktop.refocus || desktop.render_check.as_ref()?.awaiting_chat.is_some())
    {
        // A delayed native frame must not let the next jump overwrite this one.
        w.refresh();
        return None;
    }
    if !desktop.workspace_ready()? {
        return Some(false);
    }
    if chat::enabled() {
        chat::advance(desktop, cx)
    } else {
        advance_scene(desktop, w, cx)
    }
}

fn advance_scene(desktop: &mut Desktop, w: &mut Window, cx: &mut Context<Desktop>) -> Option<bool> {
    let check = desktop.render_check.as_mut()?;
    if check.redraw_pending {
        return None;
    }
    let active = desktop.active?;
    let session = desktop.sessions.get_mut(&active)?;
    let next = match check.scene {
        Scene::Intro => {
            if check.workspace.is_some() || check.settling() {
                return None;
            }
            session.composer.draft.update(cx, |f, cx| {
                f.set(
                    "检查这段代码。日本語 한국어 Cafe 🦀 A message from the user.\n".repeat(500),
                    cx,
                )
            });
            desktop.refocus = true;
            Scene::Draft
        }
        Scene::Draft => {
            if check.sample("draft", cx) {
                return None;
            }
            session
                .composer
                .draft
                .update(cx, |f, cx| f.set("/plug".into(), cx));
            let target = next_mode(session.frame.levels.mode);
            check.mode_change = Some((target, Instant::now()));
            session.select_mode(target);
            Scene::Mode
        }
        Scene::Mode => {
            if check.mode_change.is_some() {
                return None;
            }
            check.stage = Some("mode-enter");
            session.mode_cursor = Some(0);
            desktop.refocus = true;
            Scene::ModeMenu
        }
        Scene::ModeMenu => {
            if check.settling() {
                return None;
            }
            session.close_pickers();
            session
                .composer
                .draft
                .update(cx, |f, cx| f.set(String::new(), cx));
            sample_history::populate(session, cx);
            let mut frame = session.frame.clone();
            Arc::make_mut(&mut frame.live[0])
                .body
                .push_str(&PARAGRAPH.repeat(20));
            session.update(frame, cx);
            Scene::Reading
        }
        Scene::Reading => {
            session.list.bounds_for_item(400)?;
            if session.list.is_following_tail() || session.list.logical_scroll_top().item_ix != 400
            {
                return Some(false);
            }
            if check.sample("reading", cx) {
                let mut frame = session.frame.clone();
                Arc::make_mut(&mut frame.live[0])
                    .body
                    .push_str(&PARAGRAPH.repeat(20));
                session.update(frame, cx);
                return None;
            }
            session.list.set_follow_mode(gpui::FollowMode::Tail);
            Scene::Session
        }
        Scene::Session => {
            if !tail_visible(&session.list)? {
                return Some(false);
            }
            if check.sample("chat", cx) {
                return None;
            }
            Scene::Stream
        }
        Scene::Stream | Scene::Table => {
            if !tail_visible(&session.list)? {
                return Some(false);
            }
            if check.sample_stream(session, cx) {
                return None;
            }
            let mut frame = session.frame.clone();
            if matches!(check.scene, Scene::Stream) {
                Arc::make_mut(&mut frame.live[0]).body = sample_history::table();
                session.update(frame, cx);
                Scene::Table
            } else {
                frame.live.clear();
                frame.levels.phase = oven_app::AppPhase::Idle;
                session.update(frame, cx);
                session.switch_panel(Panel::Models);
                check.stage = Some("settings-enter");
                desktop.show_settings(cx);
                Scene::Settings
            }
        }
        Scene::Settings => {
            if check.settling() {
                return None;
            }
            let root = session.root.clone();
            desktop.close_settings(cx);
            desktop.open(root, Some("upgrade-fixture".into()), cx);
            Scene::Restore
        }
        Scene::Restore => {
            if session.frame.levels.session.id.as_deref() != Some("upgrade-fixture") {
                return Some(false);
            }
            // This renderer benchmark measures the legacy 1,000-note fixture.
            session.frame.levels.permissions.settings.profile = oven_app::PermissionProfile::Legacy;
            check.notes_open = Some(Instant::now());
            desktop.show_settings(cx);
            desktop.show_section(Section::Memory, cx);
            Scene::Notes
        }
        Scene::Notes => {
            if session.notes.busy || check.notes_open.is_some() {
                return None;
            }
            if session.notes.rows.len() != 1000 {
                return Some(false);
            }
            if check.sample("notes", cx) {
                return None;
            }
            desktop.close_settings(cx);
            sample_history::search(desktop, w, cx);
            Scene::Search
        }
        Scene::Search => return search::advance(desktop, w, cx),
    };
    desktop.render_check.as_mut()?.scene = next;
    cx.notify();
    None
}
