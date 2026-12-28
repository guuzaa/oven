use std::io::{self, Stdout};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::EventStream;
use futures::StreamExt;
use oven_app::keybindings::{Client, Keymap, Shortcut};
use oven_app::{
    AnswerResponse, App, AppEvent, AppPhase, AppState, Command, CommandResult, Delivery, Input,
    UserRequestId, UserResponse,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use tokio::sync::{mpsc, watch};

use crate::core::component::State;
use crate::core::esc::EscAction;
use crate::widgets::input::{InputView, Overlay};
use crate::widgets::status::StatusBar;
use crate::widgets::todos::TodosWidget;
use crate::widgets::transcript::Transcript;
use oven_errors::{Code, Report};

use crate::platform::terminal;

/// The screen's pace. A provider streams tens of chunks per second and each of
/// them used to repaint the whole transcript, which starved the input branch
/// until the wheel and `Ctrl-C` stalled; frames are coalesced onto this tick.
const FRAME_INTERVAL: Duration = Duration::from_millis(80);
/// Return to select between bursts so input and painting get a turn even
/// when the producer never leaves its queue empty.
const EVENT_BATCH: usize = 64;

mod archive;
mod images;

const RELOAD_KEYS: &str = "/reload-keys";

pub struct Ui {
    bindings: Keymap,
    hints: std::collections::BTreeMap<&'static str, String>,
    plugins: Arc<Vec<oven_app::PluginInfo>>,
    review: Option<Arc<oven_app::PluginReview>>,
    plugin_notice: Option<Arc<String>>,
    preview: Option<images::Preview>,
    preview_task: Option<tokio::task::JoinHandle<Result<images::Preview, String>>>,
    importing: Option<tokio::task::JoinHandle<Result<Vec<oven_llm::ImageRef>, Report>>>,
    app: App,
    events: mpsc::UnboundedReceiver<Arc<AppEvent>>,
    /// The app's levels — phase, mode, model, subagents — which the UI reads
    /// as they stand rather than replaying what changed.
    state_rx: watch::Receiver<AppState>,
    state: State,
    quit: bool,
    /// Esc is ignored until `Rewound` arrives so a second rewind cannot
    /// desync the transcript from the backend.
    rewinding: bool,
    /// The requests waiting to go to the app. The key handler is
    /// synchronous, so a request waits here until the event loop sends it.
    outbox: Vec<Outbox>,
    /// A second Esc only confirms the action offered before this deadline.
    esc_confirm: Option<(Instant, EscAction)>,

    archive: archive::Archive,
    awaiting_turn: bool,
    transcript: Transcript,
    /// Every subagent, its own transcript, and the one on screen. The driver's
    /// own conversation stays in `transcript`. The driver's id lives here too.
    views: Views,
    /// Where the strip was drawn, so a click can be mapped back to a row.
    agents_area: Option<Rect>,

    status: StatusBar,
    input: InputView,
    todos: TodosWidget,
    prompt: Option<OverlayPrompt>,
}

impl Ui {
    fn commands(app: &App) -> Vec<(String, String)> {
        let mut commands = app.slash_commands();
        commands.extend(
            app.state()
                .plugins
                .iter()
                .flat_map(|p| p.subcommands.iter().cloned()),
        );
        commands.extend([
            (
                RELOAD_KEYS.trim_start_matches('/').into(),
                "Reload keyboard shortcuts.".into(),
            ),
            (
                "preview".into(),
                "Preview image N from the draft or latest image message. Use /preview archive N for this page.".into(),
            ),
            ("attach".into(), "Attach a PNG or JPEG from a path.".into()),
            ("detach".into(), "Remove an image by number.".into()),
            (
                "paste-image".into(),
                "Attach clipboard images or copied image files.".into(),
            ),
        ]);
        commands
    }

    pub fn new(app: App) -> Self {
        let events = app.subscribe();
        let state_rx = app.watch_state();
        let snapshot = app.state();
        let root = app
            .root()
            .canonicalize()
            .unwrap_or_else(|_| app.root().to_owned());
        let commands = Self::commands(&app);
        let mut input = InputView::new(commands, snapshot.levels.provider.clone()).with_root(&root);
        input.sync(&snapshot.levels);
        if !app.is_read_only()
            && snapshot.levels.configured_providers.is_empty()
            && snapshot.levels.provider.needs_setup()
        {
            input.open_setup();
        }
        let mut views = Views::new(snapshot.levels.agent_id);
        let state = State {
            busy: snapshot.levels.phase.is_active(),
            agents: views.mirror(&snapshot.levels.subagents),
            mode: snapshot.levels.mode,
            ..State::new()
        };
        let mut status = StatusBar::new(
            snapshot.levels.model.clone(),
            &root,
            snapshot.levels.last_turn_usage,
        )
        .with_effort(snapshot.levels.reasoning_effort)
        .with_context(
            snapshot.levels.context_tokens,
            snapshot.levels.context_window,
        );
        status.sync(&snapshot.levels);
        if let Some(text) = &snapshot.plugin_notice {
            status.set_reply(text.as_ref().clone());
        }
        if app.startup_notice().is_some() {
            status.set_reply(crate::errors::message(Code::SessionElsewhere).into());
        }
        let mut ui = Self {
            bindings: Keymap::defaults(Client::Tui),
            hints: Default::default(),
            plugins: snapshot.plugins,
            review: None,
            plugin_notice: snapshot.plugin_notice.clone(),
            app,
            events,
            state_rx,
            state,
            quit: false,
            rewinding: false,
            preview: None,
            preview_task: None,
            importing: None,

            outbox: Vec::new(),

            esc_confirm: None,

            archive: Default::default(),
            awaiting_turn: false,
            transcript: Transcript::new(),
            views,
            agents_area: None,
            status,
            input,
            todos: TodosWidget::new(snapshot.levels.todos.clone()),
            prompt: None,
        };
        if let Some((_, event)) = &snapshot.pending_request {
            ui.show_request(event);
        }
        ui
    }

    /// Rebuilds the single scrollable transcript from backend history.
    fn reload_history(&mut self) {
        self.restore_history(false);
    }

    fn apply_keymap(&mut self, map: Keymap) {
        self.hints = draw::custom_hints(&map);
        self.transcript.archive_labels(&map);
        self.bindings = map;
    }

    fn report(&mut self, report: Report) {
        self.status
            .set_reply(crate::errors::message(report.code()).into());
        if report.diagnostic().is_some() {
            self.transcript.push_report(&report);
        }
    }

    fn reload_keys(&mut self, notify: bool) {
        match Keymap::load(Client::Tui) {
            Ok(map) => {
                self.apply_keymap(map);
                if notify {
                    self.status.set_reply("Keyboard shortcuts reloaded.".into());
                }
            }
            Err(e) => self.report(Report::new(Code::ShortcutLoad, e.to_string())),
        }
    }

    pub async fn run(mut self) -> io::Result<()> {
        self.reload_keys(false);
        self.reload_history();
        let mut terminal = terminal::setup()?;
        let result = self.event_loop(&mut terminal).await;
        terminal::restore(&mut terminal)?;
        // Whatever the user queued and never sent dies with the app, so say
        // so where they can still read it: the alternate screen is gone by
        // now, and a notice drawn a moment before quitting would not be.

        let session_id = self.app.session_id();
        let unsent = self.app.shutdown().await;
        if unsent > 0 {
            println!("{}", unsent_notice(unsent));
        }
        if let Some(id) = session_id {
            println!("oven -s {id}");
        }
        result
    }

    // Opening the picker (including a typed filter) and the direct
    // /model <id> <effort> path both count once per command.
    fn requested_model_catalog(&self, previous: Overlay) -> bool {
        previous != Overlay::Model
            && (self.input.overlay() == Overlay::Model
                || self.outbox.iter().any(|request| {
                    matches!(request,
                Outbox::Quiet(Input::Slash {name, ..}) if name == "model")
                }))
    }

    async fn event_loop(
        &mut self,
        terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    ) -> io::Result<()> {
        // Only the model picker needs the frontend's local snapshot. Keep the
        // initial read off the first frame and order it before any refresh.
        let mut catalog = oven_app::dirs::model_cache_path()
            .map(|path| tokio::task::spawn_blocking(move || oven_models::load_cache(&path)));
        let mut term_events = EventStream::new();
        let mut refresh: Option<tokio::task::JoinHandle<_>> = None;
        let mut tick = tokio::time::interval(FRAME_INTERVAL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        self.draw_frame(terminal)?;
        let mut dirty = false;
        let mut batch = Vec::with_capacity(EVENT_BATCH);
        let mut events_open = true;
        let mut state_open = true;
        loop {
            let ticking = dirty || self.needs_tick();
            tokio::select! {
                _ = tick.tick(), if ticking => {
                    // The spinner, caret, and subagent clocks advance with no
                    // app event behind them. A tool call can sit silent for
                    // seconds, so the tick itself has to paint those frames.
                    let animated = self.state.working();
                    if animated {
                        self.state.frame = self.state.frame.wrapping_add(1);
                    }
                    let expired = self.status.expire_reply() | self.expire_esc_confirm();
                    if dirty || animated || expired {
                        dirty = false;
                        self.draw_frame(terminal)?;
                    }
                }
                result = async { (&mut self.archive.pending.as_mut().unwrap().task).await }, if self.archive.pending.is_some() => {
                    self.finish_archive(result);
                    dirty = true;
                }
                result=async { self.importing.as_mut().unwrap().await }, if self.importing.is_some()=>{
                    self.importing=None;
                    self.finish_images(result.map_err(|e|Report::new(Code::AttachmentFailed,e.to_string())).and_then(|r|r));
                    dirty=true;
                }
                result=async {self.preview_task.as_mut().unwrap().await}, if self.preview_task.is_some()=>{
                    self.preview_task=None;
                    match result.map_err(|e|e.to_string()).and_then(|r|r){
                        Ok(preview)=>self.preview=Some(preview),
                        Err(error)=>self.report(Report::new(Code::ImageMissing,error)),
                    }
                    dirty=true;
                }
                result = async { refresh.as_mut().unwrap().await }, if refresh.is_some() => {
                    refresh = None;
                    dirty |= matches!(result, Ok(Ok(true)));
                }
                event = term_events.next() => {
                    let Some(ev) = event else { break };
                    let previous = self.input.overlay();
                    let quit = self.handle_term_event(ev?)?;
                    if self.requested_model_catalog(previous)
                        && refresh.is_none()
                        && let Some(path) = oven_app::dirs::model_cache_path()
                    {
                        if let Some(read) = catalog.take() {
                            let _ = read.await;
                        }
                        refresh = Some(tokio::spawn(oven_models::refresh(path)));
                    }
                    // The requests the last key made go out before the app
                    // is shut down: a cancel or a stop must not be lost.
                    self.flush_outbox().await;
                    if quit {
                        break;
                    }
                    dirty = false;
                    self.draw_frame(terminal)?;
                }
                count = self.events.recv_many(&mut batch, EVENT_BATCH), if events_open => {
                    if count == 0 {
                        events_open = false;
                        self.disconnected();
                    } else {
                        self.apply_batch(&batch);
                        batch.clear();
                    }
                    if self.quit {
                        break;
                    }
                    dirty = true;
                }
                result = self.state_rx.changed(), if state_open => {
                    if result.is_ok() {
                        self.sync_state();
                        dirty = true;
                    } else {
                        state_open = false;
                    }
                }
            }
        }
        Ok(())
    }

    /// Draws a frame, then puts the hardware cursor away: the composer parks it
    /// on the caret so terminals anchor their IME composition window there, and
    /// the caret itself is the cell the composer draws.
    fn draw_frame(&mut self, terminal: &mut Terminal<CrosstermBackend<Stdout>>) -> io::Result<()> {
        terminal.draw(|f| self.draw(f))?;
        terminal.hide_cursor()
    }

    /// A clean, idle screen can sleep until an event arrives.
    fn needs_tick(&self) -> bool {
        self.state.working() || self.status.reply_needs_tick() || self.esc_confirm.is_some()
    }

    /// Follows the levels the app reports. What the driver is doing is read
    /// from its phase, so the composer is busy exactly while the app is.
    fn sync_state(&mut self) {
        let commands_changed;
        let subagents = {
            let state = self.state_rx.borrow_and_update();
            commands_changed = !Arc::ptr_eq(&state.plugins, &self.plugins);
            if commands_changed {
                self.plugins = state.plugins.clone();
            }
            if let Some(review) = &state.plugin_review
                && !self
                    .review
                    .as_ref()
                    .is_some_and(|last| Arc::ptr_eq(last, review))
            {
                self.transcript.show_plugins(&review.text);
                if review.action.is_some() && !self.bindings.keys(Shortcut::Plugin).is_empty() {
                    self.transcript.show_plugins(&format!(
                        "{} fills the plugin action",
                        self.bindings.primary(Shortcut::Plugin)
                    ));
                }
            }
            self.review = state.plugin_review.clone();
            if let Some(notice) = &state.plugin_notice
                && !self
                    .plugin_notice
                    .as_ref()
                    .is_some_and(|old| Arc::ptr_eq(old, notice))
            {
                self.status.set_reply(notice.as_ref().clone());
            }
            self.plugin_notice = state.plugin_notice.clone();
            self.state.busy = state.levels.phase.is_active();
            self.state.mode = state.levels.mode;
            self.status.sync(&state.levels);
            self.input.sync(&state.levels);
            self.todos.sync(&state.levels);
            Arc::clone(&state.levels.subagents)
        };
        if self.app.is_read_only() && (!self.app.is_connected() || !self.state.busy) {
            self.restore_history(true);
        }
        if commands_changed {
            self.input.update_commands(Self::commands(&self.app));
        }
        self.state.agents = self.views.mirror(&subagents);
    }

    /// Send each key's requests once. State updates never trigger resubmission.
    async fn flush_outbox(&mut self) {
        for request in std::mem::take(&mut self.outbox) {
            let (command, echo) = match request {
                Outbox::Command(command) => (command, true),
                Outbox::Quiet(input) => (Command::Submit { input }, false),
            };
            match self.app.apply(command.clone()).await {
                Ok(CommandResult::Submitted(queued)) if echo => self.push_submitted(&queued.input),
                Ok(CommandResult::Withdrawn(input)) => self.restore_input(input),
                Ok(_) => {}
                Err(error) => {
                    self.report(oven_app::errors::report(&error, Code::RequestFailed));
                    match command {
                        Command::Rewind => self.rewinding = false,
                        Command::FollowUpSubagent { id, prompt, .. }
                            if self.views.focused_id() == Some(id)
                                && self.views.follow_up.is_none() =>
                        {
                            let mut field = crate::widgets::input::AnswerInput::new();
                            field.paste(&prompt);
                            self.views.follow_up = Some(field);
                        }
                        Command::Submit { input } | Command::Schedule { input, .. }
                            if self.input.is_blank() =>
                        {
                            self.restore_input(input)
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    fn restore_input(&mut self, input: Input) {
        match input {
            Input::Chat(text) | Input::Edit { text, .. } => self.input.set_text(&text),
            Input::Images { text, images } => self.input.set_image_draft(&text, images),
            Input::Shell(command) => self.input.set_text(&oven_app::display_shell_line(&command)),
            Input::Slash { name, args } => {
                self.input.set_text(format!("/{name} {args}").trim_end())
            }
            Input::Rewind => {}
        }
    }

    /// Stops what is still running before the process goes away: the turn
    /// first, then the subagents it may have spawned. `App::shutdown` cancels
    /// the supervisor as a backstop, but a subagent that is asked to stop is
    /// stopped in the registry too, which is what the last frame shows.
    fn shutdown_in_flight(&mut self) {
        if self.state.busy {
            self.send_cancel();
        }
        if !self.views.is_empty() {
            self.outbox.push(Outbox::Command(Command::StopSubagents));
        }
    }

    pub(super) fn send_cancel(&mut self) {
        let phase = self.state_rx.borrow().levels.phase.clone();
        if let Some(turn_id) = phase.turn_id() {
            self.outbox
                .push(Outbox::Command(Command::Cancel { turn_id }));
            return;
        }
        if let AppPhase::Compacting { id } = phase {
            self.outbox
                .push(Outbox::Command(Command::CancelCompaction { id }));
        }
    }

    /// Answers the request a running turn is waiting on.
    fn respond(&mut self, request_id: UserRequestId, response: UserResponse) {
        self.outbox.push(Outbox::Command(Command::Respond {
            request_id,
            response,
        }));
    }

    pub(super) fn respond_question(&mut self, request_id: UserRequestId, response: AnswerResponse) {
        self.respond(request_id, UserResponse::Answer(response));
    }

    fn esc_armed(&self) -> bool {
        self.esc_confirm
            .as_ref()
            .is_some_and(|(until, action)| Instant::now() < *until && *action == self.esc_action())
    }
}

/// The synchronous key handler stages requests only until the end of this key event.
enum Outbox {
    Command(Command),
    Quiet(Input),
}

impl Outbox {
    fn deferred(input: Input) -> Self {
        if matches!(&input, Input::Slash{name,..} if name=="permissions") {
            return Self::Command(Command::Submit { input });
        }
        Self::Command(Command::Schedule {
            input,
            delivery: Delivery::CurrentTurn,
        })
    }
}

fn unsent_notice(count: usize) -> String {
    let noun = match count {
        1 => "message",
        _ => "messages",
    };
    format!("dropped {count} queued {noun} (never sent)")
}

#[cfg(test)]
mod ui_test;

mod draw;
mod event;
mod keys;
mod prompt;
mod views;

use self::prompt::OverlayPrompt;
use self::views::Views;
