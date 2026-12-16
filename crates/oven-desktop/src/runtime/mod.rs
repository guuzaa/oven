//! Tokio owns each App, drains bounded events and publishes only the latest frame.
pub mod environment;
pub mod memory;
pub mod patch;
pub mod preferences;
mod projects;
pub mod settings;
mod workers;
use crate::{i18n::Key, model::*};
use oven_app::*;
pub use projects::{ProjectHistory, SavedChat, recent, saved, startup_project};
use std::{path::PathBuf, time::Duration};
use tokio::sync::{
    broadcast::{Receiver, error::TryRecvError},
    mpsc, watch,
};
pub use workers::{Preference, Workers};

#[derive(Debug)]
pub struct OpenError(pub Key);
impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.0)
    }
}
impl std::error::Error for OpenError {}

pub struct Connection {
    pub memory: std::sync::Arc<oven_mem::MemoryStore>,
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
        let memory = builder.memory_store().expect("memory loaded");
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
    loop {
        tokio::select! {
            _=quit.changed()=>break,
            _=tx.closed()=>break,
            command=commands.recv()=>{
                let Some(command)=command else{break};
                let command=match command{
                    Command::Submit {input:Input::Chat(text)} if text.trim_start().starts_with('/')=>Command::Submit{input:app.classify(&text)},
                    other=>other,
                };
                projection.applied(app.apply(command).await.map_err(|e| e.to_string()));
            }
            result=state.changed()=>if result.is_err(){break},
            event=events.recv()=>match event{
                Ok(e)=>projection.event(&e.kind),
                Err(tokio::sync::broadcast::error::RecvError::Closed)=>break,
                Err(_)=>{events=events.resubscribe();projection.lagged()}
            }
        }
        tokio::time::sleep(Duration::from_millis(16)).await;
        drain_events(&mut events, &mut projection);
        let current = state.borrow_and_update().clone();
        projection.reconcile(&current);
        tx.send_replace(projection.snapshot());
    }
    app.shutdown().await;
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
