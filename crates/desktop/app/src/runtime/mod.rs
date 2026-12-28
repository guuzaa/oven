//! Tokio owns each App, drains bounded events and publishes only the latest frame.
pub mod drafts;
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
use oven_app::*;
use std::{path::PathBuf, time::Duration};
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
    #[cfg(any(target_os = "macos", windows))]
    pub browser: Option<BrowserConnection>,
    pub visible: watch::Sender<bool>,
    pub viewport: watch::Sender<usize>,
    pub rename: mpsc::UnboundedSender<Rename>,
    pub memory: Option<std::sync::Arc<oven_mem::MemoryStore>>,
    pub retry_writer: std::sync::Arc<tokio::sync::Notify>,
    pub send: mpsc::UnboundedSender<Command>,
    pub frames: watch::Receiver<Frame>,
}
pub async fn connect(
    root: PathBuf,
    id: Option<String>,
    quit: watch::Receiver<bool>,
    ready: tokio::sync::oneshot::Sender<anyhow::Result<Connection>>,
) {
    connect_with(root, id, quit, ready, !cfg!(test)).await
}

fn validate_workspace(root: &std::path::Path) -> anyhow::Result<()> {
    anyhow::ensure!(root.is_dir(), Localized(Key::NoDirectory));
    anyhow::ensure!(dirs::sessions_dir().is_some(), Localized(Key::NoStore));
    Ok(())
}

type InitialSession = (
    App,
    Option<std::sync::Arc<oven_mem::MemoryStore>>,
    Option<(AppBuilder, String)>,
);

async fn open_initial(
    root: &std::path::Path,
    id: Option<&str>,
    shared: bool,
    remote: impl Future<Output = anyhow::Result<App>>,
) -> anyhow::Result<InitialSession> {
    validate_workspace(root)?;
    if shared {
        return Ok((remote.await?, None, None));
    }
    let mut builder = AppBuilder::new(root.to_owned());
    builder.load_config().await?;
    builder.load_memory().await;
    let app = builder.open_session(id).await?;
    let memory = builder.memory_store();
    let reader = id
        .filter(|_| app.is_read_only())
        .map(|id| (builder, id.to_owned()));
    Ok((app, memory, reader))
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

async fn connect_with(
    root: PathBuf,
    id: Option<String>,
    mut quit: watch::Receiver<bool>,
    ready: tokio::sync::oneshot::Sender<anyhow::Result<Connection>>,
    shared: bool,
) {
    #[cfg(any(target_os = "macos", windows))]
    let (requests, browser) = BrowserConnection::channel();
    #[cfg(any(target_os = "macos", windows))]
    let requests = Some(requests);
    #[cfg(not(any(target_os = "macos", windows)))]
    let requests = None;
    let (viewport, position) = watch::channel(0);
    let open_session = async |id: Option<&str>| {
        oven_client::open_paged(&root, id, requests.clone(), position.clone()).await
    };
    let result = open_initial(&root, id.as_deref(), shared, open_session(id.as_deref())).await;
    let (mut app, memory, mut reader) = match result {
        Ok(app) => app,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let retry_writer = std::sync::Arc::new(tokio::sync::Notify::new());
    let mut events = app.subscribe_bounded();
    let mut state = app.watch_state();
    let initial = state.borrow_and_update().clone();
    let mut projection = Projection::new(initial, app.startup_notice());
    let (send, mut commands) = mpsc::unbounded_channel();
    let (rename, mut renames) = mpsc::unbounded_channel::<Rename>();
    let (tx, frames) = watch::channel(projection.snapshot());
    let (visible, mut visibility) = watch::channel(true);
    let _ = ready.send(Ok(Connection {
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
    loop {
        tokio::select! {
            _ = quit.changed() => break,
            _ = tx.closed() => break,
            result = visibility.changed(), if app.is_connected() => {
                if result.is_err() { break }
                let visible = *visibility.borrow_and_update();
                if visible {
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
                drain_events(&mut events, &mut projection);
                projection.reconcile(&state.borrow_and_update());
                tx.send_replace(projection.snapshot());
                // An idle session with no viewers is released by the server.
                // Keep its in-memory child conversations until this tab is evicted.
                if !state.borrow().levels.subagents.is_empty()
                    && app.set_observing(true).await.is_ok()
                {
                    observing = true;
                    continue;
                }
                let saved = app.session_id();
                app.shutdown().await;
                if !wait_visible(&mut quit, &tx, &mut visibility).await { break }
                match open_session(saved.as_deref()).await {
                    Ok(next) => {
                        app = next;
                        events = app.subscribe_bounded();
                        state = app.watch_state();
                        projection.resume(&app);
                        pending = false;
                    }
                    Err(e) => {
                        projection.open_failed(e);
                        tx.send_replace(projection.snapshot());
                        break;
                    }
                }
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
                        events = app.subscribe_bounded();
                        state = app.watch_state();
                        projection = Projection::new(state.borrow_and_update().clone(), app.startup_notice());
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
        let current = state.borrow_and_update().clone();
        projection.reconcile(&current);
        tx.send_replace(projection.snapshot());
        next_frame = tokio::time::Instant::now() + Duration::from_millis(16);
        pending = false;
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
    projection.applied(app.apply(command).await);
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
        Some(delivery) if !matches!(&input, Input::Slash { name, .. } if name == "model" || name == "setup" || name=="permissions") => {
            Command::Schedule { input, delivery }
        }
        _ => Command::Submit { input },
    }
}

fn drain_events(events: &mut Receiver<std::sync::Arc<AppEvent>>, projection: &mut Projection) {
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
