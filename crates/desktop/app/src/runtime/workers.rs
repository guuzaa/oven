use super::{Access, Connection, connect_with, preferences};
use crate::i18n::Locale;
use oven_app::trust::Project;
use std::{path::PathBuf, sync::Mutex, time::SystemTime};
use tokio::{
    runtime::Runtime,
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
};

pub enum Preference {
    Flush,
    Draft(super::drafts::Job),
    General(preferences::General),
    Layout {
        previous: preferences::Layout,
        current: preferences::Layout,
    },
    Language(Option<Locale>),
    Onboarding(preferences::Onboarding),
    Workspace(PathBuf),
    Forget(PathBuf),
    Pins(std::collections::BTreeSet<String>),
}
type Save = (Preference, oneshot::Sender<std::io::Result<()>>);

pub struct Startup {
    pub opening: oneshot::Receiver<Option<Opening>>,
    pub recent: oneshot::Receiver<Vec<PathBuf>>,
    pub history: oneshot::Receiver<anyhow::Result<super::WorkspaceHistory>>,
}

pub struct Opening {
    pub root: PathBuf,
    pub session: Option<(String, SystemTime)>,
    pub connection: Option<PendingConnection>,
}

type PendingConnection = (
    oneshot::Receiver<anyhow::Result<Connection>>,
    oneshot::Receiver<()>,
);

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
                    Preference::Flush => Ok(()),
                    Preference::Draft(job) => job.run().await,
                    Preference::General(general) => preferences::save_general(general).await,
                    Preference::Layout { previous, current } => {
                        preferences::save_layout(previous, current).await
                    }
                    Preference::Onboarding(step) => preferences::save_onboarding(step).await,
                    Preference::Language(lang) => preferences::save_language(lang).await,
                    Preference::Pins(ids) => preferences::save_pins(&ids).await,
                    Preference::Workspace(root) => {
                        super::workspaces::update_recent(root, true).await
                    }
                    Preference::Forget(root) => super::workspaces::update_recent(root, false).await,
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
    // Start the initial session while the platform prepares the native
    // window. The server loads its own catalog before creating the router.
    pub fn startup(
        &self,
        workspace: Option<PathBuf>,
        session: Option<preferences::LastSession>,
        automated: bool,
    ) -> Startup {
        // Publish the folder list independently. A directory with thousands
        // of session files should delay neither the folders nor the session.
        let (folders, recent) = oneshot::channel();
        let (resolved, initial) = oneshot::channel::<Option<PathBuf>>();
        let history = self.read(async move {
            let mut roots = super::recent().await;
            let _ = folders.send(roots.clone());
            if let Ok(Some(root)) = initial.await
                && !roots.contains(&root)
            {
                roots.push(root);
            }
            super::saved(&roots).await
        });
        let (send, opening) = oneshot::channel();
        let mut quit = self.quit.subscribe();
        let job = self.rt.spawn(async move {
            let resolve = async {
                let workspace = workspace.or_else(|| {
                    session
                        .as_ref()
                        .filter(|s| s.root.is_absolute())
                        .map(|s| s.root.clone())
                });
                match workspace {
                    Some(path) if tokio::fs::metadata(&path).await.is_ok_and(|m| m.is_dir()) => {
                        Some(path)
                    }
                    _ => super::startup_workspace().await,
                }
            };
            let root = tokio::select! {
                biased;
                _ = quit.wait_for(|quitting| *quitting) => return,
                root = resolve => root,
            };
            let Some(requested) = root else {
                let _ = send.send(None);
                return;
            };
            let root = tokio::fs::canonicalize(&requested)
                .await
                .unwrap_or_else(|_| requested.clone());
            let _ = resolved.send(Some(root.clone()));
            let session = match session {
                Some(session) if session.root == root => {
                    super::workspaces::existing_session(session.id).await
                }
                _ => None,
            };
            let access = if automated {
                Access::Sandbox
            } else if let Ok(project) = Project::open(&requested)
                && project.path() == root
                && let Ok(Some(_)) = project.decision()
                && let Ok(grant) = project.grant()
            {
                Access::Saved(grant)
            } else {
                let _ = send.send(Some(Opening {
                    root: requested,
                    session,
                    connection: None,
                }));
                return;
            };
            let id = session.as_ref().map(|(id, _)| id.clone());
            let (tx, ready) = oneshot::channel();
            let (finished, done) = oneshot::channel();
            if send
                .send(Some(Opening {
                    root: root.clone(),
                    session,
                    connection: Some((ready, done)),
                }))
                .is_ok()
            {
                connect_with(root, id, quit, tx, !cfg!(test), access).await;
                let _ = finished.send(());
            }
        });
        self.tasks.lock().unwrap().push(job);
        Startup {
            opening,
            recent,
            history,
        }
    }

    pub fn open(
        &self,
        root: PathBuf,
        id: Option<String>,
        prior: Option<oneshot::Receiver<()>>,
        access: Access,
    ) -> PendingConnection {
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
            connect_with(root, id, quit, tx, !cfg!(test), access).await;
            let _ = finished.send(());
        }));
        (rx, done)
    }
    pub fn delete(
        &self,
        id: String,
        prior: Option<oneshot::Receiver<()>>,
    ) -> oneshot::Receiver<anyhow::Result<()>> {
        // A draft already queued for writing must not reappear after deletion.
        let flushed = self.save(Preference::Flush);
        self.background(async move {
            flushed.await??;
            if let Some(done) = prior {
                let _ = done.await;
            }
            let dir = oven_app::dirs::sessions_dir()
                .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
            oven_app::session::delete(&dir, &id).await?;
            Ok(())
        })
    }

    pub fn delete_workspace(
        &self,
        root: PathBuf,
        enabled: Vec<String>,
        shutdown: Vec<oneshot::Receiver<()>>,
    ) -> oneshot::Receiver<anyhow::Result<Vec<String>>> {
        self.background(async move {
            for done in shutdown {
                let _ = done.await;
            }
            let dir = oven_app::dirs::sessions_dir()
                .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
            let deletion = oven_app::session::lock_project_for_deletion(&dir, &root).await?;
            // The scheduler serializes this with launches and persists all pauses together.
            let project = tokio::fs::canonicalize(&root)
                .await
                .unwrap_or_else(|_| root.clone());
            oven_client::schedules(oven_client::schedule::Operation::PauseWorkspace {
                root: project,
                enabled,
            })
            .await?;
            Ok(deletion.delete().await?)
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

    impl Workers {
        pub(crate) fn open_shared(&self, root: PathBuf) -> Opening {
            let (tx, ready) = oneshot::channel();
            let done = self.background(super::super::connect_with(
                root.clone(),
                None,
                self.quit.subscribe(),
                tx,
                true,
                Access::Sandbox,
            ));
            Opening {
                root,
                session: None,
                connection: Some((ready, done)),
            }
        }
    }

    #[test]
    fn shutdown_before_startup_does_not_open_a_session() {
        let workers = Workers::new(Runtime::new().unwrap());
        workers.shutdown();
        let startup = workers.startup(Some(std::env::current_dir().unwrap()), None, false);
        assert!(startup.opening.blocking_recv().is_err());
    }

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
