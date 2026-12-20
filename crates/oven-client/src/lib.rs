//! Connect an interactive frontend to the local session owner.
pub mod wire;
use anyhow::{Result, bail, ensure};
use oven_app::{App, AppEventKind, Bridge, Command, CommandResult, HistoryChangeReason, Input};
use oven_proto::local::{Action, Open, Update, VERSION};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    sync::mpsc,
    time::{sleep, timeout},
};
use wire::{Stream, read, send};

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
    #[cfg(unix)]
    {
        // SAFETY: setsid is async-signal-safe and touches no parent memory.
        unsafe {
            child.pre_exec(|| {
                if libc::setsid() < 0 {
                    Err(std::io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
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

async fn dial() -> Result<Stream> {
    let mut launching = None;
    let mut delay = 1;
    for _ in 0..100 {
        if let Ok(mut socket) = wire::connect().await {
            let version: u32 = timeout(Duration::from_secs(3), read(&mut socket)).await??;
            ensure!(
                version == VERSION,
                "incompatible Oven server version {version}"
            );
            return Ok(socket);
        }
        if launching.is_none()
            && let Ok(guard) = wire::lock("launch.lock")
        {
            if wire::connect().await.is_err() {
                start().await?;
                launching = Some(guard);
                continue;
            }
            launching = Some(guard);
        }
        sleep(Duration::from_millis(delay)).await;
        delay = (delay * 2).min(50);
    }
    bail!("could not start the local Oven server")
}

pub async fn open(root: &Path, id: Option<&str>, amnesia: bool) -> Result<App> {
    // Retrying the initial handshake is safe. Never retry an action
    // whose receipt might have been lost.
    for delay in [10, 30, 90, 270] {
        match open_once(root, id, amnesia).await {
            Err(e) if transient(&e) => sleep(Duration::from_millis(delay)).await,
            result => return result,
        }
    }
    open_once(root, id, amnesia).await
}

fn transient(error: &anyhow::Error) -> bool {
    use std::io::ErrorKind;
    error.downcast_ref::<std::io::Error>().is_some_and(|e| {
        matches!(
            e.kind(),
            ErrorKind::UnexpectedEof | ErrorKind::BrokenPipe | ErrorKind::ConnectionReset
        )
    }) || error.to_string() == "session closing, reconnect"
}

async fn open_once(root: &Path, id: Option<&str>, amnesia: bool) -> Result<App> {
    let root = root.canonicalize()?;
    let mut socket = dial().await?;
    send(
        &mut socket,
        &Open::Session {
            root: root.clone(),
            id: id.map(str::to_owned),
            amnesia,
        },
    )
    .await?;
    let mut first = wire::read_update(&mut socket).await?;
    if matches!(first, Update::NeedEnvironment) {
        send(&mut socket, &oven_host::environment::capture()).await?;
        first = wire::read_update(&mut socket).await?;
    }
    if let Update::Error(error) = first {
        bail!(error);
    }
    let Update::Ready {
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
        while let Err(error) = pump(next.0, &mut bridge, next.1, next.2, resumed).await {
            // Resync once with a live runtime. Never send an environment or
            // repeat an unacknowledged call during recovery.
            bridge
                .state
                .send_modify(|s| s.levels.session.read_only = true);
            if !resumed
                && let Ok(Ok((
                    socket,
                    Update::Ready {
                        live, state, seq, ..
                    },
                ))) = timeout(Duration::from_secs(3), resume(&root, &bridge, amnesia)).await
            {
                bridge.state.send_replace(*state);
                bridge.event(AppEventKind::HistoryChanged {
                    reason: HistoryChangeReason::External,
                });
                next = (socket, seq, live);
                resumed = true;
                continue;
            }
            bridge.event(AppEventKind::Error {
                message: format!("Oven connection lost: {error}. Work may have been interrupted. Reopen saved history and check tool results before retrying."),
            });
            break;
        }
    });
    Ok(app)
}

async fn resume(root: &Path, bridge: &Bridge, amnesia: bool) -> Result<(Stream, Update)> {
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
            root: root.to_owned(),
            id: Some(id),
            amnesia,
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
) -> Result<()> {
    let (mut reader, mut writer) = tokio::io::split(socket);
    let (tx, mut incoming) = mpsc::channel(32);
    tokio::spawn(async move {
        loop {
            let msg = tokio::select! {
                _=tx.closed()=>return,
                msg=wire::read_update(&mut reader)=>msg,
            };
            let Ok(msg) = msg else { return };
            if tx.send(msg).await.is_err() {
                return;
            }
        }
    });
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
            call = bridge.calls.recv(), if pending.is_none() => {
                let Some((mut action, reply)) = call else { return Ok(()) };
                if is_exit(&action) {
                    bridge.event(AppEventKind::Exited);
                    let _ = reply.send(Ok(CommandResult::Applied));
                    continue;
                }
                subscribed = true;
                let attachments=match wire::prepare_action(&mut action) {
                    Ok(data)=>data,
                    Err(e)=>{let _=reply.send(Err(e));continue;}
                };
                wire::send_packet(&mut writer, &action, attachments).await?;
                if matches!(action, Action::Detach) {
                    let _ = reply.send(Ok(CommandResult::Applied));
                    return Ok(());
                }
                pending = Some(reply);
            }
            msg = incoming.recv(), if subscribed => match msg {
                Some(Update::Event { seq: next, event }) => {
                    ensure!(next == seq + 1, "session event gap");
                    seq = next;
                    bridge.event(event);
                }
                Some(Update::State { mut state, same_history }) => {
                    if same_history { state.history = bridge.state.borrow().history.clone(); }
                    bridge.state.send_replace(*state);
                }
                Some(Update::Echo(input)) => bridge.event(AppEventKind::InputStarted(input)),
                Some(Update::Reply(result)) => if let Some(reply) = pending.take() {
                    let _ = reply.send(result);
                },
                Some(Update::Closed) => return Ok(()),
                Some(Update::Error(err)) => bail!(err),
                _ => bail!("session disconnected"),
            }
        }
    }
}

pub use oven_proto::local::Summary;

/// Directory subscribers never join a session or hold its controller role.
pub async fn directory(tx: tokio::sync::watch::Sender<Vec<Summary>>) -> Result<()> {
    let mut socket = dial().await?;
    send(&mut socket, &Open::Directory).await?;
    loop {
        tokio::select! {
            _=tx.closed()=>return Ok(()),
            msg=read::<_,Update>(&mut socket)=>{
                let Update::Directory(entries)=msg? else{bail!("invalid session directory")};
                tx.send(entries)?;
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
