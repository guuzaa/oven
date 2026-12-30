//! The local session owner. Both binaries can re-exec themselves in this
//! mode, so neither installation needs the other binary on PATH.
mod directory;
mod instance;
mod lifecycle;
mod management;
mod runtime;
mod schedule;
mod session;
mod stream;
mod transport;
use anyhow::{Result, ensure};
use directory::Directory;
pub use instance::desktop_instance;
use lifecycle::Control;
pub use lifecycle::serve;
use oven_app::{App, AppBuilder};
use oven_client::wire::{self, read, send};
use oven_proto::local::{Action, Capabilities, Open, SessionAccess, Update, VERSION};
use oven_proto::{Code, Report};
use session::Request;
use std::{collections::BTreeMap, path::PathBuf, sync::Arc, time::Duration};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio::sync::{Mutex, mpsc, oneshot, watch};
use tokio::time::timeout;

const STALE_DETACH_GRACE: Duration = Duration::from_millis(100);

#[derive(Clone)]
struct Session {
    app: App,
    tx: mpsc::Sender<Request>,
    access: SessionAccess,
}

struct Server {
    control: mpsc::Sender<Control>,
    catalog_ready: watch::Receiver<bool>,
    opening: Mutex<BTreeMap<String, std::sync::Weak<Mutex<()>>>>,
    sessions: Mutex<Vec<Session>>,
    directory: Directory,
}
impl Server {
    async fn schedule(&self, message: schedule::Message) -> Result<()> {
        self.control.send(Control::Schedule(message)).await?;
        Ok(())
    }

    async fn attach<S: AsyncRead + AsyncWrite + Unpin>(
        self: &Arc<Self>,
        io: &mut S,
        root: PathBuf,
        id: Option<String>,
        access: SessionAccess,
        client: u64,
        output: mpsc::Sender<Arc<Update>>,
    ) -> Result<mpsc::Sender<Request>> {
        // Serialize restores of the same ID only. A slow opener (plugins,
        // environment handshake) must not block unrelated sessions.
        let _opening = if let Some(key) = &id {
            let mut map = self.opening.lock().await;
            map.retain(|_, v| v.strong_count() > 0);
            let gate = map
                .get(key)
                .and_then(std::sync::Weak::upgrade)
                .unwrap_or_default();
            map.insert(key.clone(), Arc::downgrade(&gate));
            drop(map);
            Some(gate.lock_owned().await)
        } else {
            None
        };
        let existing = if let Some(key) = &id {
            self.sessions
                .lock()
                .await
                .iter()
                .find(|session| session.app.live_id().as_ref() == Some(key))
                .cloned()
        } else {
            None
        };
        let tx = if let Some(session) = existing {
            ensure!(
                !access.amnesia || session.access.amnesia,
                "Cannot join a session with memory enabled using --amnesia. Open a new session or wait for this runtime to close."
            );
            ensure!(
                session.app.root() == root,
                "this session is open in a different workspace"
            );
            if !session.app.project_current() {
                // Detach acknowledges the write before the old runtime processes
                // Leave. Only a closing writer qualifies for handshake retries.
                let code = if timeout(STALE_DETACH_GRACE, session.tx.closed())
                    .await
                    .is_ok()
                {
                    Code::SessionClosing
                } else {
                    Code::SessionLocked
                };
                return Err(Report::new(
                    code,
                    "Project access changed. Close the old session and reopen the project.",
                )
                .into());
            }
            let profile = session.app.state().levels.permissions.settings.profile;
            ensure!(
                match profile {
                    oven_app::PermissionProfile::Native =>
                        access.environment == Some(oven_app::trust::Environment::Native),
                    oven_app::PermissionProfile::ReadOnly => true,
                    oven_app::PermissionProfile::Limited =>
                        access.environment == Some(oven_app::trust::Environment::Limited),
                    oven_app::PermissionProfile::FilesOnly =>
                        access.environment != Some(oven_app::trust::Environment::ReadOnly),
                    _ => !matches!(
                        access.environment,
                        Some(
                            oven_app::trust::Environment::ReadOnly
                                | oven_app::trust::Environment::Limited
                        )
                    ),
                },
                "The open session uses a different project environment. Reopen it after closing the active clients."
            );
            session.tx
        } else {
            send(io, &Update::NeedEnvironment).await?;
            let env = timeout(
                Duration::from_secs(4),
                read::<_, oven_host::environment::Environment>(io),
            )
            .await??;
            let (tx, rx) = mpsc::channel(64);
            let app = runtime::Launch {
                root,
                id,
                access,
                env,
            }
            .start(self.clone(), rx)
            .await?;
            self.sessions.lock().await.push(Session {
                app,
                tx: tx.clone(),
                access,
            });
            tx
        };
        tx.send(Request::Join(client, output))
            .await
            .map_err(|_| Report::new(Code::SessionClosing, "session closing, reconnect"))?;
        Ok(tx)
    }
    async fn connection<S: AsyncRead + AsyncWrite + Unpin>(
        self: Arc<Self>,
        mut io: S,
        client: u64,
    ) -> Result<()> {
        send(&mut io, &VERSION).await?;
        let open = timeout(Duration::from_secs(5), read::<_, Open>(&mut io)).await??;
        let (root, id, access, paged, desktop, structured_errors, offered) = match open {
            Open::SandboxStatus => {
                let _ = oven_host::probe_mxc().await;
                return send(&mut io, &oven_app::sandbox_status()).await;
            }
            Open::Schedules(op) => {
                let (reply, response) = oneshot::channel();
                self.schedule(schedule::Message::Manage(op, reply)).await?;
                return send(&mut io, &response.await?).await;
            }
            Open::Desktop => {
                let env = timeout(Duration::from_secs(4), read(&mut io)).await??;
                let (ready, registered) = oneshot::channel();
                self.control.send(Control::Desktop(env, ready)).await?;
                registered.await?;
                send(&mut io, &()).await?;
                // The connection represents a running Desktop, even with no windows.
                let _ = io.read_u8().await;
                return Ok(());
            }
            Open::Stop => {
                return send(&mut io, &self.stop_if_idle().await?).await;
            }
            Open::Manage { version } => return self.manage(&mut io, version).await,
            Open::Directory => {
                let (mut entries, mut changes) = self.directory.subscribe();
                loop {
                    send(&mut io, entries.as_ref()).await?;
                    tokio::select! {
                        result = changes.recv() => entries = result?,
                        _ = io.read_u8() => return Ok(()),
                    }
                }
            }
            Open::Session {
                root,
                id,
                access,
                paged,
                desktop,
                structured_errors,
                capabilities,
            } => (
                root,
                id,
                access,
                paged,
                desktop,
                structured_errors,
                capabilities,
            ),
        };
        ensure!(root.is_absolute() && root.is_dir(), "invalid workspace");
        let (output, mut updates) = mpsc::channel(512);
        let tx = match self.attach(&mut io, root, id, access, client, output).await {
            Ok(tx) => tx,
            Err(e) => {
                let report = oven_app::errors::report(e.as_ref(), Code::SessionOpenFailed);
                let update = if structured_errors {
                    Update::Rejected(report)
                } else {
                    Update::Error(report.to_string())
                };
                return send(&mut io, &update).await;
            }
        };
        let agreed = offered.map(|caps| caps.intersection(Capabilities { browser: desktop }));
        let browser = agreed.is_none_or(|caps| caps.browser);
        let (mut reader, mut writer) = tokio::io::split(io);
        let (viewport, mut requests) = watch::channel(0);
        let incoming = async {
            while let Ok(action) = wire::read_action(&mut reader).await {
                if !browser
                    && matches!(action, Action::DesktopBrowser(_) | Action::BrowserReply(..))
                {
                    continue;
                }
                if let Action::HistoryPage(index) = action {
                    viewport.send_replace(index);
                    continue;
                }
                if matches!(action, Action::Detach)
                    || tx
                        .send(Request::Call(client, action, desktop))
                        .await
                        .is_err()
                {
                    break;
                }
            }
        };
        let outgoing = async {
            let mut history = wire::HistorySync::default();
            let mut window = wire::HistoryWindow::default();
            loop {
                let update = tokio::select! {
                    msg = updates.recv() => {
                        let Some(msg) = msg else { break };
                        let mut update = Arc::unwrap_or_clone(msg);
                        if let Update::Ready { supports_browser, capabilities, .. } = &mut update {
                            *supports_browser = browser;
                            *capabilities = agreed;
                        }
                        if !structured_errors && let Update::Rejected(error) = &update {
                            update = Update::Reply(Err(error.to_string()));
                        }
                        if paged { window.project(&mut update); }
                        update
                    }
                    Ok(()) = requests.changed(), if paged => {
                        let Some(update) = window.reveal(*requests.borrow_and_update()) else { continue };
                        update
                    }
                };
                if !matches!(
                    timeout(
                        Duration::from_secs(5),
                        history.send_update(&mut writer, update)
                    )
                    .await,
                    Ok(Ok(()))
                ) {
                    break;
                }
            }
        };
        tokio::select! {_=incoming=>{},_=outgoing=>{}}
        let _ = tx.send(Request::Leave(client)).await;
        Ok(())
    }
}

pub fn init() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == wire::SERVER_ARG)
    {
        // Detach here so the launcher can use posix_spawn without a pre_exec hook.
        #[cfg(unix)]
        // SAFETY: these calls take no pointers. A directly launched process
        // group leader cannot call setsid and already has its own group.
        if unsafe { libc::getpgrp() != libc::getpid() && libc::setsid() < 0 } {
            std::process::exit(1);
        }
        oven_app::log::init_server();
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(anyhow::Error::from)
            .and_then(|rt| rt.block_on(serve()));
        oven_app::log::shutdown();
        std::process::exit(i32::from(result.is_err()));
    }
}
