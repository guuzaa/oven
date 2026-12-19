//! Tokio owns each App, drains bounded events and publishes only the latest frame.
pub mod memory;
pub mod patch;
pub mod preferences;
mod projects;
pub mod settings;
mod workers;
use crate::{i18n::Key, model::*};
use oven_app::*;
pub use projects::{ChatHistory, ProjectHistory, SavedChat, recent, saved, startup_project};
use std::{path::PathBuf, time::Duration};
use tokio::sync::{
    broadcast::{Receiver, error::TryRecvError},
    mpsc, watch,
};
pub use workers::{Opening, Preference, Startup, Workers};

#[derive(Debug)]
pub struct OpenError(pub Key);
impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.0)
    }
}
impl std::error::Error for OpenError {}

pub struct Connection {
    pub memory: Option<std::sync::Arc<oven_mem::MemoryStore>>,
    pub send: mpsc::UnboundedSender<Command>,
    pub frames: watch::Receiver<Frame>,
}
pub async fn connect(
    root: PathBuf,
    id: Option<String>,
    mut quit: watch::Receiver<bool>,
    ready: tokio::sync::oneshot::Sender<anyhow::Result<Connection>>,
) {
    let result = async {
        anyhow::ensure!(root.is_dir(), OpenError(Key::NoDirectory));
        anyhow::ensure!(dirs::sessions_dir().is_some(), OpenError(Key::NoStore));
        let mut builder = AppBuilder::new(root);
        builder.load_config().await?;
        builder.load_memory().await;
        let memory = builder.memory_store();
        Ok((builder.open_session(id.as_deref()).await?, memory))
    }
    .await;
    let (app, memory) = match result {
        Ok(app) => app,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let mut events = app.subscribe_bounded();
    let mut state = app.watch_state();
    let initial = state.borrow_and_update().clone();
    let mut projection = Projection::new(initial, app.startup_notice());
    let (send, mut commands) = mpsc::unbounded_channel();
    let (tx, frames) = watch::channel(projection.snapshot());
    let _ = ready.send(Ok(Connection {
        send,
        frames,
        memory,
    }));
    // Publish the first change after an idle period immediately. During a
    // burst the watch receiver and bounded event queue coalesce the rest.
    // Commands and shutdown must stay responsive even with a frame pending.
    let mut next_frame = tokio::time::Instant::now();
    let mut pending = false;
    loop {
        tokio::select! {
            _ = quit.changed() => break,
            _ = tx.closed() => break,
            command = commands.recv() => {
                let Some(command) = command else { break };
                let command = classify_command(&app, command);
                projection.applied(app.apply(command).await.map_err(|e| e.to_string()));
                pending = false;
            }
            _ = tokio::time::sleep_until(next_frame), if pending => {}
            result = state.changed(), if !pending => {
                if result.is_err() { break }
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
    app.shutdown().await;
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
        Some(delivery) if !matches!(&input, Input::Slash { name, .. } if name == "model" || name == "setup") => {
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
mod tests;
