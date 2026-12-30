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

#[cfg(any(windows, test))]
const CONTAINER_UI: &str = "OVEN_MXC_WINDOWS_CONTAINER_UI";

// The owner runs MXC on behalf of the desktop. Keep its environment
// allowlisted, including only an explicit host opt-in for Windows UI.
#[cfg(any(windows, test))]
fn configure_windows_mxc(child: &mut tokio::process::Command, value: Option<&std::ffi::OsStr>) {
    if value == Some(std::ffi::OsStr::new("1")) {
        child.env(CONTAINER_UI, "1");
    }
}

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
        configure_windows_mxc(&mut child, std::env::var_os(CONTAINER_UI).as_deref());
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

enum Intent {
    Existing,
    Start,
    Upgrade,
}

/// History lookups and reconnects cannot start or replace a service.
pub(super) async fn existing() -> Result<Stream> {
    if !wire::checked_entry("sessions")?.try_exists()? {
        bail!("no local Oven server");
    }
    connect(Intent::Existing).await
}

/// Background requests must never replace a service on their own.
pub(super) async fn current() -> Result<Stream> {
    connect(Intent::Start).await
}

pub(super) async fn dial() -> Result<Stream> {
    connect(Intent::Upgrade).await
}

async fn connect(intent: Intent) -> Result<Stream> {
    // Lock before opening the socket. A legacy owner counts even clients
    // which have only read its greeting when deciding whether it can stop.
    let _local = LAUNCH.lock().await;
    let _owner = wait_lock("launch.lock").await?;
    let mut socket = match intent {
        Intent::Existing => wire::connect().await?,
        Intent::Start | Intent::Upgrade => launch().await?,
    };
    let found = stop::greeting(&mut socket).await?;
    if found == VERSION {
        return Ok(socket);
    }
    let mismatch = ProtocolMismatch::new(found, false);
    if !matches!(intent, Intent::Upgrade) || found >= VERSION {
        return Err(mismatch.into());
    }
    // Use this exact connection. A timeout, EOF or malformed reply never
    // authorizes taking over the endpoint. A busy response is final.
    match stop::stop_if_idle(socket, found).await {
        Ok(stop::Reply::Stopped) => {}
        Ok(stop::Reply::Busy(_)) => return Err(ProtocolMismatch::new(found, true).into()),
        Ok(stop::Reply::Incompatible) | Err(_) => return Err(mismatch.into()),
    }
    // ACK precedes endpoint cleanup. Release the lifetime lock before
    // letting the new child acquire it. Never retry Stop on the new peer.
    drop(wait_lock("server.lock").await.map_err(|_| mismatch)?);
    let mut socket = launch().await?;
    let version = stop::greeting(&mut socket).await?;
    if version != VERSION {
        return Err(ProtocolMismatch::new(version, false).into());
    }
    Ok(socket)
}

#[cfg(test)]
mod tests {
    use super::{CONTAINER_UI, configure_windows_mxc};
    use std::ffi::OsStr;
    use tokio::process::Command;

    #[test]
    fn windows_server_forwards_only_an_explicit_container_ui_opt_in() {
        for value in [
            None,
            Some(""),
            Some("0"),
            Some("true"),
            Some(" 1"),
            Some("1"),
        ] {
            let mut child = Command::new("oven");
            child.env_clear();
            configure_windows_mxc(&mut child, value.map(OsStr::new));
            let forwarded = child.as_std().get_envs().collect::<Vec<_>>();
            if value == Some("1") {
                assert_eq!(
                    forwarded,
                    [(OsStr::new(CONTAINER_UI), Some(OsStr::new("1")))]
                );
            } else {
                assert!(forwarded.is_empty(), "{value:?}");
            }
        }
    }
}
