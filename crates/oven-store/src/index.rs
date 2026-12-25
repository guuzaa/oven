//! Reconcile derived rows against the filesystem before answering a query.
//! No state database transaction is held while reading JSONL.
use crate::{Result, database::open};
use rusqlite::{Transaction, TransactionBehavior};
use std::{collections::HashMap, fs, io, path::Path, time::UNIX_EPOCH};

const SCHEMA: &str = include_str!("index.sql");

pub fn query<T>(home: &Path, f: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
    let mut db = open(&home.join("index.db"), SCHEMA)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let value = f(&tx)?;
    tx.commit()?;
    Ok(value)
}

pub fn invalidate(home: &Path, kind: &str, id: &str) -> Result<()> {
    if !home.join("index.db").try_exists()? {
        return Ok(());
    }
    query(home, |tx| {
        tx.execute("DELETE FROM sources WHERE kind=?1 AND name=?2", [kind, id])?;
        Ok(())
    })
}

fn stamp(meta: &fs::Metadata) -> io::Result<String> {
    let modified = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    #[cfg(unix)]
    let identity = {
        use std::os::unix::fs::MetadataExt;
        (meta.ino(), meta.ctime(), meta.ctime_nsec())
    };
    #[cfg(not(unix))]
    let identity = meta.created().ok();
    Ok(format!("{}:{modified}:{identity:?}", meta.len()))
}

/// Replace the complete projection of a changed file. This also handles
/// truncation, atomic rewrites, pruning, and an incomplete final line.
pub fn refresh(
    tx: &Transaction<'_>,
    dir: &Path,
    kind: &str,
    mut project: impl FnMut(i64, &str, &Path, &fs::Metadata) -> Result<()>,
) -> Result<()> {
    let mut previous = tx
        .prepare("SELECT name,stamp FROM sources WHERE kind=?1")?
        .query_map([kind], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<HashMap<_, _>>>()?;
    let entries = match fs::read_dir(dir) {
        Ok(entries) => Some(entries),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let mut delete = tx.prepare("DELETE FROM sources WHERE kind=?1 AND name=?2")?;
    let mut insert = tx.prepare("INSERT INTO sources(kind,name,stamp) VALUES(?1,?2,?3)")?;
    for entry in entries.into_iter().flatten() {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_none_or(|s| s != "jsonl") || !entry.file_type()?.is_file() {
            continue;
        }
        let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let meta = entry.metadata()?;
        let current = stamp(&meta)?;
        if let Some(old) = previous.remove(name) {
            if old == current {
                continue;
            }
            delete.execute([kind, name])?;
        }
        insert.execute((kind, name, &current))?;
        project(tx.last_insert_rowid(), name, &path, &meta)?;
        if stamp(&fs::symlink_metadata(&path)?)? != current {
            return Err(io::Error::other("source changed during indexing").into());
        }
    }
    for name in previous.keys() {
        delete.execute([kind, name])?;
    }
    Ok(())
}
