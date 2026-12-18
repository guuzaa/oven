//! Shared headless and native smoke check. Only the isolated first-chat fixture submits a prompt.
use super::{ChatId, Desktop, Item, Panel, Section};
use crate::{
    i18n::Key,
    model::{Row, RowKind},
};
use gpui::{Context, EntityInputHandler, KeyDownEvent, Keystroke, Window, px};
use oven_app::{AgentMode, AnswerResponse, AppPhase, Command, TurnId, UserRequestId, UserResponse};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

// Enabled only by the isolated --window-check render benchmark.
#[derive(Default)]
pub(crate) struct RenderCheck {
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
            || stage == Some("stream") && update.is_none()
        {
            return None;
        }
        self.redraw_pending = false;
        let start = Instant::now();
        Some(
            gpui::canvas(
                |_, _, _| Instant::now(),
                move |_, laid_out, _, _| {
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
                    if let Some((sent, processing)) = update {
                        eprintln!("render stream-latency {}", (end - sent).as_micros());
                        eprintln!("render stream-work {}", (processing + elapsed).as_micros());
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

    fn sample(&mut self, stage: &'static str, cx: &mut Context<Desktop>) -> bool {
        if self.ticks == 24 {
            *self = Self::default();
            return false;
        }
        self.stage = Some(stage);
        self.redraw_pending = true;
        self.ticks += 1;
        cx.notify();
        true
    }
}

#[derive(Default, Debug)]
pub(crate) enum WindowCheck {
    #[default]
    Open,
    LongDraft,
    ModeMenu(gpui::Bounds<gpui::Pixels>),
    ModeMoved(gpui::Bounds<gpui::Pixels>),
    ModelMenu(gpui::Bounds<gpui::Pixels>),
    Mode(AgentMode),
    Streaming,
    Folded,
    Expanded,
    Question,
    Diagnostic,
    Away(UserRequestId),
    Returned(UserRequestId),
    Reading,
    Updated,
    OutlineJump,
    DragStart(gpui::Point<gpui::Pixels>, gpui::Pixels),
    DragEnd(gpui::Pixels),
    Latest,
    AppendReply,
    ReadPage(usize),
    CheckPage(usize),
    Files,
    Patch,
    Timeline,
    CachedTimeline,
    ChatTab,
    FilesTab,
    TraceTab,
    Providers,
    Preset,
    Custom,
    InvalidEndpoint,
    Rejected,
    Models,
    Settings,
    Languages,
    ModeDropdown,
    ModeSelected,
    LanguageDropdown,
    Config,
    Plugins,
    Extension(Section),
    ServerForm,
    RemoteForm,
    CheckForm,
    ExtensionEditor(Section),
    ModelPreferences,
    ModelParameters,
    SettingsHome,
    SettingsProviders,
    SettingsModels,
    BackToProviders,
    BackToSettings,
    BackFromSettings,
    CloseSettingsDialog,
    SettingsClosed,
    Restored,
    Notes,
    NotesEnd,
    NotePreview,
    NoteEditor,
    MemoryAway,
    MemoryReturn,
    Handoff,
    HistorySearch,
    FirstChat,
    Refused,
    Configured,
    ModelSearch,
    Selected,
    Partial,
    Complete,
    SearchResult,
    Ready,
    AnswerMenu,
    AnswerFooter,
    EditInput,
    FieldMenu,
    Branched(String),
    DraftBranch,
}

impl WindowCheck {
    pub fn advance(
        &mut self,
        desktop: &mut Desktop,
        w: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> Option<bool> {
        // A timer tick can run before the window gets a frame. Never
        // overwrite a pending update or count it as another sample.
        if desktop
            .render_check
            .as_ref()
            .is_some_and(|check| check.redraw_pending)
        {
            return None;
        }
        // Pending focus requests are applied by Desktop::render before input checks.
        if desktop.refocus || desktop.navigation.loading() || desktop.branching {
            return None;
        }
        if desktop.error.is_some() || desktop.chats.is_empty() {
            return Some(false);
        }
        if matches!(self, Self::Open | Self::ModeMenu(_) | Self::Settings)
            && desktop
                .render_check
                .as_mut()
                .is_some_and(RenderCheck::settling)
        {
            return None;
        }
        let active = desktop.active?;
        let chat = desktop.chats.get_mut(&active)?;
        if chat.error().is_some()
            && !matches!(
                self,
                Self::Diagnostic | Self::InvalidEndpoint | Self::Rejected | Self::Refused
            )
        {
            return Some(false);
        }
        match self {
            Self::Open
                if std::env::args_os()
                    .nth(3)
                    .is_some_and(|a| a == "--first-chat") =>
            {
                self.first_chat(desktop, w, cx)
            }
            Self::FirstChat
            | Self::Refused
            | Self::Configured
            | Self::ModelSearch
            | Self::Selected
            | Self::Partial
            | Self::Complete
            | Self::SearchResult => self.first_chat(desktop, w, cx),
            Self::Ready
            | Self::AnswerMenu
            | Self::AnswerFooter
            | Self::Branched(_)
            | Self::EditInput
            | Self::FieldMenu
            | Self::DraftBranch => self.branching(desktop, w, cx),
            Self::Open
            | Self::LongDraft
            | Self::ModeMenu(_)
            | Self::ModeMoved(_)
            | Self::ModelMenu(_)
            | Self::Mode(_)
            | Self::Streaming
            | Self::Folded
            | Self::Expanded => self.conversation(desktop, w, cx),
            Self::Question | Self::Diagnostic | Self::Away(_) | Self::Returned(_) => {
                self.questions(desktop, w, cx)
            }
            Self::OutlineJump | Self::DragStart(..) | Self::DragEnd(_) => {
                self.check_layout(desktop, w, cx)
            }
            Self::Reading
            | Self::Updated
            | Self::Latest
            | Self::AppendReply
            | Self::ReadPage(_)
            | Self::CheckPage(_) => self.reading(desktop, w, cx),
            Self::Files
            | Self::Patch
            | Self::Timeline
            | Self::CachedTimeline
            | Self::ChatTab
            | Self::FilesTab
            | Self::TraceTab => self.file_tabs(desktop, w, cx),
            Self::Providers
            | Self::Preset
            | Self::Custom
            | Self::InvalidEndpoint
            | Self::Rejected
            | Self::Models => self.providers(desktop, w, cx),
            Self::Settings
            | Self::Languages
            | Self::ModeDropdown
            | Self::ModeSelected
            | Self::LanguageDropdown
            | Self::Config
            | Self::Plugins => self.settings(desktop, w, cx),
            Self::Extension(_)
            | Self::RemoteForm
            | Self::CheckForm
            | Self::ServerForm
            | Self::ExtensionEditor(_) => self.check_extensions(desktop, w, cx),
            Self::ModelPreferences
            | Self::ModelParameters
            | Self::SettingsProviders
            | Self::SettingsModels
            | Self::BackToProviders
            | Self::BackToSettings
            | Self::SettingsHome
            | Self::BackFromSettings
            | Self::CloseSettingsDialog
            | Self::SettingsClosed => self.navigation(desktop, w, cx),
            Self::HistorySearch => search::advance(desktop, w, cx),
            Self::Restored
            | Self::Notes
            | Self::NotesEnd
            | Self::NotePreview
            | Self::NoteEditor
            | Self::MemoryAway
            | Self::MemoryReturn
            | Self::Handoff => self.memory(desktop, w, cx),
        }
    }
}

mod branching;
mod conversation;
mod first_chat;
mod memory;
mod navigation;
mod providers;
mod questions;
mod reading;
mod search;
mod settings;

fn left_click(position: gpui::Point<gpui::Pixels>, w: &mut Window, cx: &mut Context<Desktop>) {
    w.defer(cx, move |w, cx| {
        w.dispatch_event(
            gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                position,
                button: gpui::MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
        w.dispatch_event(
            gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                position,
                button: gpui::MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
    });
}

fn right_click(position: gpui::Point<gpui::Pixels>, w: &mut Window, cx: &mut Context<Desktop>) {
    w.defer(cx, move |w, cx| {
        w.dispatch_event(
            gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                position,
                button: gpui::MouseButton::Right,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
    });
}

fn key(name: &'static str) -> KeyDownEvent {
    KeyDownEvent {
        keystroke: Keystroke::parse(name).unwrap(),
        is_held: false,
        prefer_character_input: false,
    }
}

const UNDO: &str = if cfg!(target_os = "macos") {
    "cmd-z"
} else {
    "ctrl-z"
};

// Route synthetic commands to a private receiver so this check cannot contact a model.
fn check_answer(
    desktop: &mut Desktop,
    id: ChatId,
    request: UserRequestId,
    w: &mut Window,
    cx: &mut Context<Desktop>,
) -> bool {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let chat = desktop.chats.get_mut(&id).unwrap();
    let worker = std::mem::replace(&mut chat.tx, tx);
    let answer = chat.prompt.answer.clone();
    answer.update(cx, |field, cx| {
        field.replace_and_mark_text_in_range(None, "zh", Some(2..2), w, cx);
        field.replace_and_mark_text_in_range(None, "zhong", Some(5..5), w, cx);
    });
    desktop.key(&key("enter"), w, cx);
    desktop.key(&key("escape"), w, cx);
    if rx.try_recv().is_ok() || !answer.read(cx).composing() {
        return false;
    }
    let edited = answer.update(cx, |field, cx| {
        let redo = if cfg!(target_os = "macos") {
            "cmd-shift-z"
        } else {
            "ctrl-y"
        };
        if field.marked_text_range(w, cx) != Some(4..9) {
            return false;
        }
        field.replace_text_in_range(None, "中文", w, cx);
        field.key(&key(UNDO), w, cx);
        if field.text != "回答🦀" || field.composing() {
            return false;
        }
        field.replace_and_mark_text_in_range(None, "qu", None, w, cx);
        field.replace_text_in_range(None, "", w, cx);
        field.key(&key(redo), w, cx);
        field.key(&key("shift-left"), w, cx);
        field.key(&key("shift-left"), w, cx);
        // Exercise paste without touching the user's system clipboard.
        field.paste("多行\r\n回答", w, cx);
        if field.text != "回答🦀多行\n回答" {
            return false;
        }
        field.key(&key(UNDO), w, cx);
        let selection = field.selected_text_range(false, w, cx).unwrap();
        if field.text != "回答🦀中文" || !selection.reversed || selection.range != (4..6) {
            return false;
        }
        field.key(&key("right"), w, cx);
        field.key(&key("shift-enter"), w, cx);
        if field.text != "回答🦀中文\n" {
            return false;
        }
        field.replace_and_mark_text_in_range(None, "新行", None, w, cx);
        field.unmark_text(w, cx);
        if cfg!(target_os = "macos") {
            field.key(&key("cmd-backspace"), w, cx);
            if field.text != "回答🦀中文\n" {
                return false;
            }
            field.key(&key(UNDO), w, cx);
        }
        if field.text != "回答🦀中文\n新行" {
            return false;
        }
        field.key(&key(UNDO), w, cx);
        field.key(&key(UNDO), w, cx);
        field.text == "回答🦀中文"
    });
    if !edited {
        return false;
    }
    desktop.key(&key("enter"), w, cx);
    desktop.key(&key("enter"), w, cx);
    let chat = desktop.chats.get_mut(&id).unwrap();
    let Ok(Command::Respond {
        request_id,
        response: UserResponse::Answer(AnswerResponse::Answered { answer: text }),
    }) = rx.try_recv()
    else {
        return false;
    };
    if request_id != request
        || text != "回答🦀中文"
        || rx.try_recv().is_ok()
        || chat.pending().is_some()
    {
        return false;
    }
    // The same ID after an acknowledgement means the answer wasn't accepted.
    let mut frame = chat.frame.clone();
    frame.commands_processed += 1;
    chat.update(frame, cx);
    if chat.pending().is_none_or(|p| p.id != request) || answer.read(cx).text != "回答🦀中文"
    {
        return false;
    }

    // A new request must clear the previous draft. Enter alone cannot approve it.
    let approval = UserRequestId::next();
    let mut frame = chat.frame.clone();
    frame.pending = crate::model::Prompt::from_event(oven_app::AgentEvent::Tool(
        oven_app::ToolEvent::ApprovalRequested {
            request_id: approval,
            call_id: oven_app::ToolCallId::next(),
            name: "example".into(),
            view: oven_app::ToolView::named("example"),
        },
    ));
    chat.update(frame, cx);
    answer.update(cx, |field, cx| field.key(&key(UNDO), w, cx));
    if !answer.read(cx).text.is_empty() {
        return false;
    }
    desktop.key(&key("enter"), w, cx);
    if rx.try_recv().is_ok() {
        return false;
    }
    desktop.key(&key("up"), w, cx);
    desktop.key(&key("enter"), w, cx);
    let chat = desktop.chats.get_mut(&id).unwrap();
    let Ok(Command::Respond {
        request_id,
        response: UserResponse::Approval(oven_app::ApprovalDecision::Approved),
    }) = rx.try_recv()
    else {
        return false;
    };
    let mut frame = chat.frame.clone();
    frame.commands_processed += 1;
    frame.pending = None;
    chat.update(frame, cx);
    if request_id != approval || rx.try_recv().is_ok() {
        return false;
    }
    let turn = chat.frame.levels.phase.turn_id();
    chat.switch_panel(Panel::Files);
    desktop.sidebar.filtering = true;
    // Esc dismisses search even after focus moved, then returns from the panel.
    desktop.key(&key("escape"), w, cx);
    if desktop.sidebar.filtering || desktop.chats[&id].panel() != Panel::Files {
        return false;
    }
    desktop.key(&key("escape"), w, cx);
    if desktop.chats[&id].panel() != Panel::Chat || rx.try_recv().is_ok() {
        return false;
    }
    desktop.key(&key("escape"), w, cx);
    desktop.key(&key("escape"), w, cx);
    let chat = desktop.chats.get_mut(&id).unwrap();
    chat.tx = worker;
    chat.frame.commands_processed += 1;
    matches!(rx.try_recv(),Ok(Command::Cancel{turn_id}) if Some(turn_id)==turn)
        && rx.try_recv().is_err()
}

// Capture form submissions without writing any configuration or contacting a provider.
fn setup_command(chat: &mut super::Chat, cx: &mut Context<Desktop>) -> Option<String> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let worker = std::mem::replace(&mut chat.tx, tx);
    chat.send(cx);
    chat.send(cx);
    chat.tx = worker;
    match rx.try_recv().ok()? {
        Command::Submit {
            input: oven_app::Input::Slash { name, args },
        } if name == "setup" && rx.try_recv().is_err() => Some(args),
        _ => None,
    }
}
