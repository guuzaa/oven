//! Start a local owner, or replace an older one only after it confirms idle shutdown.
use crate::{
    ProtocolMismatch, stop,
    wire::{self, Stream},
};
use anyhow::{Context, Result, bail};
use oven_proto::local::VERSION;
use std::{fs::File, io::ErrorKind, process::Stdio, time::Duration};
use tokio::{
    sync::Mutex,
    time::{sleep, timeout},
};

const LOCK_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_BACKOFF_MS: u64 = 50;

// Desktop and the initial workspace can start at the same time.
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

fn try_lock(name: &str) -> Result<Option<File>> {
    match wire::lock(name) {
        Ok(file) => Ok(Some(file)),
        Err(e)
            if e.downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == ErrorKind::WouldBlock) =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

async fn wait_lock(name: &str) -> Result<File> {
    timeout(LOCK_TIMEOUT, async {
        let mut delay = 1;
        loop {
            if let Some(guard) = try_lock(name)? {
                return Ok(guard);
            }
            sleep(Duration::from_millis(delay)).await;
            delay = (delay * 2).min(MAX_BACKOFF_MS);
        }
    })
    .await
    .context("Timed out waiting for the local Oven server lock")?
}

async fn probe() -> Result<Option<Stream>> {
    match wire::connect().await {
        Ok(socket) => Ok(Some(socket)),
        Err(e)
            if e.downcast_ref::<std::io::Error>().is_some_and(|e| {
                matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused)
            }) =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

// The caller owns both launch locks. A competing starter can win only
// before these locks were acquired, so recheck the endpoint first.
async fn launch() -> Result<Stream> {
    if let Some(socket) = probe().await? {
        return Ok(socket);
    }
    start().await?;
    let mut delay = 1;
    for _ in 0..100 {
        if let Some(socket) = probe().await? {
            return Ok(socket);
        }
        sleep(Duration::from_millis(delay)).await;
        delay = (delay * 2).min(MAX_BACKOFF_MS);
    }
    bail!("could not start the local Oven server")
}

async fn connect() -> Result<Stream> {
    if let Some(socket) = probe().await? {
        return Ok(socket);
    }
    let _local = LAUNCH.lock().await;
    let _guard = wait_lock("launch.lock").await?;
    launch().await
}

async fn check(mut socket: Stream) -> Result<Stream> {
    let version = stop::greeting(&mut socket).await?;
    if version != VERSION {
        return Err(ProtocolMismatch::new(version, false).into());
    }
    Ok(socket)
}

/// Background reconnects must never replace a service on their own.
pub(super) async fn current() -> Result<Stream> {
    check(connect().await?).await
}

pub(super) async fn dial() -> Result<Stream> {
    let mut socket = connect().await?;
    let found = stop::greeting(&mut socket).await?;
    if found == VERSION {
        return Ok(socket);
    }
    let mismatch = ProtocolMismatch::new(found, false);
    if !(2..=4).contains(&found) {
        return Err(mismatch.into());
    }
    if let Ok(_local) = LAUNCH.try_lock()
        && let Some(_owner) = try_lock("launch.lock")?
    {
        // Only this connection saw the old greeting. A timeout, EOF or
        // malformed reply never authorizes replacing the old owner.
        match stop::handoff(socket, found).await {
            Ok(stop::Reply::Stopped) => {}
            Ok(stop::Reply::Busy(_)) => return Err(ProtocolMismatch::new(found, true).into()),
            Ok(stop::Reply::Incompatible) | Err(_) => return Err(mismatch.into()),
        }
        // ACK precedes endpoint cleanup. Acquire and release the old
        // lifetime lock before letting the new child attempt to own it.
        drop(wait_lock("server.lock").await.map_err(|_| mismatch)?);
        return check(launch().await?).await;
    }

    // A concurrent upgrader must not see us as an active client. Wait for
    // its result without ever sending a second Stop on this startup path.
    drop(socket);
    let _local = LAUNCH.lock().await;
    let _guard = wait_lock("launch.lock").await.map_err(|_| mismatch)?;
    let socket = probe().await?.ok_or(mismatch)?;
    check(socket).await
}
