use super::{Connection, connect, preferences};
use crate::i18n::Locale;
use std::{path::PathBuf, sync::Mutex};
use tokio::{
    runtime::Runtime,
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
};

pub enum Preference {
    Language(Locale),
    Project(PathBuf),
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
                    Preference::Language(lang) => preferences::save(lang).await,
                    Preference::Project(root) => super::projects::remember(root).await,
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
    ) -> oneshot::Receiver<anyhow::Result<Connection>> {
        let (tx, rx) = oneshot::channel();
        self.tasks.lock().unwrap().push(self.rt.spawn(connect(
            root,
            id,
            self.quit.subscribe(),
            tx,
        )));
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
