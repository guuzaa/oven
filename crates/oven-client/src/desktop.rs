//! A process connection is independent of the directory and session streams.
use super::{Stream, dial, read, retry_handshake, send, startup};
use anyhow::{Context, Result};
use oven_proto::local::Open;
use std::time::Duration;
use tokio::{
    io::AsyncReadExt,
    time::{sleep, timeout},
};

pub struct DesktopConnection(Stream);
pub struct DesktopRegistration(Stream);

impl DesktopConnection {
    /// Wait for the server greeting before electing a primary Desktop. The
    /// server counts this connection while the election is in progress.
    pub async fn connect() -> Result<Self> {
        retry_handshake(dial).await.map(Self)
    }

    /// Only the primary may supply the environment for scheduled tasks.
    pub async fn register(mut self) -> Result<DesktopRegistration> {
        send(&mut self.0, &Open::Desktop).await?;
        send(&mut self.0, &oven_host::environment::capture()).await?;
        timeout(Duration::from_secs(5), read::<_, ()>(&mut self.0))
            .await?
            .context("Desktop registration failed. Check that CLI and Desktop versions match")?;
        Ok(DesktopRegistration(self.0))
    }
}

impl DesktopRegistration {
    async fn reconnect() -> Result<Self> {
        DesktopConnection(retry_handshake(startup::current).await?)
            .register()
            .await
    }

    /// Restore background mode if a new server replaces a crashed one.
    pub async fn maintain(mut self) {
        loop {
            let _ = self.0.read_u8().await;
            self = loop {
                sleep(Duration::from_secs(1)).await;
                match Self::reconnect().await {
                    Ok(next) => break next,
                    Err(error) => eprintln!("Failed to reconnect Desktop: {error}"),
                }
            };
        }
    }
}
