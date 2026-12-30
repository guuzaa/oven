//! Tokio owns each App, drains bounded events and publishes only the latest frame.
pub mod drafts;
mod environment;
pub mod files;
pub mod memory;
pub mod patch;
pub mod preferences;
pub mod settings;
pub mod storage;
pub mod update;
mod workers;
mod workspaces;
use crate::{
    i18n::{Key, error::Localized},
    model::*,
};
pub use environment::Access;
use oven_app::*;
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::{
    broadcast::{Receiver, error::TryRecvError},
    mpsc, watch,
};
pub use workers::{Opening, Preference, Startup, Workers};
pub use workspaces::{
    SavedSession, SessionHistory, WorkspaceHistory, recent, saved, startup_workspace,
};

pub struct Rename {
    pub id: String,
    pub title: Option<String>,
    pub result: tokio::sync::oneshot::Sender<anyhow::Result<()>>,
}

impl Rename {
    async fn apply(self, app: &App) {
        let _ = self.result.send(
            app.rename_session(&self.id, self.title)
                .await
                .map_err(Into::into),
        );
    }
}

#[cfg(any(target_os = "macos", windows))]
pub struct BrowserConnection {
    pub enabled: watch::Sender<bool>,
    pub requests: mpsc::Receiver<oven_client::BrowserRequest>,
}

#[cfg(any(target_os = "macos", windows))]
impl BrowserConnection {
    fn channel() -> (oven_client::DesktopBrowser, Self) {
        let (requests, rx) = mpsc::channel(1);
        let (enabled, watch) = watch::channel(false);
        (
            oven_client::DesktopBrowser {
                requests,
                enabled: watch,
            },
            Self {
                enabled,
                requests: rx,
            },
        )
    }
}

pub struct Connection {
    pub access: Access,
    #[cfg(any(target_os = "macos", windows))]
    pub browser: Option<BrowserConnection>,
    pub visible: watch::Sender<bool>,
    pub viewport: watch::Sender<usize>,
    pub rename: mpsc::UnboundedSender<Rename>,
    pub memory: Option<Arc<oven_mem::MemoryStore>>,
    pub retry_writer: Arc<tokio::sync::Notify>,
    pub send: mpsc::UnboundedSender<Command>,
    pub frames: watch::Receiver<Frame>,
}
#[cfg(test)]
async fn connect(
    root: PathBuf,
    id: Option<String>,
    quit: watch::Receiver<bool>,
    ready: tokio::sync::oneshot::Sender<anyhow::Result<Connection>>,
) {
    connect_with(root, id, quit, ready, false, Access::Sandbox).await
}

fn validate_workspace(root: &std::path::Path) -> anyhow::Result<()> {
    anyhow::ensure!(root.is_dir(), Localized(Key::NoDirectory));
    anyhow::ensure!(dirs::sessions_dir().is_some(), Localized(Key::NoStore));
    Ok(())
}

type InitialSession = (
    App,
    Option<Arc<oven_mem::MemoryStore>>,
    Option<(AppBuilder, String)>,
);

struct SessionRoute {
    root: PathBuf,
    requests: Option<oven_client::DesktopBrowser>,
    position: watch::Receiver<usize>,
    access: Access,
}

impl SessionRoute {
    fn new(
        root: PathBuf,
        requests: Option<oven_client::DesktopBrowser>,
        access: Access,
    ) -> (Self, watch::Sender<usize>) {
        let (viewport, position) = watch::channel(0);
        (
            Self {
                root,
                requests,
                position,
                access,
            },
            viewport,
        )
    }

    async fn shared(&self, id: Option<&str>) -> anyhow::Result<App> {
        oven_client::open_paged_interactive(
            &self.root,
            id,
            self.requests.clone(),
            self.position.clone(),
            self.access.environment(&self.root)?,
        )
        .await
    }

    async fn initial(&self, id: Option<&str>, shared: bool) -> anyhow::Result<InitialSession> {
        validate_workspace(&self.root)?;
        if shared {
            return Ok((self.shared(id).await?, None, None));
        }
        let mut builder = AppBuilder::interactive(&self.root, self.access.environment(&self.root)?);
        builder.load_config().await?;
        builder.load_memory().await;
        let app = builder.open_session(id).await?;
        let memory = builder.memory_store();
        let reader = id
            .filter(|_| app.is_read_only())
            .map(|id| (builder, id.to_owned()));
        Ok((app, memory, reader))
    }
}

async fn wait_visible(
    quit: &mut watch::Receiver<bool>,
    tx: &watch::Sender<Frame>,
    visibility: &mut watch::Receiver<bool>,
) -> bool {
    tokio::select! {
        _ = quit.changed() => false,
        _ = tx.closed() => false,
        result = visibility.wait_for(|v| *v) => result.is_ok(),
    }
}

fn subscribe(
    app: &App,
) -> (
    Receiver<Arc<AppEvent>>,
    watch::Receiver<AppState>,
    Projection,
) {
    let events = app.subscribe_bounded();
    let mut state = app.watch_state();
    let initial = state.borrow_and_update().clone();
    (
        events,
        state,
        Projection::new(initial, app.startup_notice()),
    )
}

async fn connect_with(
    root: PathBuf,
    id: Option<String>,
    mut quit: watch::Receiver<bool>,
    ready: tokio::sync::oneshot::Sender<anyhow::Result<Connection>>,
    shared: bool,
    access: Access,
) {
    #[cfg(any(target_os = "macos", windows))]
    let (requests, browser) = BrowserConnection::channel();
    #[cfg(any(target_os = "macos", windows))]
    let requests = Some(requests);
    #[cfg(not(any(target_os = "macos", windows)))]
    let requests = None;
    let (route, viewport) = SessionRoute::new(root, requests, access);
    let (mut app, memory, mut reader) = match route.initial(id.as_deref(), shared).await {
        Ok(app) => app,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let retry_writer = Arc::new(tokio::sync::Notify::new());
    let (mut events, mut state, mut projection) = subscribe(&app);
    let (send, mut commands) = mpsc::unbounded_channel();
    let (rename, mut renames) = mpsc::unbounded_channel::<Rename>();
    let (tx, frames) = watch::channel(projection.snapshot());
    let (visible, mut visibility) = watch::channel(true);
    let _ = ready.send(Ok(Connection {
        access: route.access.clone(),
        #[cfg(any(target_os = "macos", windows))]
        browser: shared.then_some(browser),
        visible,
        viewport,
        rename,
        retry_writer: retry_writer.clone(),
        send,
        frames,
        memory,
    }));
    // Publish the first change after an idle period immediately. During a
    // burst the watch receiver and bounded event queue coalesce the rest.
    // Commands and shutdown must stay responsive even with a frame pending.
    let mut next_frame = tokio::time::Instant::now();
    let mut pending = false;
    let mut observing = false;
    let mut release_requested = false;
    loop {
        tokio::select! {
            _ = quit.changed() => break,
            _ = tx.closed() => break,
            result = visibility.changed(), if app.is_connected() => {
                if result.is_err() { break }
                release_requested = !*visibility.borrow_and_update();
                if !release_requested {
                    if std::mem::take(&mut observing) && let Err(e) = app.set_observing(false).await {
                        projection.open_failed(e);
                        tx.send_replace(projection.snapshot());
                        break;
                    }
                    continue;
                }
                // UI commands and visibility use different channels. A hide
                // must not overtake submissions accepted by the composer.
                flush_requests(&app, &mut projection, &mut commands, &mut renames).await;
                pending = false;
            }
            Some(request) = renames.recv() => {
                request.apply(&app).await;
                pending = false;
            }
            _ = retry_writer.notified(), if reader.is_some() => {
                let Some((builder, id)) = &reader else { continue };
                match builder.try_resume_writer(id).await {
                    Ok(None) => continue,
                    Err(e) => projection.open_failed(e),
                    Ok(Some(writer)) => {
                        // Keep the window's connection and draft. Only the
                        // backend and its subscriptions change ownership.
                        app.shutdown().await;
                        app = writer;
                        reader = None;
                        (events, state, projection) = subscribe(&app);
                    }
                }
                pending = false;
            }
            command = commands.recv() => {
                let Some(command) = command else { break };
                apply_command(&app, &mut projection, command).await;
                pending = false;
            }
            _ = tokio::time::sleep_until(next_frame), if pending => {}
            result = state.changed(), if !pending => {
                if result.is_err() {
                    drain_events(&mut events, &mut projection);
                    projection.disconnected(&state.borrow());
                    tx.send_replace(projection.snapshot());
                    break
                }
                pending = true;
            }
            event = events.recv(), if !pending => {
                match event {
                    Ok(e) => projection.event(&e.kind),
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    Err(_) => {
                        events = events.resubscribe();
                        projection.lagged();
                    }
                }
                pending = true;
            }
        }
        if pending && tokio::time::Instant::now() < next_frame {
            continue;
        }
        drain_events(&mut events, &mut projection);
        projection.reconcile(&state.borrow_and_update());
        let frame = projection.snapshot();
        let release = release_requested && frame.can_detach() && !*visibility.borrow();
        let has_children = !frame.levels.subagents.is_empty();
        tx.send_replace(frame);
        next_frame = tokio::time::Instant::now() + Duration::from_millis(16);
        pending = false;
        if !release {
            continue;
        }
        release_requested = false;
        // Keep completed child conversations in memory without holding control.
        if has_children && app.set_observing(true).await.is_ok() {
            observing = true;
            continue;
        }
        let saved = app.session_id();
        app.shutdown().await;
        if !wait_visible(&mut quit, &tx, &mut visibility).await {
            break;
        }
        match route.shared(saved.as_deref()).await {
            Ok(next) => {
                app = next;
                events = app.subscribe_bounded();
                state = app.watch_state();
                projection.resume(&app);
                tx.send_replace(projection.snapshot());
            }
            Err(e) => {
                projection.open_failed(e);
                tx.send_replace(projection.snapshot());
                break;
            }
        }
    }
    renames.close();
    while let Some(request) = renames.recv().await {
        request.apply(&app).await;
    }
    app.shutdown().await;
}

async fn flush_requests(
    app: &App,
    projection: &mut Projection,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    renames: &mut mpsc::UnboundedReceiver<Rename>,
) {
    while let Ok(command) = commands.try_recv() {
        apply_command(app, projection, command).await;
    }
    while let Ok(request) = renames.try_recv() {
        request.apply(app).await;
    }
}

async fn apply_command(app: &App, projection: &mut Projection, command: Command) {
    let command = classify_command(app, command);
    let result = match command {
        Command::Schedule { .. } => return projection.scheduled(app.apply(command).await),
        Command::Withdraw { id } => withdraw(app, projection, id).await,
        Command::Cancel { .. } | Command::CancelCompaction { .. } => {
            // Cancelling first would let the scheduler start the next prompt.
            // Keep these receipts together with the one desktop stop command.
            let mut failure = None;
            for id in projection.withdrawable(&app.state()) {
                if let Err(error) = withdraw(app, projection, id).await {
                    failure.get_or_insert(error);
                }
            }
            let result = app.apply(command).await;
            failure.map_or(result, Err)
        }
        _ => app.apply(command).await,
    };
    projection.applied(result);
}

async fn withdraw(
    app: &App,
    projection: &mut Projection,
    id: InputId,
) -> Result<CommandResult, AppError> {
    match app.apply(Command::Withdraw { id }).await? {
        CommandResult::Withdrawn(input) => {
            projection.withdrawn(id, input);
            Ok(CommandResult::Applied)
        }
        other => Ok(other),
    }
}

fn classify_command(app: &App, command: Command) -> Command {
    let (text, delivery) = match command {
        Command::Submit {
            input: Input::Chat(text),
        } => (text, None),
        Command::Schedule {
            input: Input::Chat(text),
            delivery,
        } => (text, Some(delivery)),
        other => return other,
    };
    let input = if text.trim_start().starts_with('/') {
        app.classify(&text)
    } else {
        Input::Chat(text)
    };
    // As in the TUI, provider setup and model selection take effect immediately.
    match delivery {
        Some(delivery) if !matches!(&input, Input::Slash { name, .. } if matches!(name.as_str(), "model" | "setup" | "permissions" | "watch")) => {
            Command::Schedule { input, delivery }
        }
        _ => Command::Submit { input },
    }
}

fn drain_events(events: &mut Receiver<Arc<AppEvent>>, projection: &mut Projection) {
    loop {
        match events.try_recv() {
            Ok(e) => projection.event(&e.kind),
            Err(TryRecvError::Lagged(_)) => {
                *events = events.resubscribe();
                projection.lagged();
                break;
            }
            Err(_) => break,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
