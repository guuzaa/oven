use std::path::{Path, PathBuf};
use std::string::String;
use std::sync::{Arc, Mutex, PoisonError};

use oven_errors::{Code, Report};
use oven_llm::{InputEstimate, Usage};
use oven_proto::{
    AgentId, AgentMode, AppEvent, AppId, AppState, Command, CommandResult, Input, NodeInfo,
    ProviderView, TodoList, TurnId, UserRequestId, UserResponse,
};
use tokio::sync::{broadcast, mpsc, watch};
use tokio::task::JoinHandle;

use crate::api::builder::AppBuilder;
use crate::api::input;
use crate::client::Headless;

use crate::core::error::AppError;
use crate::core::event::Subscribers;
use crate::runtime::mailbox::Mailbox;
use crate::runtime::shared::Shared;

pub mod bridge;
mod reader;
use oven_proto::local::Action;

#[derive(Clone)]
struct Driver {
    mailbox: Mailbox,
    shared: Arc<Shared>,
}

/// The handle a frontend talks to.
///
/// Cloneable, so a server can hand the same session to several
/// connections; the runtime behind it is shut down once, by whoever owns
/// the last handle.
#[derive(Clone)]
pub struct App {
    id: AppId,
    driver: Option<Driver>,
    remote: Option<bridge::Remote>,
    subscribers: Subscribers,
    join: Arc<Mutex<Option<JoinHandle<()>>>>,
    root: PathBuf,
    state: watch::Receiver<AppState>,
    /// What the app noticed while opening the session.
    startup_notice: Option<String>,
}

impl App {
    pub fn builder(root: impl Into<PathBuf>) -> AppBuilder {
        AppBuilder::new(root)
    }

    pub async fn open(root: impl Into<PathBuf>) -> Result<Self, AppError> {
        let mut builder = Self::builder(root);
        builder.load_config().await?;
        builder.load_memory().await;
        builder.open().await
    }

    pub(crate) fn new(
        id: AppId,
        mailbox: Mailbox,
        subscribers: Subscribers,
        join: JoinHandle<()>,
        root: PathBuf,
        shared: Arc<Shared>,
    ) -> Self {
        Self {
            id,
            subscribers,
            join: Arc::new(Mutex::new(Some(join))),
            root,
            state: shared.state.subscribe(),
            remote: None,
            driver: Some(Driver { mailbox, shared }),
            startup_notice: None,
        }
    }

    pub(crate) async fn ready(self) -> Result<Self, AppError> {
        let Some(driver) = &self.driver else {
            return Ok(self);
        };
        let mut rx = driver.shared.plugins_ready.clone();
        rx.wait_for(|ready| *ready)
            .await
            .map_err(|_| AppError::ChannelClosed)?;
        Ok(self)
    }

    pub fn is_read_only(&self) -> bool {
        self.state.borrow().levels.session.read_only
    }

    /// A shared server may attach a new client only to the original project.
    pub fn project_current(&self) -> bool {
        self.driver
            .as_ref()
            .is_some_and(|d| d.shared.project.current())
    }

    fn post(&self, command: Command) {
        if let Some(driver) = &self.driver {
            driver.mailbox.post(command);
        } else if let Some(remote) = &self.remote
            && !self.is_read_only()
        {
            remote.post(command);
        }
    }

    pub fn id(&self) -> AppId {
        self.id
    }

    /// The conversation driver. Anything else a view sees is a subagent.
    pub fn agent_id(&self) -> AgentId {
        self.state.borrow().levels.agent_id
    }

    /// Subagents in spawn order, mirrored from the registry.
    pub fn subagents(&self) -> Vec<NodeInfo> {
        self.state.borrow().levels.subagents.as_ref().clone()
    }

    /// Classifies `text` the way the runtime will: a chat, a `!` shell line
    /// or a slash command.
    ///
    /// The app owns the slash registry, so a frontend asks it rather than
    /// reading the text itself. A submission is classified once: a message
    /// that was parked and taken back is submitted as it was classified.
    pub fn classify(&self, text: &str) -> Input {
        if let Some(body) = text.trim_start().strip_prefix('/') {
            let (name, args) = body.split_once(char::is_whitespace).unwrap_or((body, ""));
            let state = self.state.borrow();
            if matches!(name, "plugins" | "mode" | "permissions" | "watch")
                || (state.levels.permissions.settings.guard_context()
                    && oven_js::command_source(name).is_some())
                || state.has_bundled_command(name)
                || state
                    .plugins
                    .iter()
                    .any(|p| p.commands.iter().any(|(cmd, _)| cmd == name))
            {
                return Input::Slash {
                    name: name.into(),
                    args: args.trim().into(),
                };
            }
        }
        if let Some(remote) = &self.remote {
            if let Some(shell) = crate::ShellInput::parse(text) {
                return Input::Shell(shell.command().unwrap_or_default().to_owned());
            }
            if let Some(body) = text.trim_start().strip_prefix('/') {
                let (name, args) = body.split_once(char::is_whitespace).unwrap_or((body, ""));
                if remote.slash.iter().any(|(cmd, _)| cmd == name) {
                    return Input::Slash {
                        name: name.into(),
                        args: args.trim().into(),
                    };
                }
            }
        }
        match &self.driver {
            Some(driver) => input::classify(text, &driver.shared.slash),
            None => Input::Chat(text.into()),
        }
    }

    /// Queues an input for the driver: it runs as a turn of its own.
    ///
    /// The input is returned as it was queued, so a frontend draws it the
    /// way the runtime will treat it.
    pub async fn submit(&self, input: Input) -> Result<Input, AppError> {
        let CommandResult::Submitted(queued) = self.apply(Command::Submit { input }).await? else {
            unreachable!("submit returns the accepted input")
        };
        Ok(queued.input)
    }

    pub async fn rewind(&self) -> Result<(), AppError> {
        self.apply(Command::Rewind).await.map(drop)
    }

    /// Cancels `turn_id` if it is still the running turn.
    pub fn cancel(&self, turn_id: TurnId) {
        self.post(Command::Cancel { turn_id });
    }

    /// Aborts a compaction in progress. A second call while it is already
    /// stopping, or a call when nothing is compacting, does nothing.
    pub fn cancel_compaction(&self) {
        if let oven_proto::AppPhase::Compacting { id } = self.state.borrow().levels.phase {
            self.post(Command::CancelCompaction { id });
        }
    }

    /// Returns once the driver has published the mode and will enforce it.
    pub async fn set_mode(&self, mode: AgentMode) -> Result<(), AppError> {
        self.apply(Command::SetMode { mode }).await.map(drop)
    }

    /// Answers the request the running turn is waiting on. `false` when the
    /// request was already closed, or the answer did not fit it.
    pub async fn respond(&self, request_id: UserRequestId, response: UserResponse) -> bool {
        matches!(
            self.apply(Command::Respond {
                request_id,
                response
            })
            .await,
            Ok(CommandResult::Applied)
        )
    }

    pub async fn follow_up_subagent(
        &self,
        id: AgentId,
        prompt: String,
        interrupt: bool,
    ) -> Result<(), AppError> {
        self.apply(Command::FollowUpSubagent {
            id,
            prompt,
            interrupt,
        })
        .await
        .map(drop)
    }

    /// A hidden desktop session can follow child activity without holding control.
    pub async fn set_observing(&self, observing: bool) -> Result<(), AppError> {
        let remote = self.remote.as_ref().ok_or(AppError::ChannelClosed)?;
        remote.request(Action::Observe(observing)).await.map(drop)
    }

    pub fn stop_subagent(&self, id: AgentId) {
        self.post(Command::StopSubagent { id });
    }

    pub fn stop_subagents(&self) {
        self.post(Command::StopSubagents);
    }

    /// Subscribes to the events a frontend can see.
    ///
    /// The event is shared, not copied: a subscriber reads the same event
    /// the bus published, so a stream of text deltas and a tool result cost
    /// one reference count rather than a copy each.
    pub fn subscribe(&self) -> mpsc::UnboundedReceiver<Arc<AppEvent>> {
        let rx = self.subscribers.subscribe();
        if let Some(remote) = &self.remote {
            remote.subscribed.notify_one();
        }
        rx
    }

    /// For a session owner that also maintains an in-flight replay buffer.
    pub fn subscribe_session(&self) -> mpsc::UnboundedReceiver<crate::SessionEvent> {
        self.subscribers.subscribe_session()
    }

    /// Subscribe to a bounded stream for views that may stop draining events.
    /// On `Lagged`, resubscribe before reading [Self::state].
    /// Transient deltas are not replayed. Use [Self::subscribe] for lossless consumers.
    pub fn subscribe_bounded(&self) -> broadcast::Receiver<Arc<AppEvent>> {
        let rx = self.subscribers.subscribe_bounded();
        if let Some(remote) = &self.remote {
            remote.subscribed.notify_one();
        }
        rx
    }

    pub fn slash_commands(&self) -> Vec<(String, String)> {
        if let Some(remote) = &self.remote {
            return remote.slash.as_ref().clone();
        }
        let Some(driver) = &self.driver else {
            return Vec::new();
        };
        let mut commands = driver.shared.slash.commands();
        if self.state.borrow().levels.watch_available {
            commands.push((
                "watch".into(),
                "Watch a file or set a timer. /watch change <file>, after 10m, list or stop <id>"
                    .into(),
            ));
        }
        commands.push((
            "permissions".into(),
            "Inspect or restrict permissions, manage approvals and revoke grants".into(),
        ));
        commands.push((
            "mode".into(),
            "List modes or switch with /mode <name>".into(),
        ));
        commands.push((
            "plugins".into(),
            "List, inspect, enable or disable plugins".into(),
        ));
        let state = self.state.borrow();
        commands.extend(state.bundled_commands.iter().cloned());
        commands.extend(
            state
                .plugins
                .iter()
                .flat_map(|p| p.commands.iter().cloned()),
        );
        commands
    }

    pub fn state(&self) -> AppState {
        self.state.borrow().clone()
    }

    pub fn watch_state(&self) -> watch::Receiver<AppState> {
        self.state.clone()
    }

    pub fn model(&self) -> String {
        self.state.borrow().levels.model.clone()
    }

    /// The same limits used by the session, falling back to directory data
    /// for discovered models that have not yet been selected.
    pub fn model_metadata(&self, slug: &str) -> Option<oven_models::ModelMetadata> {
        let id = oven_llm::ModelId::from(slug);
        if let Some(driver) = &self.driver
            && let Some(info) = driver.shared.router_snapshot().resolve_model(&id)
        {
            return Some(oven_models::ModelMetadata::from_info(info));
        }
        oven_models::snapshot()
            .metadata(id.vendor()?, id.wire_id())
            .cloned()
    }

    /// The active provider as a frontend may see it: the credential stays in
    /// the app layer, so a frontend is told whether one is configured, never
    /// which.
    pub fn provider_view(&self) -> ProviderView {
        self.state.borrow().levels.provider.clone()
    }

    pub fn configured_providers(&self) -> Vec<String> {
        self.state.borrow().levels.configured_providers.clone()
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// What the app noticed while opening the session, if anything.
    ///
    /// A session started in another directory is worth saying out loud: the
    /// paths its conversation names mean something else there.
    pub fn startup_notice(&self) -> Option<&str> {
        self.startup_notice.as_deref()
    }

    pub(crate) fn set_startup_notice(&mut self, notice: Option<String>) {
        self.startup_notice = notice;
    }

    pub fn todos(&self) -> TodoList {
        self.state.borrow().levels.todos.clone()
    }

    pub fn last_turn_usage(&self) -> Usage {
        self.state.borrow().levels.last_turn_usage
    }

    pub fn session_id(&self) -> Option<String> {
        self.state.borrow().levels.session.id.clone()
    }

    /// Update only the named session, even if the user clears the chat concurrently.
    pub async fn rename_session(&self, id: &str, title: Option<String>) -> Result<(), AppError> {
        if let Some(remote) = &self.remote {
            return remote
                .request(Action::Rename {
                    id: id.to_owned(),
                    title,
                })
                .await
                .map(drop);
        }
        let driver = self
            .driver
            .as_ref()
            .ok_or(crate::session::SessionError::ReadOnly)?;
        driver.shared.rename_session(id, title).await?;
        Ok(())
    }

    /// Asks the app something and waits for the answer.
    ///
    /// The answer is read off the event stream by a [`Headless`] client, so
    /// a frontend that wants the same thing builds one instead of writing
    /// the loop again.
    pub async fn prompt(&self, input: impl Into<String>) -> Result<String, AppError> {
        Headless::new(self.clone()).ask(&input.into()).await
    }

    pub(crate) async fn wait_until_idle(&self) {
        let mut state = self.state.clone();
        loop {
            if state.borrow().levels.phase.is_idle() {
                return;
            }
            if state.changed().await.is_err() {
                return;
            }
        }
    }

    /// Applies one protocol command. The single entry a frontend needs: a
    /// transport turns what it received into a [`Command`] and hands it here.
    pub async fn apply(&self, command: Command) -> Result<CommandResult, AppError> {
        // Reject obviously oversized drafts before cloning them into the queue,
        // echoing to observers or sending them through the local transport.
        if let Command::Submit { input }
        | Command::SubmitHeadless { input }
        | Command::Schedule { input, .. } = &command
            && let Some(window) = self.state.borrow().levels.context_window.filter(|w| *w > 0)
        {
            let (text, images) = match input {
                Input::Chat(text) => (text.as_str(), 0),
                Input::Edit { text, images, .. } => {
                    (text.as_str(), images.as_ref().map_or(0, Vec::len))
                }
                Input::Images { text, images } => (text.as_str(), images.len()),
                _ => ("", 0),
            };
            let estimated = InputEstimate::default().with_draft(text, images);
            if estimated > window {
                let message = format!(
                    "Message too long. Estimated input is {estimated} tokens, model window is {window}. Shorten or split the message."
                );
                return Err(Report::new(Code::MessageTooLong, message).into());
            }
        }
        if let Some(remote) = &self.remote {
            if self.is_read_only() {
                return Err(crate::session::SessionError::ReadOnly.into());
            }
            return remote.request(Action::Apply(command)).await;
        }
        let driver = self
            .driver
            .as_ref()
            .ok_or(crate::core::session::SessionError::ReadOnly)?;
        driver.mailbox.request(command).await
    }

    /// Shuts the runtime down and reports how many queued prompts were
    /// dropped without ever running, so a frontend can say so.
    pub async fn shutdown(&self) -> usize {
        if let Some(remote) = &self.remote {
            let _ = remote.request(Action::Detach).await;
            return 0;
        }
        if let Some(driver) = &self.driver {
            driver.shared.shutdown.cancel();
        }
        let join = self
            .join
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(join) = join {
            if self.is_read_only() {
                join.abort();
            }
            let _ = join.await;
        }
        // The runtime has stopped, so nothing else will be published: the
        // trace of the run is whole once its writer has finished.
        let Some(driver) = &self.driver else { return 0 };
        driver.shared.events.finish_trace().await;
        driver.shared.inbox().unsent()
    }
}
