use super::{Control, Server, read, send};
use anyhow::Result;
use oven_proto::local::{
    VERSION,
    management::{self, Command, Reply},
};
use std::{io, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::oneshot,
    time::timeout,
};

impl Server {
    pub(super) async fn stop_if_idle(&self) -> Result<Result<(), String>> {
        let (reply, response) = oneshot::channel();
        self.control.send(Control::Stop(reply)).await?;
        Ok(response.await?)
    }

    pub(super) async fn manage(
        &self,
        io: &mut (impl AsyncRead + AsyncWrite + Unpin),
        version: u32,
    ) -> Result<()> {
        if version != management::VERSION {
            return send(io, &Reply::Unsupported).await;
        }
        let (reply, response) = oneshot::channel();
        self.control.send(Control::Status(reply)).await?;
        let status = Reply::Status {
            version,
            protocol: VERSION,
            activity: response.await?,
            stop_if_idle: true,
        };
        send(io, &status).await?;
        match timeout(Duration::from_secs(5), read(io)).await? {
            Ok(Command::StopIfIdle) => {
                // Recheck on the lifecycle loop. The status was only a snapshot.
                let reply = match self.stop_if_idle().await? {
                    Ok(()) => Reply::Stopped,
                    Err(_) => Reply::Busy,
                };
                send(io, &reply).await
            }
            Err(e)
                if e.downcast_ref::<io::Error>()
                    .is_some_and(|err| err.kind() == io::ErrorKind::UnexpectedEof) =>
            {
                Ok(())
            }
            Err(e) => Err(e),
        }
    }
}
