//! Tokio owns each App, drains bounded events and publishes only the latest frame.
pub mod preferences;
mod projects;
pub mod settings;
mod workers;
use crate::{i18n::Key, model::*};
use oven_app::*;
pub use projects::{ProjectHistory, SavedChat, recent, saved, tools};
use std::{path::PathBuf, time::Duration};
use tokio::sync::{broadcast::error::TryRecvError, mpsc, watch};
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
        Ok(builder.open_session(id.as_deref()).await?)
    }
    .await;
    let app = match result {
        Ok(app) => app,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let mut events = app.subscribe_bounded();
    let mut state = app.watch_state();
    let pending = || {
        app.pending_request()
            .and_then(|(_, event)| Prompt::from_event(event))
    };
    let mut projection = Projection::new(app.state(), pending(), app.startup_notice());
    let (send, mut commands) = mpsc::unbounded_channel();
    let (tx, frames) = watch::channel(projection.snapshot());
    let _ = ready.send(Ok(Connection { send, frames }));
    loop {
        tokio::select! {
            _=quit.changed()=>break,
            _=tx.closed()=>break,
            command=commands.recv()=>{
                let Some(command)=command else{break};
                projection.applied(app.apply(command).await.map_err(|e| e.to_string()));
            }
            result=state.changed()=>if result.is_err(){break},
            event=events.recv()=>match event{
                Ok(e)=>projection.event(&e.kind),
                Err(tokio::sync::broadcast::error::RecvError::Closed)=>break,
                Err(_)=>{events=app.subscribe_bounded();projection.lagged()}
            }
        }
        tokio::time::sleep(Duration::from_millis(16)).await;
        loop {
            match events.try_recv() {
                Ok(e) => projection.event(&e.kind),
                Err(TryRecvError::Lagged(_)) => {
                    events = app.subscribe_bounded();
                    projection.lagged();
                    break;
                }
                Err(_) => break,
            }
        }
        let current = state.borrow_and_update().clone();
        projection.reconcile(&current, pending());
        tx.send_replace(projection.snapshot());
    }
    app.shutdown().await;
}

pub async fn check() -> anyhow::Result<()> {
    let app = AppBuilder::new(std::env::current_dir()?)
        .with_trace_mode(trace::TraceMode::Quiet)
        .open_interactive()
        .await?;
    let mut state = app.watch_state();
    let events = app.subscribe_bounded();
    app.apply(Command::SetMode {
        mode: AgentMode::Plan,
    })
    .await?;
    let changed = state.borrow_and_update().levels.mode == AgentMode::Plan;
    let unsent = app.shutdown().await;
    anyhow::ensure!(
        changed && unsent == 0 && app.session_id().is_none() && app.pending_request().is_none(),
        "unexpected workspace state"
    );
    drop(events);
    println!("Oven · {:?}", tools());
    Ok(())
}

#[cfg(test)]
mod tests;
