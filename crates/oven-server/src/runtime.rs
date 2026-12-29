//! Each live session owns one executor. Nothing in this module changes
//! process environment or working directory. Idle sessions keep no threads.
use super::{App, AppBuilder, Request, Server};
use anyhow::Result;
use oven_host::environment::{Environment, install};
use oven_proto::local::SessionAccess;
use std::{path::PathBuf, sync::Arc};
use tokio::sync::{mpsc, oneshot};

pub(super) struct Launch {
    pub root: PathBuf,
    pub id: Option<String>,
    pub access: SessionAccess,
    pub env: Environment,
}

impl Launch {
    pub async fn start(self, server: Arc<Server>, rx: mpsc::Receiver<Request>) -> Result<App> {
        let (ready, opened) = oneshot::channel();
        std::thread::Builder::new()
            .name("oven-session".into())
            .spawn(move || {
                let env = Arc::new(self.env);
                install(env.clone());
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .on_thread_start(move || install(env.clone()))
                    .build();
                match rt {
                    Ok(rt) => rt.block_on(run(server, self.root, self.id, self.access, rx, ready)),
                    Err(e) => {
                        let _ = ready.send(Err(e.into()));
                    }
                }
            })?;
        opened.await?
    }
}
async fn open(
    browser: oven_app::browser::BrowserTool,
    server: &Server,
    root: PathBuf,
    id: Option<String>,
    access: SessionAccess,
) -> Result<App> {
    let mut builder = match access.environment {
        Some(environment) => AppBuilder::interactive(root, environment),
        None => AppBuilder::new(root),
    }
    .with_desktop_browser(browser);
    builder.load_config().await?;
    if !access.amnesia {
        builder.load_memory().await;
    }
    // Building the router reads a snapshot once, before it subscribes to updates.
    server
        .catalog_ready
        .clone()
        .wait_for(|ready| *ready)
        .await?;
    Ok(builder.open_session(id.as_deref()).await?)
}
async fn run(
    server: Arc<Server>,
    root: PathBuf,
    id: Option<String>,
    access: SessionAccess,
    rx: mpsc::Receiver<Request>,
    ready: oneshot::Sender<Result<App>>,
) {
    let (tool, host) = oven_app::browser::channel();
    let app = match open(tool, &server, root, id, access).await {
        Ok(app) => app,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let key = app.id();
    if ready.send(Ok(app.clone())).is_err() {
        app.shutdown().await;
        return;
    }
    super::session::run(app, rx, server.directory.clone(), host).await;
    server
        .sessions
        .lock()
        .await
        .retain(|session| session.app.id() != key);
    server.directory.remove(key.0);
    let _ = server.control.send(super::Control::SessionClosed).await;
}
