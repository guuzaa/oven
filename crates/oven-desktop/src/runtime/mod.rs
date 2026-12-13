//! Tokio owns each App, drains bounded events and publishes only the latest frame.
pub mod preferences;
mod projects;
pub mod settings;
mod workers;
use crate::{i18n::Key, model::*};
use oven_app::*;
pub use projects::{ProjectHistory, recent, saved, tools};
use std::{path::PathBuf, sync::Arc, time::Duration};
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
    let initial = app.state();
    let mut frame = Frame {
        history: Arc::new(History::read(&initial)),
        levels: initial.levels,
        pending: app
            .pending_request()
            .and_then(|(_, event)| Prompt::from_event(event)),
        cancelled: false,
        live: String::new(),
        progress: Key::Running.into(),
        error: app.startup_notice().map(|s| s.to_owned().into()),
        notice: None,
    };
    let (send, mut commands) = mpsc::unbounded_channel();
    let (tx, frames) = watch::channel(frame.clone());
    let _ = ready.send(Ok(Connection { send, frames }));
    // The runtime persists completed steps. Keep any interrupted delta in
    // this window, outside the model context and the JSONL history.
    let mut interrupted: Vec<(usize, Arc<Row>)> = vec![];
    let mut published = initial.history;
    let mut submitted = None;
    loop {
        tokio::select! {
            _=quit.changed()=>break,
            _=tx.closed()=>break,
            command=commands.recv()=>{
                let Some(command)=command else{break};
                frame.error=None;
                if let Command::Submit{input:Input::Chat(text)}=&command{
                    submitted=Some(text.clone());
                }
                match app.apply(command).await {
                    Err(e)=>frame.error=Some(e.to_string().into()),
                    Ok(CommandResult::Refused)=>frame.error=Some(Key::Expired.into()),
                    _=>{}
                }
            }
            result=state.changed()=>if result.is_err(){break},
            event=events.recv()=>match event{
                Ok(e)=>frame.event(&e.kind),
                Err(tokio::sync::broadcast::error::RecvError::Closed)=>break,
                Err(_)=>{events=app.subscribe_bounded();frame.live.clear()}
            }
        }
        tokio::time::sleep(Duration::from_millis(16)).await;
        loop {
            match events.try_recv() {
                Ok(e) => frame.event(&e.kind),
                Err(TryRecvError::Lagged(_)) => {
                    events = app.subscribe_bounded();
                    frame.live.clear();
                    break;
                }
                Err(_) => break,
            }
        }
        let current = state.borrow_and_update().clone();
        if current.levels.phase.is_active()
            && let Some(text) = submitted.take()
        {
            let mut rows = frame.history.rows.clone();
            rows.push(Arc::new(Row::new(RowKind::User, text)));
            frame.history = Arc::new(History {
                rows,
                files: frame.history.files.clone(),
            });
        }
        if current.levels.phase.is_idle() {
            submitted = None;
            if current.levels.session.id != frame.levels.session.id
                && frame.levels.session.id.is_some()
            {
                interrupted.clear()
            }
            // A mode, notice, or model update should not reformat a long transcript.
            let changed = frame.levels.phase.is_active()
                || frame.cancelled
                || published.len() != current.history.len()
                || published
                    .iter()
                    .zip(&current.history)
                    .any(|(a, b)| !Arc::ptr_eq(a, b));
            if changed {
                let mut history = History::read(&current);
                published = current.history;
                if frame.cancelled && !frame.live.is_empty() {
                    let row = Row::new(RowKind::Stopped, std::mem::take(&mut frame.live));
                    interrupted.push((history.rows.len(), Arc::new(row)));
                }
                frame.cancelled = false;
                for (at, row) in interrupted.iter().rev() {
                    if *at <= history.rows.len() {
                        history.rows.insert(*at, row.clone())
                    }
                }
                frame.history = Arc::new(history);
            }
            frame.live.clear();
            frame.progress = Key::Running.into();
        }
        frame.levels = current.levels;
        frame.pending = app
            .pending_request()
            .and_then(|(_, event)| Prompt::from_event(event));
        tx.send_replace(frame.clone());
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
