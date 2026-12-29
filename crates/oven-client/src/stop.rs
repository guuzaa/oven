use crate::wire::{connect, read, send};
use anyhow::{Result, bail};
use oven_proto::local::{Open, VERSION};
use std::time::Duration;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    time::timeout,
};

pub(super) enum Reply {
    Stopped,
    Incompatible,
    Busy(String),
}

// Stop must use the verified connection. A second connection counts as another
// client and the server would refuse to exit.
pub(super) async fn request(mut socket: impl AsyncRead + AsyncWrite + Unpin) -> Result<Reply> {
    if timeout(Duration::from_secs(3), read::<_, u32>(&mut socket)).await?? != VERSION {
        return Ok(Reply::Incompatible);
    }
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

pub async fn stop_server() -> Result<()> {
    match request(connect().await?).await? {
        Reply::Stopped => Ok(()),
        Reply::Incompatible => bail!("incompatible Oven server"),
        Reply::Busy(reason) => bail!(reason),
    }
}

#[cfg(test)]
mod tests {
    use super::{Open, Reply, VERSION, read, request, send};
    use tokio::io::{AsyncReadExt, duplex};

    #[tokio::test]
    async fn incompatible_server_never_receives_a_stop() {
        let (client, mut server) = duplex(256);
        send(&mut server, &(VERSION + 1)).await.unwrap();
        assert!(matches!(
            request(client).await.unwrap(),
            Reply::Incompatible
        ));
        assert_eq!(server.read(&mut [0]).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn a_refusal_is_distinct_from_server_shutdown() {
        for reply in [Ok(()), Err("active client")] {
            let (client, mut server) = duplex(256);
            let (result, ()) = tokio::join!(request(client), async {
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
