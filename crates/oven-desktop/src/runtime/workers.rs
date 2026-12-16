use super::{Connection, connect, preferences};
use crate::i18n::Locale;
use std::{path::PathBuf, sync::Mutex};
use tokio::{
    runtime::Runtime,
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
};

pub enum Preference {
    General(preferences::General),
    Language(Locale),
    Project(PathBuf),
    Forget(PathBuf),
    Pins(std::collections::BTreeSet<String>),
}
type Save = (Preference, oneshot::Sender<std::io::Result<()>>);

pub struct Workers {
    pub rt: Runtime,
    quit: watch::Sender<bool>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    settings: mpsc::UnboundedSender<Option<Save>>,
}
impl Workers {
    pub fn new(rt: Runtime) -> Self {
        let (settings, mut rx) = mpsc::unbounded_channel::<Option<Save>>();
        // Serialize preference writes and drain them before releasing Tokio.
        let writer = rt.spawn(async move {
            while let Some(Some((change, result))) = rx.recv().await {
                let saved = match change {
                    Preference::General(general) => preferences::save(None, Some(general)).await,
                    Preference::Language(lang) => preferences::save(Some(lang), None).await,
                    Preference::Pins(ids) => preferences::save_pins(&ids).await,
                    Preference::Project(root) => super::projects::update_recent(root, true).await,
                    Preference::Forget(root) => super::projects::update_recent(root, false).await,
                };
                let _ = result.send(saved);
            }
        });
        Self {
            rt,
            quit: watch::channel(false).0,
            tasks: Mutex::new(vec![writer]),
            settings,
        }
    }
    pub fn save(&self, change: Preference) -> oneshot::Receiver<std::io::Result<()>> {
        let (tx, rx) = oneshot::channel();
        let _ = self.settings.send(Some((change, tx)));
        rx
    }
    pub fn open(
        &self,
        root: PathBuf,
        id: Option<String>,
        prior: Option<oneshot::Receiver<()>>,
    ) -> (
        oneshot::Receiver<anyhow::Result<Connection>>,
        oneshot::Receiver<()>,
    ) {
        let (tx, rx) = oneshot::channel();
        let (finished, done) = oneshot::channel();
        let quit = self.quit.subscribe();
        let mut tasks = self.tasks.lock().unwrap();
        tasks.retain(|task| !task.is_finished());
        tasks.push(self.rt.spawn(async move {
            // A recently evicted session can still be releasing its writer.
            if let Some(done) = prior {
                let _ = done.await;
                if *quit.borrow() {
                    return;
                }
            }
            connect(root, id, quit, tx).await;
            let _ = finished.send(());
        }));
        (rx, done)
    }
    pub fn delete(
        &self,
        id: String,
        prior: Option<oneshot::Receiver<()>>,
    ) -> oneshot::Receiver<anyhow::Result<()>> {
        self.background(async move {
            if let Some(done) = prior {
                let _ = done.await;
            }
            let dir = oven_app::dirs::sessions_dir()
                .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
            oven_app::session::delete(&dir, &id).await?;
            Ok(())
        })
    }

    pub fn delete_project(
        &self,
        root: PathBuf,
        shutdown: Vec<oneshot::Receiver<()>>,
    ) -> oneshot::Receiver<anyhow::Result<Vec<String>>> {
        self.background(async move {
            for done in shutdown {
                let _ = done.await;
            }
            let dir = oven_app::dirs::sessions_dir()
                .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
            Ok(oven_app::session::delete_project(&dir, &root).await?)
        })
    }

    // Reads can be abandoned on exit. Writes must outlive their UI receiver.
    pub fn read<T: Send + 'static>(
        &self,
        job: impl Future<Output = T> + Send + 'static,
    ) -> oneshot::Receiver<T> {
        let (tx, rx) = oneshot::channel();
        self.rt.spawn(async move {
            let _ = tx.send(job.await);
        });
        rx
    }

    // Drain file mutations on exit even if the originating window is closed.
    pub fn background<T: Send + 'static>(
        &self,
        job: impl Future<Output = T> + Send + 'static,
    ) -> oneshot::Receiver<T> {
        let (tx, rx) = oneshot::channel();
        let mut tasks = self.tasks.lock().unwrap();
        tasks.retain(|task| !task.is_finished());
        tasks.push(self.rt.spawn(async move {
            let _ = tx.send(job.await);
        }));
        rx
    }

    pub fn shutdown(&self) {
        self.quit.send_replace(true);
        let _ = self.settings.send(None);
        let tasks = std::mem::take(&mut *self.tasks.lock().unwrap());
        self.rt.block_on(async {
            for task in tasks {
                if let Err(e) = task.await {
                    eprintln!("{e}")
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_drains_writes_after_the_window_is_gone() {
        let workers = Workers::new(Runtime::new().unwrap());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("saved");
        let output = path.clone();
        let mut quit = workers.quit.subscribe();
        drop(workers.background(async move {
            quit.changed().await.unwrap();
            tokio::fs::write(output, b"done").await.unwrap();
        }));
        workers.shutdown();
        assert_eq!(std::fs::read(path).unwrap(), b"done");
    }
}
