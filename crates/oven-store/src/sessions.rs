use crate::{Result, database::access, import, legacy, store_root};
use rusqlite::{OptionalExtension, Transaction};
use std::{collections::BTreeMap, path::Path};

const LEGACY_RECENT: &str = "cwd_latest.json";

pub type Map = BTreeMap<String, String>;

fn recent<T>(dir: &Path, read: bool, f: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
    access(
        store_root(dir, "sessions"),
        read.then_some(("recent", "")),
        |tx| {
            if import(tx, "recent", "")? {
                for (root, id) in legacy::<Map>(&dir.join(LEGACY_RECENT))? {
                    tx.execute("INSERT INTO recent_sessions VALUES(?1,?2)", [root, id])?;
                }
            }
            f(tx)
        },
    )
}

pub fn all(dir: &Path) -> Result<Map> {
    let home = store_root(dir, "sessions");
    if !crate::state_path(home).try_exists()? && !dir.join(LEGACY_RECENT).try_exists()? {
        return Ok(Map::new());
    }
    recent(dir, true, |tx| {
        Ok(tx
            .prepare("SELECT root,session FROM recent_sessions")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    })
}

pub fn latest(dir: &Path, root: &str) -> Result<Option<String>> {
    recent(dir, true, |tx| {
        Ok(tx
            .query_row(
                "SELECT session FROM recent_sessions WHERE root=?1",
                [root],
                |r| r.get(0),
            )
            .optional()?)
    })
}

pub fn record(dir: &Path, root: &str, id: &str) -> Result<()> {
    recent(dir, false, |tx| {
        tx.execute(
            "INSERT INTO recent_sessions VALUES(?1,?2)
             ON CONFLICT(root) DO UPDATE SET session=excluded.session
             WHERE session<>excluded.session",
            [root, id],
        )?;
        Ok(())
    })
}

pub fn remove(dir: &Path, id: &str, unlink: impl FnOnce() -> Result<bool>) -> Result<bool> {
    recent(dir, false, |tx| {
        tx.execute("DELETE FROM recent_sessions WHERE session=?1", [id])?;
        tx.execute("DELETE FROM session_plugins WHERE session=?1", [id])?;
        import(tx, "plugins", id)?;
        crate::desktop::import_pins(tx, store_root(dir, "sessions"))?;
        tx.execute("DELETE FROM session_pins WHERE session=?1", [id])?;
        crate::chat::remove(tx, id)?;
        crate::drafts::remove(tx, id)?;
        unlink()
    })
}

fn insert_plugins(tx: &Transaction<'_>, id: &str, plugins: &Map) -> Result<()> {
    for (name, digest) in plugins {
        tx.execute(
            "INSERT INTO session_plugins VALUES(?1,?2,?3)",
            [id, name, digest],
        )?;
    }
    Ok(())
}

pub fn plugins(dir: &Path, id: &str, update: Option<&Map>) -> Result<Map> {
    let home = store_root(dir, "sessions");
    let path = dir.join(format!("{id}.plugins.json"));
    if update.is_none() && !crate::state_path(home).try_exists()? && !path.try_exists()? {
        return Ok(Map::new());
    }
    access(home, update.is_none().then_some(("plugins", id)), |tx| {
        let first = import(tx, "plugins", id)?;
        if let Some(values) = update {
            tx.execute("DELETE FROM session_plugins WHERE session=?1", [id])?;
            insert_plugins(tx, id, values)?;
        } else if first {
            let values = legacy(&path)?;
            insert_plugins(tx, id, &values)?;
        }
        Ok(tx
            .prepare("SELECT plugin,digest FROM session_plugins WHERE session=?1")?
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    })
}
