//! Native frame sampling for render_check.py. No interaction tests run here.
use super::{Chat, Desktop, Panel, Section, sample_history};
use gpui::{Context, KeyDownEvent, Keystroke, Window, px};
use oven_app::AgentMode;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

mod search;

#[derive(Default, Clone, Copy, Debug)]
enum Scene {
    #[default]
    Intro,
    Draft,
    Mode,
    ModeMenu,
    Reading,
    Chat,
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
    mode_change: Option<(AgentMode, Instant)>,
    notes_open: Option<Instant>,
    startup: Option<Instant>,
    project: Option<Instant>,
}

impl RenderCheck {
    pub fn new(start: Instant) -> Self {
        Self {
            startup: Some(start),
            project: Some(start),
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
        chat: Option<&super::Chat>,
    ) -> Option<impl gpui::IntoElement + use<>> {
        use gpui::Styled;
        let startup = self.startup.take();
        let project = chat.and_then(|_| self.project.take());
        let notes_ready = chat
            .filter(|c| !c.notes.busy && c.notes.error.is_none())
            .and_then(|_| self.notes_open.take());
        let mode = chat.map(|c| c.frame.levels.mode);
        let mode_changed = self
            .mode_change
            .filter(|(target, _)| Some(*target) == mode)
            .map(|(_, sent)| sent);
        if mode_changed.is_some() {
            self.mode_change = None;
        }
        if project.is_some() {
            self.stage = Some("intro");
        }
        let stage = self.stage;
        let update = self.update.take();
        if stage.is_none()
            && startup.is_none()
            && project.is_none()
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
                    let elapsed = end - start;
                    for (label, instant) in [
                        ("startup", startup),
                        ("project", project),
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

    fn sample_stream(&mut self, chat: &mut Chat, cx: &mut Context<Desktop>) -> bool {
        let (stage, chunk) = if matches!(self.scene, Scene::Table) {
            ("table", sample_history::TABLE_APPEND)
        } else {
            ("stream", "\n\n追加の段落 **流式更新** `let n = 2;`")
        };
        let start = Instant::now();
        if !self.sample(stage, cx) {
            return false;
        }
        let mut frame = chat.frame.clone();
        Arc::make_mut(&mut frame.live[0]).body.push_str(chunk);
        chat.update(frame, cx);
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

pub(crate) fn advance(
    desktop: &mut Desktop,
    w: &mut Window,
    cx: &mut Context<Desktop>,
) -> Option<bool> {
    if !desktop.project_ready()? {
        return Some(false);
    }
    let check = desktop.render_check.as_mut()?;
    if check.redraw_pending {
        return None;
    }
    let active = desktop.active?;
    let chat = desktop.chats.get_mut(&active)?;
    let next = match check.scene {
        Scene::Intro => {
            if check.project.is_some() || check.settling() {
                return None;
            }
            chat.composer.draft.update(cx, |f, cx| {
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
            chat.composer
                .draft
                .update(cx, |f, cx| f.set("/plug".into(), cx));
            let target = if chat.frame.levels.mode == AgentMode::Plan {
                AgentMode::Agent
            } else {
                AgentMode::Plan
            };
            check.mode_change = Some((target, Instant::now()));
            chat.select_mode(target);
            Scene::Mode
        }
        Scene::Mode => {
            if check.mode_change.is_some() {
                return None;
            }
            check.stage = Some("mode-enter");
            chat.mode_cursor = Some(0);
            desktop.refocus = true;
            Scene::ModeMenu
        }
        Scene::ModeMenu => {
            if check.settling() {
                return None;
            }
            chat.close_pickers();
            chat.composer
                .draft
                .update(cx, |f, cx| f.set(String::new(), cx));
            sample_history::populate(chat, cx);
            let mut frame = chat.frame.clone();
            Arc::make_mut(&mut frame.live[0])
                .body
                .push_str(&PARAGRAPH.repeat(20));
            chat.update(frame, cx);
            Scene::Reading
        }
        Scene::Reading => {
            chat.list.bounds_for_item(400)?;
            if chat.list.is_following_tail() || chat.list.logical_scroll_top().item_ix != 400 {
                return Some(false);
            }
            if check.sample("reading", cx) {
                let mut frame = chat.frame.clone();
                Arc::make_mut(&mut frame.live[0])
                    .body
                    .push_str(&PARAGRAPH.repeat(20));
                chat.update(frame, cx);
                return None;
            }
            chat.list.set_follow_mode(gpui::FollowMode::Tail);
            Scene::Chat
        }
        Scene::Chat => {
            if !tail_visible(&chat.list)? {
                return Some(false);
            }
            if check.sample("chat", cx) {
                return None;
            }
            Scene::Stream
        }
        Scene::Stream | Scene::Table => {
            if !tail_visible(&chat.list)? {
                return Some(false);
            }
            if check.sample_stream(chat, cx) {
                return None;
            }
            let mut frame = chat.frame.clone();
            if matches!(check.scene, Scene::Stream) {
                Arc::make_mut(&mut frame.live[0]).body = sample_history::table();
                chat.update(frame, cx);
                Scene::Table
            } else {
                frame.live.clear();
                frame.levels.phase = oven_app::AppPhase::Idle;
                chat.update(frame, cx);
                chat.switch_panel(Panel::Models);
                check.stage = Some("settings-enter");
                desktop.show_settings(cx);
                Scene::Settings
            }
        }
        Scene::Settings => {
            if check.settling() {
                return None;
            }
            let root = chat.root.clone();
            desktop.close_settings(cx);
            desktop.open(root, Some("upgrade-fixture".into()), cx);
            Scene::Restore
        }
        Scene::Restore => {
            if chat.frame.levels.session.id.as_deref() != Some("upgrade-fixture") {
                return Some(false);
            }
            check.notes_open = Some(Instant::now());
            desktop.show_settings(cx);
            desktop.show_section(Section::Memory, cx);
            Scene::Notes
        }
        Scene::Notes => {
            if chat.notes.busy || check.notes_open.is_some() {
                return None;
            }
            if chat.notes.rows.len() != 1000 {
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
