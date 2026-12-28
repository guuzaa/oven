use super::files::plain;
use oven_app::{dirs, trace};
use std::{
    fs::{self, DirEntry},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Sessions,
    Traces,
    Databases,
    Extensions,
    Cache,
    Logs,
    Config,
    Cli,
    Other,
}

impl Category {
    pub const ALL: [Self; 9] = [
        Self::Sessions,
        Self::Traces,
        Self::Databases,
        Self::Extensions,
        Self::Cache,
        Self::Logs,
        Self::Config,
        Self::Cli,
        Self::Other,
    ];

    fn of(relative: &Path) -> Self {
        let mut parts = relative.iter();
        match parts.next().and_then(|name| name.to_str()) {
            Some("sessions") => Self::Sessions,
            Some("traces") => Self::Traces,
            Some(
                "state.db" | "state.db-wal" | "state.db-shm" | "index.db" | "index.db-wal"
                | "index.db-shm",
            ) => Self::Databases,
            Some(
                "memory"
                | "skills"
                | "plugins"
                | "plugin-data"
                | "plugin-descriptions"
                | "plugin-grants"
                | "memory-stats",
            ) => Self::Extensions,
            Some("cache") => Self::Cache,
            Some("logs") => Self::Logs,
            Some("config.toml" | "desktop-layout.toml" | "keybindings.toml")
                if parts.next().is_none() =>
            {
                Self::Config
            }
            Some("bin") if parts.next().is_some() => Self::Cli,
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cleanup {
    CacheAndLogs,
    Runs,
}

impl Cleanup {
    pub const ALL: [Self; 2] = [Self::CacheAndLogs, Self::Runs];
}

#[derive(Default, Clone)]
pub struct Plan {
    pub bytes: u64,
    files: Arc<Vec<Candidate>>,
}

#[derive(Clone)]
struct Candidate {
    relative: PathBuf,
    bytes: u64,
    modified: SystemTime,
}

#[derive(Default)]
pub struct Report {
    pub sizes: [u64; Category::ALL.len()],
    pub plans: [Plan; Cleanup::ALL.len()],
    pub partial: bool,
    pub removed: Option<u64>,
    pub skipped: bool,
}

// Only these exact paths can enter a plan. A run guard also protects against
// legacy writers that lock the data file instead of creating a sidecar.
fn eligible(home: &Path, relative: &Path) -> io::Result<Option<(Cleanup, Option<fs::File>)>> {
    if [
        "cache/models-v1.json",
        "logs/oven.log.1",
        "logs/oven-server.log.1",
    ]
    .iter()
    .any(|name| relative == Path::new(name))
    {
        return Ok(Some((Cleanup::CacheAndLogs, None)));
    }
    if relative.parent() == Some(Path::new("traces/runs")) {
        return Ok(trace::try_lock_temporary(&home.join(relative))?
            .map(|guard| (Cleanup::Runs, Some(guard))));
    }
    Ok(None)
}

impl Candidate {
    fn remove(&self, home: &Path) -> io::Result<bool> {
        for parent in self.relative.ancestors().skip(1) {
            let meta = home.join(parent).symlink_metadata()?;
            if !plain(&meta) || !meta.is_dir() {
                return Ok(false);
            }
        }
        let path = home.join(&self.relative);
        let meta = path.symlink_metadata()?;
        if !plain(&meta)
            || !meta.is_file()
            || meta.len() != self.bytes
            || meta.modified()? != self.modified
        {
            return Ok(false);
        }
        let Some((_kind, _guard)) = eligible(home, &self.relative)? else {
            return Ok(false);
        };
        fs::remove_file(path)?;
        Ok(true)
    }
}

impl Report {
    fn visit(
        &mut self,
        home: &Path,
        entry: DirEntry,
        pending: &mut Vec<PathBuf>,
    ) -> io::Result<()> {
        let meta = entry.metadata()?;
        if !plain(&meta) {
            return Ok(());
        }
        if meta.is_dir() {
            pending.push(entry.path());
            return Ok(());
        }
        if !meta.is_file() {
            return Ok(());
        }
        let path = entry.path();
        let relative = path.strip_prefix(home).map_err(io::Error::other)?;
        let bytes = meta.len();
        self.sizes[Category::of(relative) as usize] += bytes;
        if bytes > 0
            && let Some((kind, _)) = eligible(home, relative)?
        {
            let candidate = Candidate {
                relative: relative.to_owned(),
                bytes,
                modified: meta.modified()?,
            };
            let plan = &mut self.plans[kind as usize];
            Arc::make_mut(&mut plan.files).push(candidate);
            plan.bytes += bytes;
        }
        Ok(())
    }

    fn scan(home: &Path, clean: Option<Plan>) -> io::Result<Self> {
        let mut report = Self::default();
        if let Some(plan) = clean {
            let mut removed = 0;
            for file in plan.files.iter() {
                match file.remove(home) {
                    Ok(true) => removed += file.bytes,
                    Err(e) if e.kind() == ErrorKind::NotFound => {}
                    _ => report.skipped = true,
                }
            }
            report.removed = Some(removed);
        }
        match home.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(report),
            Ok(meta) if plain(&meta) && meta.is_dir() => {}
            Ok(_) => return Err(ErrorKind::InvalidInput.into()),
            Err(e) => return Err(e),
        }
        let mut pending = vec![home.to_path_buf()];
        while let Some(folder) = pending.pop() {
            let dir = match fs::read_dir(&folder) {
                Ok(dir) => dir,
                Err(e) if folder == home => return Err(e),
                Err(e) => {
                    report.partial |= e.kind() != ErrorKind::NotFound;
                    continue;
                }
            };
            for entry in dir {
                let result = entry.and_then(|entry| report.visit(home, entry, &mut pending));
                if result.is_err_and(|e| e.kind() != ErrorKind::NotFound) {
                    report.partial = true;
                }
            }
        }
        Ok(report)
    }
}

pub async fn inspect(clean: Option<Plan>) -> io::Result<Report> {
    tokio::task::spawn_blocking(move || {
        let home = dirs::config_home().ok_or(ErrorKind::NotFound)?;
        Report::scan(&home, clean)
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::{Category, Cleanup, Report};
    use std::fs;
    use std::path::Path;
    use tempfile::tempdir;

    #[test]
    fn storage_recognizes_only_root_settings_and_installed_tools() {
        for (path, expected) in [
            ("config.toml", Category::Config),
            ("desktop-layout.toml", Category::Config),
            ("keybindings.toml", Category::Config),
            ("bin/oven.exe", Category::Cli),
            ("bin/oven", Category::Cli),
            ("plugins/demo/config.toml", Category::Extensions),
            ("sessions/id/bin/oven", Category::Sessions),
            ("custom.toml", Category::Other),
            ("run/config.toml", Category::Other),
        ] {
            assert_eq!(Category::of(Path::new(path)), expected, "{path}");
        }
    }

    #[test]
    fn storage_counts_files_and_only_removes_the_confirmed_group() {
        let root = tempdir().unwrap();
        let home = root.path().join(".oven");
        assert_eq!(
            Report::scan(&home, None).unwrap().sizes.iter().sum::<u64>(),
            0
        );
        assert!(!home.exists());
        for path in [
            "sessions/id/attachment.png",
            "sessions/id.jsonl",
            "traces/id.jsonl",
            "traces/runs/012345abcdef.jsonl",
            "traces/runs/custom.jsonl",
            "state.db",
            "index.db-wal",
            "plugins/a.js",
            "memory/note.md",
            "cache/models-v1.json",
            "cache/updates/1.0.0/oven.zip",
            "cache/other.json",
            "logs/oven.log",
            "logs/oven.log.1",
            "logs/oven-server.log.1",
            "logs/custom.log.1",
            "config.toml",
            "desktop-layout.toml",
            "keybindings.toml",
            "bin/oven",
            "bin/tools/oven.exe",
            ".DS_Store",
        ] {
            let file = home.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, b"x").unwrap();
        }
        let report = Report::scan(&home, None).unwrap();
        assert_eq!(report.sizes, [2, 3, 2, 2, 3, 4, 3, 2, 1]);
        assert!(!report.partial);
        let [cache, runs] = report.plans;
        assert_eq!((cache.bytes, runs.bytes), (3, 1));
        let report = Report::scan(&home, Some(cache)).unwrap();
        assert_eq!(report.removed, Some(3));
        assert_eq!(report.sizes, [2, 3, 2, 2, 2, 2, 3, 2, 1]);
        assert!(home.join("cache/updates/1.0.0/oven.zip").exists());
        assert!(home.join("logs/oven.log").exists());
        let report = Report::scan(&home, Some(runs)).unwrap();
        assert_eq!(report.removed, Some(1));
        assert_eq!(report.sizes[Category::Traces as usize], 2);
        assert_eq!(report.sizes[Category::Config as usize], 3);
        assert_eq!(report.sizes[Category::Cli as usize], 2);
        assert_eq!(report.sizes[Category::Other as usize], 1);
        assert!(home.join("traces/id.jsonl").exists());
        assert!(home.join("traces/runs/custom.jsonl").exists());
        assert!(!report.skipped);
    }

    #[test]
    fn storage_skips_active_new_and_changed_runs() {
        let home = tempdir().unwrap();
        let dir = home.path().join("traces/runs");
        fs::create_dir_all(&dir).unwrap();
        let path = |i| dir.join(format!("{i:012}.jsonl"));
        for i in 0..4 {
            fs::write(path(i), b"x").unwrap();
        }
        fs::write(path(0).with_extension("lock"), b"").unwrap();
        let guard = fs::File::options()
            .read(true)
            .write(true)
            .open(path(1))
            .unwrap();
        guard.try_lock().unwrap();
        let report = Report::scan(home.path(), None).unwrap();
        let plan = report.plans[Cleanup::Runs as usize].clone();
        assert_eq!(plan.bytes, 2);
        drop(guard);
        fs::write(path(2).with_extension("lock"), b"").unwrap();
        fs::write(path(3), b"changed").unwrap();
        fs::write(path(4), b"new").unwrap();
        let report = Report::scan(home.path(), Some(plan)).unwrap();
        assert!(report.skipped);
        assert_eq!(report.removed, Some(0));
        for i in 0..5 {
            assert!(path(i).exists());
        }
    }

    #[cfg(unix)]
    #[test]
    fn storage_ignores_links_including_a_replaced_parent() {
        use std::os::unix::fs::symlink;
        let home = tempdir().unwrap();
        let outside = tempdir().unwrap();
        let cache = home.path().join("cache");
        fs::create_dir(&cache).unwrap();
        fs::write(cache.join("models-v1.json"), b"safe").unwrap();
        symlink(outside.path(), home.path().join("sessions")).unwrap();
        symlink(cache.join("models-v1.json"), home.path().join("file")).unwrap();
        let report = Report::scan(home.path(), None).unwrap();
        assert_eq!(report.sizes.iter().sum::<u64>(), 4);
        let dest = outside.path().join("models-v1.json");
        fs::rename(cache.join("models-v1.json"), &dest).unwrap();
        fs::remove_dir(&cache).unwrap();
        symlink(outside.path(), cache).unwrap();
        let [plan, _] = report.plans;
        let report = Report::scan(home.path(), Some(plan)).unwrap();
        assert!(report.skipped);
        assert_eq!(report.sizes.iter().sum::<u64>(), 0);
        assert_eq!(fs::read(dest).unwrap(), b"safe");
    }
}
