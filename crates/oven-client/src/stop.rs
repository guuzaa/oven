use crate::{
    management,
    wire::{connect, read, send},
};
use anyhow::{Result, bail};
use oven_proto::local::{Open, VERSION};
use std::{io, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    time::timeout,
};

pub(super) enum Reply {
    Stopped,
    Incompatible,
    Busy(String),
}

pub(super) enum Peer {
    Current,
    #[cfg(any(windows, test))]
    VerifiedInstall,
}

pub(super) async fn greeting(socket: &mut (impl AsyncRead + Unpin)) -> Result<u32> {
    timeout(Duration::from_secs(3), read(socket)).await?
}

// Stop must use the verified connection. A second connection counts as another
// client and the server would refuse to exit.
pub(super) async fn request(
    mut socket: impl AsyncRead + AsyncWrite + Unpin,
    peer: Peer,
) -> Result<Reply> {
    let version = greeting(&mut socket).await?;
    match (version, peer) {
        (VERSION, _) => {}
        // 0.4.4 has the same Stop exchange and busy checks. Only Windows
        // Setup may use it after verifying the owner of this exact pipe.
        #[cfg(any(windows, test))]
        (4, Peer::VerifiedInstall) => {}
        _ => return Ok(Reply::Incompatible),
    }
    exchange(socket).await
}

async fn exchange(mut socket: impl AsyncRead + AsyncWrite + Unpin) -> Result<Reply> {
    send(&mut socket, &Open::Stop).await?;
    let reply = timeout(
        Duration::from_secs(5),
        read::<_, Result<(), String>>(&mut socket),
    )
    .await??;
    Ok(match reply {
        Ok(()) => Reply::Stopped,
        Err(reason) => Reply::Busy(reason),
    })
}

/// Dial has already read the greeting. These releases use the same atomic
/// idle check. Older v2 implementations close without acknowledging Stop.
async fn handoff(socket: impl AsyncRead + AsyncWrite + Unpin, version: u32) -> Result<Reply> {
    if !matches!(version, 2..=4) {
        return Ok(Reply::Incompatible);
    }
    match exchange(socket).await {
        Err(error)
            if version == 2
                && error.downcast_ref::<io::Error>().is_some_and(|e| {
                    matches!(
                        e.kind(),
                        io::ErrorKind::UnexpectedEof
                            | io::ErrorKind::BrokenPipe
                            | io::ErrorKind::ConnectionReset
                    )
                }) =>
        {
            Ok(Reply::Incompatible)
        }
        other => other,
    }
}

pub(super) async fn stop_if_idle(
    socket: impl AsyncRead + AsyncWrite + Unpin,
    version: u32,
) -> Result<Reply> {
    if version < 5 {
        handoff(socket, version).await
    } else {
        management::stop(socket, version).await
    }
}

pub async fn stop_server() -> Result<()> {
    let mut socket = connect().await?;
    let version = greeting(&mut socket).await?;
    match stop_if_idle(socket, version).await? {
        Reply::Stopped => Ok(()),
        Reply::Incompatible => bail!("incompatible Oven server"),
        Reply::Busy(reason) => bail!(reason),
    }
}

#[cfg(test)]
mod tests {
    use super::{Open, Peer, Reply, VERSION, handoff, read, request, send};
    use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex};

    #[tokio::test]
    async fn legacy_handoff_requires_a_known_version_and_an_acknowledgement() {
        for version in [0, 1, VERSION, VERSION + 1] {
            let (client, mut server) = duplex(128);
            assert!(matches!(
                handoff(client, version).await.unwrap(),
                Reply::Incompatible
            ));
            assert_eq!(server.read(&mut [0]).await.unwrap(), 0);
        }
        for version in 2..=4 {
            for ack in [None, Some(Ok(())), Some(Err("active client"))] {
                let (client, mut server) = duplex(128);
                let (result, ()) = tokio::join!(handoff(client, version), async move {
                    assert!(matches!(read(&mut server).await.unwrap(), Open::Stop));
                    if let Some(reply) = ack {
                        send(&mut server, &reply).await.unwrap();
                    }
                });
                match ack {
                    None if version == 2 => assert!(matches!(result, Ok(Reply::Incompatible))),
                    None => assert!(result.is_err()),
                    Some(Ok(())) => assert!(matches!(result, Ok(Reply::Stopped))),
                    Some(Err(_)) => assert!(matches!(result, Ok(Reply::Busy(_)))),
                }
            }
        }
    }

    #[tokio::test]
    async fn incompatible_server_never_receives_a_stop() {
        for (version, peer) in [
            (4, Peer::Current),
            (VERSION + 1, Peer::Current),
            (3, Peer::VerifiedInstall),
            (VERSION + 1, Peer::VerifiedInstall),
        ] {
            let (client, mut server) = duplex(256);
            send(&mut server, &version).await.unwrap();
            assert!(matches!(
                request(client, peer).await.unwrap(),
                Reply::Incompatible
            ));
            assert_eq!(server.read(&mut [0]).await.unwrap(), 0);
        }
    }

    #[tokio::test]
    async fn verified_installer_understands_the_0_4_4_stop_exchange() {
        // Pin the release framing independently of the current Open enum.
        const BUSY: &str = "Quit Desktop and all TUI clients and finish active tasks first";
        for (response, busy) in [
            (format!(r#"{{"Err":"{BUSY}"}}"#), true),
            (r#"{"Ok":null}"#.to_owned(), false),
        ] {
            let (client, mut server) = duplex(256);
            let (result, ()) = tokio::join!(request(client, Peer::VerifiedInstall), async {
                server.write_all(&[0, 0, 0, 1, b'4']).await.unwrap();
                let mut frame = [0; 10];
                server.read_exact(&mut frame).await.unwrap();
                assert_eq!(&frame, b"\0\0\0\x06\"Stop\"");
                server.write_u32(response.len() as u32).await.unwrap();
                server.write_all(response.as_bytes()).await.unwrap();
                assert_eq!(server.read(&mut [0]).await.unwrap(), 0);
            });
            match result.unwrap() {
                Reply::Stopped => assert!(!busy),
                Reply::Busy(reason) => assert!(busy && reason == BUSY),
                Reply::Incompatible => panic!("the 0.4.4 stop protocol is compatible"),
            }
        }
    }

    #[tokio::test]
    async fn a_refusal_is_distinct_from_server_shutdown() {
        for reply in [Ok(()), Err("active client")] {
            for peer in [Peer::Current, Peer::VerifiedInstall] {
                let (client, mut server) = duplex(256);
                let (result, ()) = tokio::join!(request(client, peer), async {
                    send(&mut server, &VERSION).await.unwrap();
                    assert!(matches!(read(&mut server).await.unwrap(), Open::Stop));
                    send(&mut server, &reply).await.unwrap();
                });
                match result.unwrap() {
                    Reply::Stopped => assert_eq!(reply, Ok(())),
                    Reply::Busy(reason) => assert_eq!(reply, Err(reason.as_str())),
                    Reply::Incompatible => panic!("the test peer used the current protocol"),
                }
            }
        }
    }
}
