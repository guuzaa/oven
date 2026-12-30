use crate::{
    stop::{self, Peer},
    wire::{connect, read, send},
};
use anyhow::{Result, bail};
pub use oven_proto::local::management::ServerActivity;
use oven_proto::local::{
    Open, VERSION,
    management::{self, Command, Reply},
};
use std::time::Duration;
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader},
    time::timeout,
};

#[derive(Debug, PartialEq, Eq)]
pub struct ServerStatus {
    pub protocol: u32,
    /// A numeric greeting alone does not prove that the service is idle.
    pub activity: Option<ServerActivity>,
}

// None means a pre-management server closed before returning even one byte.
// A malformed or partial reply is never permission to try a legacy stop.
async fn negotiate(
    socket: &mut (impl AsyncRead + AsyncWrite + Unpin),
    protocol: u32,
) -> Result<Option<Reply>> {
    let version = management::VERSION;
    timeout(Duration::from_secs(5), async {
        send(socket, &Open::Manage { version }).await?;
        let mut reader = BufReader::with_capacity(1, socket);
        if reader.fill_buf().await?.is_empty() {
            return Ok(None);
        }
        match read(&mut reader).await? {
            reply @ Reply::Status {
                version: accepted,
                protocol: peer,
                ..
            } if accepted == version && peer == protocol => Ok(Some(reply)),
            Reply::Unsupported => Ok(Some(Reply::Unsupported)),
            _ => bail!("invalid Oven management greeting"),
        }
    })
    .await?
}

/// Inspect the existing endpoint without starting a service or joining a session.
pub async fn server_status() -> Result<ServerStatus> {
    let mut socket = connect().await?;
    let protocol = stop::greeting(&mut socket).await?;
    let activity = if protocol >= 5
        && let Some(Reply::Status { activity, .. }) = negotiate(&mut socket, protocol).await?
    {
        Some(activity)
    } else {
        None
    };
    Ok(ServerStatus { protocol, activity })
}

pub(super) async fn stop(
    mut socket: impl AsyncRead + AsyncWrite + Unpin,
    protocol: u32,
) -> Result<stop::Reply> {
    match negotiate(&mut socket, protocol).await? {
        Some(Reply::Status {
            stop_if_idle: true, ..
        }) => {}
        None if protocol == 5 && protocol == VERSION => {
            // Pre-management v5 rejected Manage without a reply. Recheck the
            // new connection's greeting before using the original atomic Stop.
            drop(socket);
            return stop::request(connect().await?, Peer::Current).await;
        }
        _ => return Ok(stop::Reply::Incompatible),
    }
    timeout(Duration::from_secs(5), async {
        send(&mut socket, &Command::StopIfIdle).await?;
        match read(&mut socket).await? {
            Reply::Stopped => Ok(stop::Reply::Stopped),
            Reply::Busy => Ok(stop::Reply::Busy(
                "Quit Desktop and all TUI clients and finish active tasks first".into(),
            )),
            _ => bail!("invalid Oven management acknowledgement"),
        }
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::{Command, Reply, VERSION, read, send, stop};
    use serde_json::{Value, json};
    use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex};

    #[tokio::test]
    async fn stop_requires_a_matching_management_greeting_and_an_explicit_capability() {
        let protocol = VERSION + 1;
        let status = json!({"Status":{
            "version":1, "protocol":protocol,
            "activity":{"clients":0,"sessions":0,"running_schedules":0}
        }});
        let mut wrong = status.clone();
        wrong["Status"]["stop_if_idle"] = Value::Bool(true);
        wrong["Status"]["version"] = json!(2);
        let mut mismatch = wrong.clone();
        mismatch["Status"]["version"] = json!(1);
        mismatch["Status"]["protocol"] = json!(VERSION);
        for greeting in [
            json!("Unsupported"),
            json!("Stopped"),
            status,
            wrong,
            mismatch,
        ] {
            let (client, mut server) = duplex(512);
            let (result, ()) = tokio::join!(stop(client, protocol), async {
                assert_eq!(
                    read::<_, Value>(&mut server).await.unwrap(),
                    json!({"Manage":{"version":1}})
                );
                send(&mut server, &greeting).await.unwrap();
                assert_eq!(server.read(&mut [0]).await.unwrap(), 0);
            });
            assert!(matches!(result, Err(_) | Ok(stop::Reply::Incompatible)));
        }
    }

    #[tokio::test]
    async fn management_v1_stops_across_session_versions_only_after_ack() {
        let protocol = VERSION + 1;
        for reply in [Some(Reply::Busy), Some(Reply::Stopped), None] {
            let (client, mut server) = duplex(512);
            let (result, ()) = tokio::join!(stop(client, protocol), async {
                assert_eq!(
                    read::<_, Value>(&mut server).await.unwrap(),
                    json!({"Manage":{"version":1}})
                );
                let status = Reply::Status {
                    version: 1,
                    protocol,
                    activity: Default::default(),
                    stop_if_idle: true,
                };
                send(&mut server, &status).await.unwrap();
                assert_eq!(
                    read::<_, Command>(&mut server).await.unwrap(),
                    Command::StopIfIdle
                );
                if let Some(value) = &reply {
                    send(&mut server, value).await.unwrap();
                }
                server.shutdown().await.unwrap();
                assert_eq!(server.read(&mut [0]).await.unwrap(), 0);
            });
            match reply {
                Some(Reply::Busy) => assert!(matches!(result, Ok(stop::Reply::Busy(_)))),
                Some(Reply::Stopped) => assert!(matches!(result, Ok(stop::Reply::Stopped))),
                _ => assert!(result.is_err()),
            }
        }
    }
}
