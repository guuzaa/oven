use crate::{Result, database::access, import, legacy, state, state_path};
use rusqlite::Transaction;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

pub(crate) fn import_pins(tx: &Transaction<'_>, home: &Path) -> Result<()> {
    if import(tx, "pins", "")? {
        for id in legacy::<BTreeSet<String>>(&home.join("desktop-pins.json"))? {
            tx.execute("INSERT INTO session_pins VALUES(?1)", [id])?;
        }
    }
    Ok(())
}

pub fn pins(home: &Path) -> Result<BTreeSet<String>> {
    if !state_path(home).try_exists()? && !home.join("desktop-pins.json").try_exists()? {
        return Ok(Default::default());
    }
    access(home, Some(("pins", "")), |tx| {
        import_pins(tx, home)?;
        Ok(tx
            .prepare("SELECT session FROM session_pins")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    })
}

pub fn save_pins(home: &Path, ids: &BTreeSet<String>) -> Result<()> {
    state(home, |tx| {
        import_pins(tx, home)?;
        tx.execute("DELETE FROM session_pins", [])?;
        for id in ids {
            tx.execute("INSERT INTO session_pins VALUES(?1)", [id])?;
        }
        Ok(())
    })
}

pub fn projects(home: &Path, change: Option<(PathBuf, bool)>) -> Result<Vec<PathBuf>> {
    let path = home.join("desktop-projects.json");
    if change.is_none() && !state_path(home).try_exists()? && !path.try_exists()? {
        return Ok(vec![]);
    }
    access(home, change.is_none().then_some(("projects", "")), |tx| {
        let first = import(tx, "projects", "")?;
        let mut roots: Vec<PathBuf> = if first {
            legacy(&path)?
        } else {
            tx.prepare("SELECT root FROM desktop_projects ORDER BY position")?
                .query_map([], |r| Ok(PathBuf::from(r.get::<_, String>(0)?)))?
                .collect::<rusqlite::Result<_>>()?
        };
        if first || change.is_some() {
            if let Some((root, remember)) = change {
                roots.retain(|p| p != &root);
                if remember {
                    roots.insert(0, root);
                }
            }
            roots.truncate(12);
            tx.execute("DELETE FROM desktop_projects", [])?;
            for (i, root) in roots.iter().enumerate() {
                let root = root
                    .to_str()
                    .ok_or_else(|| std::io::Error::other("non-UTF8 project path"))?;
                tx.execute(
                    "INSERT OR IGNORE INTO desktop_projects VALUES(?1,?2)",
                    (i as i64, root),
                )?;
            }
        }
        Ok(roots)
    })
}
