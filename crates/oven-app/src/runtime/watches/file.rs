use oven_agent::ProjectGuard;
use oven_host::{GuardedRoot, file_id};
use oven_proto::WatchEvent;
use std::{
    io,
    path::PathBuf,
    time::{Duration, SystemTime},
};

const POLL: Duration = Duration::from_secs(2);
const INVALID: &str = "watch: file unavailable or outside the workspace boundary";

#[derive(Debug, PartialEq, Eq)]
struct Stamp {
    identity: String,
    modified: SystemTime,
    bytes: u64,
}

#[derive(Clone)]
pub(super) struct FileWatch {
    root: PathBuf,
    guard: GuardedRoot,
    project: ProjectGuard,
    path: PathBuf,
}

impl FileWatch {
    pub async fn open(
        root: PathBuf,
        project: ProjectGuard,
        path: PathBuf,
    ) -> Result<Self, &'static str> {
        tokio::task::spawn_blocking(move || {
            let guard = GuardedRoot::new(&root).map_err(|_| INVALID)?;
            Ok(Self {
                root,
                guard,
                project,
                path,
            })
        })
        .await
        .map_err(|_| INVALID)?
    }

    // Check identity on every observation. Opening via the guarded root
    // distinguishes deletion from a replacement link or an inaccessible file.
    fn sample(&self) -> Result<Option<Stamp>, &'static str> {
        if !self.project.current() || !self.guard.still_at(&self.root) {
            return Err("watch: project access changed");
        }
        let file = match self.guard.open(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(INVALID),
        };
        let metadata = file.metadata().map_err(|_| INVALID)?;
        Ok(Some(Stamp {
            identity: file_id(&file).map_err(|_| INVALID)?,
            modified: metadata.modified().map_err(|_| INVALID)?,
            bytes: metadata.len(),
        }))
    }

    async fn observe(&self) -> Result<Option<Stamp>, &'static str> {
        let watch = self.clone();
        tokio::task::spawn_blocking(move || watch.sample())
            .await
            .map_err(|_| INVALID)?
    }

    pub async fn wait(
        &self,
        event: WatchEvent,
        duration: Duration,
        ready: impl FnOnce(),
    ) -> Result<&'static str, &'static str> {
        let start = self.observe().await?;
        if event == WatchEvent::Create && start.is_some() {
            return Err("watch: file already exists");
        }
        if event == WatchEvent::Remove && start.is_none() {
            return Err("watch: file does not exist");
        }
        ready();
        loop {
            tokio::time::sleep(POLL.min(duration / 2)).await;
            let next = self.observe().await?;
            match (&start, &next) {
                (None, Some(_)) => return Ok("created"),
                (Some(_), None) => return Ok("removed"),
                _ if event == WatchEvent::Change && start != next => return Ok("changed"),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::FileWatch;
    use oven_agent::ProjectGuard;
    use std::fs;

    #[tokio::test]
    async fn files_may_appear_or_be_replaced_but_the_root_must_remain_the_same() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("project");
        fs::create_dir(&root).unwrap();
        let path = root.join("report");
        let watch = FileWatch::open(root.clone(), ProjectGuard::default(), "report".into())
            .await
            .unwrap();
        assert_eq!(watch.sample().unwrap(), None);
        fs::write(&path, "a").unwrap();
        let stamp = watch.sample().unwrap();
        fs::write(root.join("new"), "b").unwrap();
        fs::remove_file(&path).unwrap();
        fs::rename(root.join("new"), &path).unwrap();
        assert_ne!(stamp, watch.sample().unwrap());
        fs::rename(&root, tmp.path().join("old")).unwrap();
        fs::create_dir(&root).unwrap();
        assert!(watch.sample().is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn link_swaps_stop_the_watch_instead_of_reporting_deletion() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("project");
        fs::create_dir(&root).unwrap();
        fs::write(tmp.path().join("secret"), "outside").unwrap();
        let watch = FileWatch::open(root.clone(), ProjectGuard::default(), "report".into())
            .await
            .unwrap();
        std::os::unix::fs::symlink("../secret", root.join("report")).unwrap();
        assert!(watch.sample().is_err());
        fs::remove_file(root.join("report")).unwrap();
        fs::hard_link(tmp.path().join("secret"), root.join("report")).unwrap();
        assert!(watch.sample().is_err());
    }
}
