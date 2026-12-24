//! Separate from the session owner. Only graphical launches acquire this lock.
use crate::{transport::Listener, wire};
use anyhow::{Result, ensure};
use std::{io, path::PathBuf, time::Duration};
use tokio::{
    sync::mpsc,
    time::{sleep, timeout},
};

const ENDPOINT: &str = "desktop";

pub async fn desktop_instance(
    workspace: Option<PathBuf>,
    launches: mpsc::Sender<Option<PathBuf>>,
) -> Result<bool> {
    let server = oven_client::DesktopConnection::connect().await?;
    for _ in 0..100 {
        match wire::lock("desktop.lock") {
            Ok(guard) => {
                let registration = server.register().await?;
                let listener = Listener::bind(ENDPOINT)?;
                tokio::spawn(async move {
                    let _guard = guard;
                    tokio::select! {
                        _ = launches.closed() => {}
                        _ = registration.maintain() => {}
                        _ = listen(listener, &launches) => {}
                    }
                });
                return Ok(true);
            }
            Err(e)
                if e.downcast_ref::<io::Error>()
                    .is_some_and(|e| e.kind() == io::ErrorKind::WouldBlock) => {}
            Err(e) => return Err(e),
        }
        if let Ok(mut stream) = wire::connect_endpoint(ENDPOINT).await {
            wire::send(&mut stream, &workspace).await?;
            ensure!(
                timeout(Duration::from_secs(4), wire::read::<_, bool>(&mut stream)).await??,
                "Desktop rejected launch"
            );
            return Ok(false);
        }
        sleep(Duration::from_millis(30)).await;
    }
    anyhow::bail!("Oven Desktop is already running but is not responding")
}

async fn listen(mut listener: Listener, launches: &mpsc::Sender<Option<PathBuf>>) {
    loop {
        let Ok(mut stream) = listener.accept().await else {
            sleep(Duration::from_millis(100)).await;
            continue;
        };
        let request = async {
            let root: Option<PathBuf> = wire::read(&mut stream).await?;
            ensure!(
                root.as_ref().is_none_or(|p| p.is_absolute() && p.is_dir()),
                "Invalid workspace"
            );
            launches.send(root).await?;
            wire::send(&mut stream, &true).await
        };
        let _ = timeout(Duration::from_secs(2), request).await;
    }
}
