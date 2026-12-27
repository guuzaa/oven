//! Local composer snapshots. An unsent side question belongs to the source
//! session until the first message creates a session of its own.
use crate::{
    Result,
    chat::Anchor,
    database::{imported, state_snapshot},
    import, state,
};
use rusqlite::{OptionalExtension, Transaction, params};
use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

const MARKER: &str = "desktop-drafts-v1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub root: PathBuf,
    pub session: Option<String>,
    pub origin: Option<Arc<Anchor>>,
}

#[derive(Default)]
pub struct Snapshot {
    pub payload: Option<Vec<u8>>,
    pub sides: Vec<Arc<Anchor>>,
}

fn path(root: &Path) -> Result<&str> {
    root.to_str()
        .ok_or_else(|| io::Error::other("non-UTF8 project path").into())
}

impl Key {
    fn slot(&self) -> Result<(&str, &str, String)> {
        let (owner, origin) = match (&self.session, &self.origin) {
            (Some(id), _) => (id.as_str(), String::new()),
            (None, Some(anchor)) => (anchor.session.as_str(), serde_json::to_string(anchor)?),
            _ => ("", String::new()),
        };
        Ok((path(&self.root)?, owner, origin))
    }

    pub fn load(&self, home: &Path) -> Result<Snapshot> {
        let (root, owner, origin) = self.slot()?;
        const DRAFT: &str = "SELECT payload FROM desktop_drafts
            WHERE root=?1 AND owner=?2 AND origin=?3";
        const SIDES: &str = "SELECT origin FROM desktop_drafts
            WHERE root=?1 AND owner=?2 AND origin<>''";
        let read = |tx: &Transaction<'_>| {
            let payload = tx
                .query_row(DRAFT, params![root, owner, origin], |r| r.get(0))
                .optional()?;
            let mut sides = Vec::new();
            if self.session.is_some() {
                let mut query = tx.prepare(SIDES)?;
                for row in query.query_map([root, owner], |r| r.get::<_, String>(0))? {
                    sides.push(serde_json::from_str(&row?)?);
                }
            }
            Ok(Snapshot { payload, sides })
        };
        crate::chat::read_snapshot(
            Some(std::time::Instant::now() + std::time::Duration::from_secs(1)),
            || state_snapshot(home, MARKER, read),
        )
    }

    pub fn save(&self, home: &Path, payload: Option<&[u8]>) -> Result<()> {
        let (root, owner, origin) = self.slot()?;
        state(home, |tx| {
            if import(tx, MARKER, "")? {
                tx.execute_batch("CREATE TABLE desktop_drafts(
                    root TEXT NOT NULL, owner TEXT NOT NULL, origin TEXT NOT NULL, payload BLOB NOT NULL,
                    PRIMARY KEY(root,owner,origin)) WITHOUT ROWID;")?;
            }
            if let Some(data) = payload {
                tx.execute(
                    "INSERT OR REPLACE INTO desktop_drafts VALUES(?1,?2,?3,?4)",
                    params![root, owner, origin, data],
                )?;
            } else {
                tx.execute(
                    "DELETE FROM desktop_drafts WHERE root=?1 AND owner=?2 AND origin=?3",
                    params![root, owner, origin],
                )?;
            }
            Ok(())
        })
    }
}

pub(crate) fn remove(tx: &Transaction<'_>, id: &str) -> Result<()> {
    if imported(tx, MARKER, "")? {
        tx.execute("DELETE FROM desktop_drafts WHERE owner=?1", [id])?;
    }
    Ok(())
}

pub(crate) fn forget(tx: &Transaction<'_>, root: &Path) -> Result<()> {
    if imported(tx, MARKER, "")? {
        tx.execute("DELETE FROM desktop_drafts WHERE root=?1", [path(root)?])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clearing_and_deletion_only_remove_owned_drafts() -> Result<()> {
        let tmp = tempdir::TempDir::new("drafts")?;
        let home = tmp.path();
        let new = Key {
            root: home.join("one"),
            session: None,
            origin: None,
        };
        let other = Key {
            root: home.join("two"),
            ..new.clone()
        };
        let saved = Key {
            session: Some("parent".into()),
            ..new.clone()
        };
        let side = Key {
            origin: Some(Arc::new(Anchor {
                session: "parent".into(),
                message: crate::chat::MessageKey {
                    index: 0,
                    timestamp: 1,
                    block: 0,
                    digest: [0; 32],
                },
                start: 1,
                text: "片段".into(),
            })),
            ..new.clone()
        };
        assert!(new.load(home)?.payload.is_none());
        assert!(!crate::state_path(home).exists());
        for key in [&new, &saved, &side, &other] {
            key.save(home, Some(b"draft"))?;
        }
        assert_eq!(saved.load(home)?.sides, vec![side.origin.clone().unwrap()]);
        new.save(home, None)?;
        assert!(new.load(home)?.payload.is_none());
        assert!(saved.load(home)?.payload.is_some());
        new.save(home, Some(b"again"))?;
        crate::sessions::remove(&home.join("sessions"), "parent", || Ok(true))?;
        assert!(saved.load(home)?.payload.is_none());
        assert!(side.load(home)?.payload.is_none());
        assert_eq!(new.load(home)?.payload, Some(b"again".to_vec()));
        crate::desktop::projects(home, Some((new.root.clone(), false)))?;
        assert!(new.load(home)?.payload.is_none());
        assert!(other.load(home)?.payload.is_some());
        Ok(())
    }
}
