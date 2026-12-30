//! Connect an interactive frontend to the local session owner.
mod desktop;
mod management;
mod mismatch;
mod startup;
mod stop;
#[cfg(windows)]
pub mod upgrade;
pub use desktop::{DesktopConnection, DesktopRegistration};
pub use management::{ServerActivity, ServerStatus, server_status};
pub use mismatch::ProtocolMismatch;
pub use oven_proto::local::{
    VERSION as SESSION_PROTOCOL, management::VERSION as MANAGEMENT_PROTOCOL,
};
pub use stop::stop_server;
pub mod wire;
use anyhow::{Result, bail, ensure};
use oven_app::{App, AppEventKind, Bridge, Command, CommandResult, HistoryChangeReason, Input};
use oven_proto::local::{Action, Capabilities, Open, ProjectEnvironment, SessionAccess, Update};
use oven_proto::{Code, Report};
use startup::dial;
use std::{path::Path, time::Duration};
use tokio::{
    sync::mpsc,
    time::{sleep, timeout},
};
use wire::{Stream, read, send};

/// Ask an existing command owner without starting a service or sending a path. A v5
/// peer predating this operation may close the socket. That is not a failed
/// isolation check.
pub async fn sandbox_status() -> oven_proto::SandboxStatus {
    use oven_proto::SandboxStatus;
    if oven_host::mxc_unsupported().is_some() {
        return SandboxStatus::Unsupported;
    }
    let check = async {
        let mut io = startup::existing().await?;
        send(&mut io, &Open::SandboxStatus).await?;
        read::<_, SandboxStatus>(&mut io).await
    };
    timeout(Duration::from_secs(25), check)
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default()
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
    let offer = Capabilities {
        browser: browser.is_some(),
    };
    send(
        &mut socket,
        &Open::Session {
            capabilities: Some(offer),
            structured_errors: true,
            root: root.clone(),
            id: id.map(str::to_owned),
            paged: viewport.is_some(),
            desktop: offer.browser || viewport.is_some(),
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
        supports_browser,
        capabilities,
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
        let negotiate = |caps: Option<Capabilities>, browser| {
            offer.intersection(caps.unwrap_or(Capabilities { browser }))
        };
        let mut agreed = negotiate(capabilities, supports_browser);
        let mut next = (socket, seq, live);
        let mut resumed = false;
        while let Err(error) = pump(
            next.0,
            &mut bridge,
            next.1,
            next.2,
            resumed,
            browser.clone().filter(|_| agreed.browser),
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
                        capabilities,
                        ..
                    },
                ))) = timeout(
                    Duration::from_secs(3),
                    resume(&root, &bridge, access, viewport.is_some(), offer),
                )
                .await
            {
                bridge.state.send_replace(*state);
                bridge.event(AppEventKind::HistoryChanged {
                    reason: HistoryChangeReason::External,
                });
                next = (socket, seq, live);
                agreed = negotiate(capabilities, supported);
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
    offer: Capabilities,
) -> Result<(Stream, Update)> {
    let Some(id) = bridge.state.borrow().levels.session.id.clone() else {
        bail!("no active session")
    };
    let mut socket = startup::existing().await?;
    send(
        &mut socket,
        &Open::Session {
            capabilities: Some(offer),
            structured_errors: true,
            root: root.to_owned(),
            id: Some(id),
            paged,
            desktop: offer.browser || paged,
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
    let mut socket = startup::current().await?;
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
    let mut socket = startup::current().await?;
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
    let mut socket = startup::existing().await.ok()?;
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
