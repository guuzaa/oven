use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Sql(#[from] rusqlite::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("{0}: {1}")]
    File(PathBuf, #[source] io::Error),
    #[error("{0}: {1}")]
    Legacy(PathBuf, #[source] serde_json::Error),
    #[error("unsupported Oven database schema {0}")]
    Version(i64),
}
pub type Result<T> = std::result::Result<T, Error>;

pub fn store_root<'a>(dir: &'a Path, conventional: &str) -> &'a Path {
    if dir.ends_with(conventional) {
        dir.parent().unwrap_or(dir)
    } else {
        dir
    }
}

pub fn state_path(home: &Path) -> PathBuf {
    home.join("state.db")
}

pub async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(io::Error::other)?
}

pub(crate) fn open(path: &Path, schema: &str) -> Result<Connection> {
    open_with_timeout(path, schema, Duration::from_secs(2))
}

// Two first opens may both observe version zero. Switching journal mode
// can return BUSY without invoking SQLite's busy handler. Retry only setup,
// before handing the connection to any application transaction.
pub(crate) fn open_with_timeout(
    path: &Path,
    schema: &str,
    timeout: Duration,
) -> Result<Connection> {
    let deadline = Instant::now() + timeout;
    let mut delay = Duration::from_millis(1);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match initialize(path, schema, remaining) {
            Err(Error::Sql(e))
                if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy)
                    && Instant::now() < deadline =>
            {
                std::thread::sleep(delay.min(deadline.saturating_duration_since(Instant::now())));
                delay = (delay * 2).min(Duration::from_millis(25));
            }
            result => return result,
        }
    }
}

fn connect(path: &Path, flags: OpenFlags) -> Result<Connection> {
    // macOS exposes temporary directories via /var -> /private/var.
    // Resolve the directory only. NOFOLLOW still protects the database file.
    #[cfg(unix)]
    let path = path
        .parent()
        .unwrap()
        .canonicalize()?
        .join(path.file_name().unwrap());
    Ok(Connection::open_with_flags(
        path,
        flags | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?)
}

// Optional desktop data must not create a database, migrate it, or wait for writers.
pub(crate) fn state_snapshot<T: Default>(
    home: &Path,
    marker: &str,
    read: impl FnOnce(&Transaction<'_>) -> Result<T>,
) -> Result<T> {
    let path = state_path(home);
    if !path.try_exists()? {
        return Ok(T::default());
    }
    let mut db = connect(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::ZERO)?;
    let tx = db.transaction()?;
    match tx.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? {
        0 => return Ok(T::default()),
        1 => (),
        v => return Err(Error::Version(v)),
    }
    if imported(&tx, marker, "")? {
        read(&tx)
    } else {
        Ok(T::default())
    }
}

fn initialize(path: &Path, schema: &str, timeout: Duration) -> Result<Connection> {
    if !path.try_exists()? {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut options = fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        if let Err(e) = options.open(path)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(e.into());
        }
    }
    let mut db = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    db.busy_timeout(timeout)?;
    db.pragma_update(None, "foreign_keys", true)?;
    let version =
        |db: &Connection| db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0));
    match version(&db)? {
        1 => (),
        0 => {
            db.pragma_update(None, "journal_mode", "WAL")?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            match version(&tx)? {
                0 => {
                    tx.execute_batch(schema)?;
                    tx.pragma_update(None, "user_version", 1)?;
                }
                1 => (),
                v => return Err(Error::Version(v)),
            }
            tx.commit()?;
        }
        v => return Err(Error::Version(v)),
    }
    Ok(db)
}

pub fn state<T>(home: &Path, f: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
    access(home, None, f)
}

// Keep routine reads on a WAL snapshot. Upgrade by starting a fresh transaction
// when migration is needed, then recheck the marker under the writer lock.
pub(crate) fn access<T>(
    home: &Path,
    read: Option<(&str, &str)>,
    f: impl FnOnce(&Transaction<'_>) -> Result<T>,
) -> Result<T> {
    let mut db = open(&state_path(home), include_str!("state.sql"))?;
    if let Some((kind, key)) = read {
        let tx = db.transaction()?;
        if imported(&tx, kind, key)? {
            return f(&tx);
        }
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let result = f(&tx)?;
    tx.commit()?;
    Ok(result)
}

pub(crate) fn imported(tx: &Transaction<'_>, kind: &str, key: &str) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM imported WHERE kind=?1 AND key=?2)",
        [kind, key],
        |r| r.get(0),
    )?)
}

// The marker and imported rows commit together, even for empty or cleared namespaces.
pub fn import(tx: &Transaction<'_>, kind: &str, key: &str) -> Result<bool> {
    if imported(tx, kind, key)? {
        return Ok(false);
    }
    tx.execute("INSERT INTO imported VALUES(?1,?2)", [kind, key])?;
    Ok(true)
}

pub fn legacy<T: serde::de::DeserializeOwned + Default>(path: &Path) -> Result<T> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| Error::Legacy(path.into(), e)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(Error::File(path.into(), e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{desktop, memory::Stats, sessions};
    use tempdir::TempDir;

    #[test]
    fn schedule_schema_is_rechecked_after_another_connection_upgrades() {
        let tmp = TempDir::new("schedule-upgrade").unwrap();
        let path = state_path(tmp.path());
        let mut db = open(&path, include_str!("state.sql")).unwrap();
        db.execute("ALTER TABLE schedule_runs DROP COLUMN finished", [])
            .unwrap();
        assert!(!desktop::has_schedule_finish_time(&db.transaction().unwrap()).unwrap());
        state(tmp.path(), |tx| {
            tx.execute("ALTER TABLE schedule_runs ADD COLUMN finished INTEGER", [])?;
            Ok(())
        })
        .unwrap();
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        assert!(desktop::has_schedule_finish_time(&tx).unwrap());
    }

    #[test]
    fn failed_import_is_retryable_and_deletion_does_not_resurrect_legacy_state() {
        let tmp = TempDir::new("state-import").unwrap();
        let home = tmp.path();
        let dir = home.join("sessions");
        assert!(sessions::all(&dir).unwrap().is_empty());
        assert!(!state_path(home).try_exists().unwrap());
        fs::create_dir(&dir).unwrap();
        let old = dir.join("cwd_latest.json");
        fs::write(&old, "broken").unwrap();
        assert!(matches!(sessions::all(&dir), Err(Error::Legacy(path, _)) if path == old));
        fs::write(&old, r#"{"root":"a","other":"b"}"#).unwrap();
        assert_eq!(sessions::all(&dir).unwrap()["root"], "a");
        fs::write(home.join("desktop-pins.json"), r#"["a","b"]"#).unwrap();
        fs::write(dir.join("a.plugins.json"), r#"{"demo":"old"}"#).unwrap();
        assert_eq!(
            sessions::latest(&dir, "root").unwrap().as_deref(),
            Some("a")
        );
        assert_eq!(sessions::plugins(&dir, "a", None).unwrap()["demo"], "old");
        assert!(
            sessions::remove(&dir, "a", || Err(io::Error::other("failed unlink").into())).is_err()
        );
        assert!(desktop::pins(home).unwrap().contains("a"));
        sessions::remove(&dir, "a", || Ok(true)).unwrap();
        assert_eq!(sessions::latest(&dir, "root").unwrap(), None);
        assert_eq!(
            sessions::all(&dir).unwrap(),
            [("other".into(), "b".into())].into()
        );
        assert!(sessions::plugins(&dir, "a", None).unwrap().is_empty());
        assert_eq!(desktop::pins(home).unwrap(), ["b".to_string()].into());
        assert_eq!(
            fs::read_to_string(old).unwrap(),
            r#"{"root":"a","other":"b"}"#
        );
    }

    #[test]
    fn migrated_reads_use_a_snapshot_while_a_writer_is_open() {
        let tmp = TempDir::new("state-read").unwrap();
        let home = tmp.path();
        assert!(sessions::all(home).unwrap().is_empty());
        assert!(!state_path(home).try_exists().unwrap());
        sessions::record(home, "root", "first").unwrap();
        state(home, |tx| {
            tx.execute("UPDATE recent_sessions SET session='next'", [])?;
            assert_eq!(sessions::all(home)?["root"], "first");
            assert_eq!(sessions::latest(home, "root")?.as_deref(), Some("first"));
            Ok(())
        })
        .unwrap();
        assert_eq!(
            sessions::latest(home, "root").unwrap().as_deref(),
            Some("next")
        );
    }

    #[test]
    fn rejects_newer_state_and_does_not_downgrade_it() {
        let tmp = TempDir::new("state-version").unwrap();
        state(tmp.path(), |tx| {
            tx.pragma_update(None, "user_version", 2)?;
            Ok(())
        })
        .unwrap();
        assert!(matches!(
            state(tmp.path(), |_| Ok(())),
            Err(Error::Version(2))
        ));
    }

    #[test]
    fn concurrent_first_use_preserves_counts_and_pins() {
        let tmp = TempDir::new("state-count").unwrap();
        let db = Stats {
            home: tmp.path().into(),
            scope: "a".into(),
            legacy: [tmp.path().join("stats"), tmp.path().join(".stats")],
        };
        fs::create_dir(&db.legacy[0]).unwrap();
        fs::write(db.legacy[0].join("sys+build.reads"), "7").unwrap();
        fs::write(db.legacy[0].join("sys+build.pin"), "").unwrap();
        let barrier = std::sync::Barrier::new(4);
        let increment = || {
            barrier.wait();
            for i in 0..10 {
                db.update("sys/build", None, Some(i)).unwrap();
            }
        };
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(increment);
            }
        });
        let rows = db.load().unwrap();
        assert_eq!(rows["sys/build"].reads, 47);
        assert!(rows["sys/build"].pinned);
        db.remove("sys/build").unwrap();
        assert!(db.load().unwrap().is_empty());
    }

    #[test]
    fn project_order_and_pins_survive_reopen_and_clear() {
        let tmp = TempDir::new("state-desktop").unwrap();
        let home = tmp.path();
        fs::write(home.join("desktop-projects.json"), r#"["a","项目"]"#).unwrap();
        desktop::projects(home, Some(("项目".into(), true))).unwrap();
        assert_eq!(
            desktop::projects(home, None).unwrap(),
            [PathBuf::from("项目"), "a".into()]
        );
        desktop::projects(home, Some(("a".into(), false))).unwrap();
        assert_eq!(
            desktop::projects(home, None).unwrap(),
            [PathBuf::from("项目")]
        );
        desktop::save_pins(home, &["a".to_owned()].into()).unwrap();
        assert!(desktop::pins(home).unwrap().contains("a"));
        desktop::save_pins(home, &Default::default()).unwrap();
        assert!(desktop::pins(home).unwrap().is_empty());
    }
}
