//! Connect an interactive frontend to the local session owner.
mod desktop;
mod stop;
#[cfg(windows)]
pub mod upgrade;
pub use desktop::{DesktopConnection, DesktopRegistration};
pub use stop::stop_server;
pub mod wire;
use anyhow::{Result, bail, ensure};
use oven_app::{App, AppEventKind, Bridge, Command, CommandResult, HistoryChangeReason, Input};
use oven_proto::local::{Action, Open, ProjectEnvironment, SessionAccess, Update, VERSION};
use oven_proto::{Code, Report};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    sync::{Mutex, mpsc},
    time::{sleep, timeout},
};
use wire::{Stream, read, send};

// A desktop directory subscription and the initial project can race to launch.
static LAUNCH: Mutex<()> = Mutex::const_new(());

async fn start() -> Result<()> {
    let mut child = tokio::process::Command::new(std::env::current_exe()?);
    child
        .arg(wire::SERVER_ARG)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .current_dir(wire::directory()?)
        .env_clear();
    for key in [
        "PATH",
        "SHELL",
        "LANG",
        "HOME",
        "USERPROFILE",
        "USER",
        "TMPDIR",
        "TMP",
        "TEMP",
        "SYSTEMROOT",
        "WINDIR",
        "LOCALAPPDATA",
        "APPDATA",
        "COMSPEC",
    ] {
        if let Some(v) = std::env::var_os(key) {
            child.env(key, v);
        }
    }
    #[cfg(windows)]
    {
        child.creation_flags(0x08000000 | 0x00000200);
    }
    let mut process = child.spawn()?;
    let mut ready = process.stdout.take().expect("piped stdout");
    tokio::spawn(async move {
        let _ = process.wait().await;
    });
    // Avoid exponential backoff on the normal cold path. The endpoint,
    // not this notification, is authoritative if another starter won.
    use tokio::io::AsyncReadExt;
    let _ = timeout(Duration::from_secs(4), ready.read_u8()).await;
    Ok(())
}

async fn launch_or_wait() -> Result<Stream> {
    let _local = LAUNCH.lock().await;
    let mut launching = None;
    let mut delay = 1;
    for _ in 0..100 {
        if launching.is_none()
            && let Ok(guard) = wire::lock("launch.lock")
        {
            if let Ok(socket) = wire::connect().await {
                return Ok(socket);
            }
            start().await?;
            launching = Some(guard);
        }
        if let Ok(socket) = wire::connect().await {
            return Ok(socket);
        }
        sleep(Duration::from_millis(delay)).await;
        delay = (delay * 2).min(50);
    }
    bail!("could not start the local Oven server")
}

async fn dial() -> Result<Stream> {
    let mut socket = match wire::connect().await {
        Ok(socket) => socket,
        Err(_) => launch_or_wait().await?,
    };
    let version: u32 = timeout(Duration::from_secs(3), read(&mut socket)).await??;
    ensure!(
        version == VERSION,
        "Detected incompatible Oven server protocol v{version} (expected v{VERSION}). Finish active turns, quit all Oven clients, then reopen with matching CLI and Desktop versions."
    );
    Ok(socket)
}

pub async fn open(root: &Path, id: Option<&str>, amnesia: bool) -> Result<App> {
    connect_session(
        root,
        id,
        SessionAccess {
            amnesia,
            environment: None,
        },
        None,
        None,
    )
    .await
}

pub async fn open_interactive(
    root: &Path,
    id: Option<&str>,
    amnesia: bool,
    environment: ProjectEnvironment,
) -> Result<App> {
    connect_session(
        root,
        id,
        SessionAccess {
            amnesia,
            environment: Some(environment),
        },
        None,
        None,
    )
    .await
}

#[derive(Clone)]
pub struct DesktopBrowser {
    pub enabled: tokio::sync::watch::Receiver<bool>,
    pub requests: mpsc::Sender<BrowserRequest>,
}

pub struct BrowserRequest {
    pub action: oven_proto::browser::BrowserAction,
    pub reply: tokio::sync::oneshot::Sender<oven_proto::browser::BrowserResult>,
}

pub async fn open_desktop(root: &Path, id: Option<&str>, browser: DesktopBrowser) -> Result<App> {
    connect_session(root, id, SessionAccess::default(), Some(browser), None).await
}

type Viewport = tokio::sync::watch::Receiver<usize>;

pub async fn open_paged(
    root: &Path,
    id: Option<&str>,
    browser: Option<DesktopBrowser>,
    viewport: Viewport,
) -> Result<App> {
    connect_session(root, id, SessionAccess::default(), browser, Some(viewport)).await
}

pub async fn open_paged_interactive(
    root: &Path,
    id: Option<&str>,
    browser: Option<DesktopBrowser>,
    viewport: Viewport,
    environment: ProjectEnvironment,
) -> Result<App> {
    connect_session(
        root,
        id,
        SessionAccess {
            environment: Some(environment),
            amnesia: false,
        },
        browser,
        Some(viewport),
    )
    .await
}

async fn connect_session(
    root: &Path,
    id: Option<&str>,
    access: SessionAccess,
    browser: Option<DesktopBrowser>,
    viewport: Option<Viewport>,
) -> Result<App> {
    retry_handshake(|| open_once(root, id, access, browser.clone(), viewport.clone())).await
}

async fn retry_handshake<T, F: Future<Output = Result<T>>>(
    mut attempt: impl FnMut() -> F,
) -> Result<T> {
    // Retrying the initial handshake is safe. Never retry an action
    // whose receipt might have been lost.
    for delay in [10, 30, 90, 270] {
        match attempt().await {
            Err(e) if transient(&e) => sleep(Duration::from_millis(delay)).await,
            result => return result,
        }
    }
    attempt().await
}

fn transient(error: &anyhow::Error) -> bool {
    use std::io::ErrorKind;
    error.downcast_ref::<std::io::Error>().is_some_and(|e| {
        matches!(
            e.kind(),
            ErrorKind::UnexpectedEof | ErrorKind::BrokenPipe | ErrorKind::ConnectionReset
        )
    }) || error
        .downcast_ref::<Report>()
        .is_some_and(|r| r.code() == Code::SessionClosing)
}

#[test]
fn only_typed_session_closure_retries_open() {
    assert!(transient(
        &Report::new(Code::SessionClosing, "different text").into()
    ));
    assert!(!transient(
        &Report::new(Code::SessionLocked, "session closing, reconnect").into()
    ));
    assert!(!transient(&anyhow::anyhow!("session closing, reconnect")));
}

async fn open_once(
    root: &Path,
    id: Option<&str>,
    access: SessionAccess,
    browser: Option<DesktopBrowser>,
    viewport: Option<Viewport>,
) -> Result<App> {
    let root = root.canonicalize()?;
    let mut socket = dial().await?;
    send(
        &mut socket,
        &Open::Session {
            structured_errors: true,
            root: root.clone(),
            id: id.map(str::to_owned),
            paged: viewport.is_some(),
            desktop: browser.is_some() || viewport.is_some(),
            access,
        },
    )
    .await?;
    let mut first = wire::read_update(&mut socket).await?;
    if matches!(first, Update::NeedEnvironment) {
        send(&mut socket, &oven_host::environment::capture()).await?;
        first = wire::read_update(&mut socket).await?;
    }
    match first {
        Update::Error(_) => return Err(Report::unclassified().into()),
        Update::Rejected(error) => return Err(error.into()),
        _ => {}
    }
    let Update::Ready {
        mut supports_browser,
        live,
        state,
        notice,
        slash,
        seq,
    } = first
    else {
        bail!("no session snapshot")
    };
    let (app, mut bridge) = App::connected(root.clone(), *state, notice, slash);
    tokio::spawn(async move {
        let mut next = (socket, seq, live);
        let mut resumed = false;
        while let Err(error) = pump(
            next.0,
            &mut bridge,
            next.1,
            next.2,
            resumed,
            browser.clone().filter(|_| supports_browser),
            viewport.clone(),
        )
        .await
        {
            // Resync once with a live runtime. Never send an environment or
            // repeat an unacknowledged call during recovery.
            bridge
                .state
                .send_modify(|s| s.levels.session.read_only = true);
            if !resumed
                && let Ok(Ok((
                    socket,
                    Update::Ready {
                        live,
                        state,
                        seq,
                        supports_browser: supported,
                        ..
                    },
                ))) = timeout(
                    Duration::from_secs(3),
                    resume(
                        &root,
                        &bridge,
                        access,
                        viewport.is_some(),
                        browser.is_some() || viewport.is_some(),
                    ),
                )
                .await
            {
                bridge.state.send_replace(*state);
                bridge.event(AppEventKind::HistoryChanged {
                    reason: HistoryChangeReason::External,
                });
                next = (socket, seq, live);
                supports_browser = supported;
                resumed = true;
                continue;
            }
            let message = format!(
                "Oven connection lost: {error}. Work may have been interrupted. Reopen saved history and check tool results before retrying."
            );
            bridge.event(
                oven_app::AppEvent::reported(Report::new(Code::ConnectionLost, message)).kind,
            );
            break;
        }
    });
    Ok(app)
}

async fn resume(
    root: &Path,
    bridge: &Bridge,
    access: SessionAccess,
    paged: bool,
    desktop: bool,
) -> Result<(Stream, Update)> {
    let Some(id) = bridge.state.borrow().levels.session.id.clone() else {
        bail!("no active session")
    };
    let mut socket = wire::connect().await?;
    ensure!(
        read::<_, u32>(&mut socket).await? == VERSION,
        "server changed"
    );
    send(
        &mut socket,
        &Open::Session {
            structured_errors: true,
            root: root.to_owned(),
            id: Some(id),
            paged,
            desktop,
            access,
        },
    )
    .await?;
    let update = wire::read_update(&mut socket).await?;
    Ok((socket, update))
}

fn is_exit(action: &Action) -> bool {
    let Action::Apply(Command::Submit { input } | Command::Schedule { input, .. }) = action else {
        return false;
    };
    matches!(input, Input::Slash{name,..} if name=="exit")
}

async fn pump(
    socket: Stream,
    bridge: &mut Bridge,
    mut seq: u64,
    mut live: Vec<AppEventKind>,
    mut subscribed: bool,
    mut browser: Option<DesktopBrowser>,
    mut viewport: Option<Viewport>,
) -> Result<()> {
    let (mut reader, mut writer) = tokio::io::split(socket);
    let (tx, mut incoming) = mpsc::channel(32);
    let mut history = wire::HistorySync::from_state(&bridge.state.borrow());
    tokio::spawn(async move {
        loop {
            let msg = tokio::select! {
                _=tx.closed()=>return,
                msg=history.read_update(&mut reader)=>msg,
            };
            let Ok(msg) = msg else { return };
            if tx.send(msg).await.is_err() {
                return;
            }
        }
    });
    if let Some(endpoint) = &mut browser {
        let enabled = *endpoint.enabled.borrow_and_update();
        send(&mut writer, &Action::DesktopBrowser(enabled)).await?;
    }
    let mut action_id = 0;
    let mut result: Option<tokio::sync::oneshot::Receiver<oven_proto::browser::BrowserResult>> =
        None;
    let mut pending = None;
    loop {
        if subscribed {
            for event in live.drain(..) {
                bridge.event(event);
            }
        }
        tokio::select! {
            biased;
            _ = bridge.subscribed.notified(), if !subscribed => subscribed = true,
            changed = async { viewport.as_mut().unwrap().changed().await }, if viewport.is_some() => {
                if changed.is_err() {
                    viewport = None;
                    continue;
                }
                let index = *viewport.as_mut().unwrap().borrow_and_update();
                // An older server ignores the opt-in and always sends full rows.
                if bridge.state.borrow().deferred_history.binary_search(&index).is_ok() {
                    send(&mut writer, &Action::HistoryPage(index)).await?;
                }
            }
            changed = async { browser.as_mut().unwrap().enabled.changed().await }, if browser.is_some() => {
                let enabled = match changed {
                    Ok(()) => *browser.as_mut().unwrap().enabled.borrow_and_update(),
                    Err(_) => { browser = None; false }
                };
                if !enabled { result = None; }
                send(&mut writer,&Action::DesktopBrowser(enabled)).await?;
            }
            call = bridge.calls.recv(), if pending.is_none() => {
                let Some((mut action, reply)) = call else { return Ok(()) };
                if is_exit(&action) {
                    bridge.event(AppEventKind::Exited);
                    let _ = reply.send(Ok(CommandResult::Applied));
                    continue;
                }
                subscribed = true;
                let packet=match wire::prepare_action(&mut action) {
                    Ok(data)=>data,
                    Err(e)=>{let _=reply.send(Err(e));continue;}
                };
                wire::send_packet(&mut writer, packet).await?;
                if matches!(action, Action::Detach) {
                    let _ = reply.send(Ok(CommandResult::Applied));
                    return Ok(());
                }
                pending = Some(reply);
            }
            response = async { result.as_mut().unwrap().await }, if result.is_some() => {
                result = None;
                send(&mut writer, &Action::BrowserReply(action_id,response.unwrap_or_else(|_|Err("Desktop cancelled browser request".into())))).await?;
            }
            msg = incoming.recv(), if subscribed => match msg {
                Some(Update::Browser(seq,action)) => {
                    let Some(browser) = &browser else { continue };
                    if !*browser.enabled.borrow() { continue; }
                    let (reply,rx) = tokio::sync::oneshot::channel();
                    action_id = seq;
                    result = Some(rx);
                    let _ = browser.requests.try_send(BrowserRequest{action,reply});
                }
                Some(Update::CancelBrowser(seq)) => if seq == action_id {result = None;},
                Some(Update::Event { seq: next, event }) => {
                    ensure!(next == seq + 1, "session event gap");
                    seq = next;
                    bridge.event(event);
                }
                Some(Update::State { mut state, same_history }) => {
                    if same_history {
                        let previous = bridge.state.borrow();
                        state.history = previous.history.clone();
                        state.turn_changes=previous.turn_changes.clone();
                        state.deferred_history = previous.deferred_history.clone();
                    }
                    bridge.state.send_replace(*state);
                }
                Some(Update::HistoryPage { history, deferred, .. }) => {
                    bridge.state.send_modify(|state| {
                        state.history = history;
                        state.deferred_history = deferred;
                    });
                }
                Some(Update::Echo(input)) => bridge.event(AppEventKind::InputStarted(input)),
                Some(Update::Reply(result)) => if let Some(reply) = pending.take() {
                    let _ = reply.send(result.map_err(|_| Report::unclassified()));
                },
                Some(Update::Rejected(error)) => {
                    let Some(reply) = pending.take() else { return Err(error.into()) };
                    let _ = reply.send(Err(error));
                },
                Some(Update::Closed) => return Ok(()),
                Some(Update::Error(_)) => return Err(Report::unclassified().into()),
                _ => bail!("session disconnected"),
            }
        }
    }
}

pub use oven_proto::local::{Summary, TurnEnd};

pub use oven_proto::schedule;

pub async fn schedules(operation: schedule::Operation) -> Result<Vec<schedule::Schedule>> {
    let mut socket = dial().await?;
    send(&mut socket, &Open::Schedules(operation)).await?;
    timeout(
        Duration::from_secs(10),
        read::<_, schedule::Response>(&mut socket),
    )
    .await??
    .map_err(anyhow::Error::msg)
}

/// Directory subscribers never join a session or hold its controller role.
pub async fn directory(tx: mpsc::Sender<Vec<Summary>>) -> Result<()> {
    let mut socket = dial().await?;
    send(&mut socket, &Open::Directory).await?;
    loop {
        tokio::select! {
            _=tx.closed()=>return Ok(()),
            msg=read::<_,Update>(&mut socket)=>{
                let Update::Directory(entries)=msg? else{bail!("invalid session directory")};
                tx.send(entries).await?;
            }
        }
    }
}

pub async fn latest(root: &Path) -> Option<String> {
    timeout(Duration::from_secs(2), active_session(root))
        .await
        .ok()
        .flatten()
}
async fn active_session(root: &Path) -> Option<String> {
    let mut socket = wire::connect().await.ok()?;
    let version: u32 = read(&mut socket).await.ok()?;
    if version != VERSION {
        return None;
    }
    send(&mut socket, &Open::Directory).await.ok()?;
    let Update::Directory(entries) = read(&mut socket).await.ok()? else {
        return None;
    };
    let root = root.canonicalize().ok()?;
    entries
        .into_iter()
        .rev()
        .find(|s| s.root == root && s.active)
        .map(|s| s.id)
}
