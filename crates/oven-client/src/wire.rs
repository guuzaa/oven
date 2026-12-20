//! Private local endpoints and length-delimited JSON. Always read in a
//! dedicated task: cancelling a partially read frame loses synchronization.
use anyhow::{Result, ensure};
use serde::{Serialize, de::DeserializeOwned};
use std::{io, path::PathBuf};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const LIMIT: usize = 64 * 1024 * 1024;
pub const SERVER_ARG: &str = "--oven-session-server";

pub fn directory() -> Result<PathBuf> {
    let dir = oven_app::dirs::config_home()
        .ok_or_else(|| anyhow::anyhow!("missing Oven home"))?
        .join("run");
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = dir.symlink_metadata()?;
        // SAFETY: geteuid has no preconditions.
        ensure!(
            meta.is_dir() && meta.mode() & 0o077 == 0 && meta.uid() == unsafe { libc::geteuid() },
            "Oven run directory must be private"
        );
    }
    Ok(dir)
}
pub async fn send<W: AsyncWrite + Unpin, T: Serialize>(w: &mut W, msg: &T) -> Result<()> {
    let bytes = serde_json::to_vec(msg)?;
    ensure!(bytes.len() <= LIMIT, "session frame too large");
    w.write_u32(bytes.len() as u32).await?;
    w.write_all(&bytes).await?;
    Ok(())
}
pub async fn read<R: AsyncRead + Unpin, T: DeserializeOwned>(r: &mut R) -> Result<T> {
    let size = r.read_u32().await? as usize;
    ensure!(size <= LIMIT, "session frame too large");
    let mut buf = vec![0; size];
    r.read_exact(&mut buf).await?;
    serde_json::from_slice(&buf).map_err(|_| anyhow::anyhow!("invalid session message"))
}

#[cfg(unix)]
pub type Stream = tokio::net::UnixStream;
#[cfg(windows)]
pub type Stream = tokio::net::windows::named_pipe::NamedPipeClient;

pub async fn connect() -> Result<Stream> {
    let path = directory()?.join("sessions");
    #[cfg(unix)]
    {
        Ok(Stream::connect(path).await?)
    }
    #[cfg(windows)]
    {
        Ok(tokio::net::windows::named_pipe::ClientOptions::new()
            .open(std::fs::read_to_string(path)?)?)
    }
}

pub fn lock(name: &str) -> Result<std::fs::File> {
    let file = std::fs::File::options()
        .create(true)
        .write(true)
        .read(true)
        .truncate(false)
        .open(directory()?.join(name))?;
    file.try_lock().map_err(io::Error::from)?;
    Ok(file)
}

mod attachments;
pub(crate) use attachments::{prepare_action, read_update, send_packet};
pub use attachments::{read_action, send_update};
