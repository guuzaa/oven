//! Durable Desktop links. Session files remain the authority for message bodies.
use crate::{Result, database::access, import};
use rusqlite::{Transaction, params};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::Path, sync::Arc};

const SCHEMA: &str = "
CREATE TABLE chat_links(
    source TEXT NOT NULL, target TEXT NOT NULL, slot TEXT NOT NULL,
    payload TEXT NOT NULL,
    PRIMARY KEY(source, target, slot)
) WITHOUT ROWID;
CREATE INDEX links_by_target ON chat_links(target);
CREATE UNIQUE INDEX one_parent ON chat_links(target) WHERE source <> target;
CREATE TRIGGER no_nested_chat BEFORE INSERT ON chat_links
WHEN NEW.source <> NEW.target AND EXISTS (
    SELECT 1 FROM chat_links WHERE source <> target
    AND (target = NEW.source OR source = NEW.target)
)
BEGIN SELECT RAISE(ABORT, 'nested side chat'); END;";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageKey {
    pub index: usize,
    pub timestamp: u64,
    pub block: usize,
    pub digest: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchor {
    pub session: String,
    pub message: MessageKey,
    pub start: usize,
    pub text: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub anchor: Arc<Anchor>,
    pub target: String,
    pub span: std::ops::Range<usize>,
    pub message: MessageKey,
}

impl Link {
    pub fn side(&self) -> bool {
        self.anchor.session != self.target
    }
}

pub(crate) fn setup(tx: &Transaction<'_>) -> Result<()> {
    if import(tx, "chat-links-v1", "")? {
        tx.execute_batch(SCHEMA)?;
    }
    Ok(())
}

pub fn parents(home: &Path) -> Result<HashMap<String, String>> {
    access(home, Some(("chat-links-v1", "")), |tx| {
        setup(tx)?;
        Ok(tx
            .prepare("SELECT target,source FROM chat_links WHERE source<>target")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    })
}

pub fn links(home: &Path, session: &str) -> Result<Vec<Link>> {
    access(home, Some(("chat-links-v1", "")), |tx| {
        setup(tx)?;
        let mut query =
            tx.prepare("SELECT payload FROM chat_links WHERE source=?1 OR target=?1")?;
        let mut rows = query.query([session])?;
        let mut links = Vec::new();
        while let Some(row) = rows.next()? {
            links.push(serde_json::from_str(&row.get::<_, String>(0)?)?);
        }
        Ok(links)
    })
}

pub fn save(home: &Path, links: &[Link]) -> Result<()> {
    crate::state(home, |tx| {
        setup(tx)?;
        for link in links {
            let source = &link.anchor.session;
            let slot = if link.side() {
                String::new()
            } else {
                serde_json::to_string(&(&link.message, link.span.start))?
            };
            tx.execute(
                "INSERT INTO chat_links VALUES(?1,?2,?3,?4)
                ON CONFLICT(source,target,slot) DO NOTHING",
                params![source, link.target, slot, serde_json::to_string(link)?],
            )?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::{Anchor, Link, MessageKey, links, parents, save};
    use tempdir::TempDir;

    fn link(from: &str, to: &str) -> Link {
        let message = MessageKey {
            index: 1,
            timestamp: 123,
            block: 0,
            digest: [42; 32],
        };
        Link {
            anchor: Anchor {
                session: from.into(),
                message: message.clone(),
                start: 3,
                text: "答案".into(),
            }
            .into(),
            target: to.into(),
            span: 0..8,
            message,
        }
    }

    #[test]
    fn upgrade_reopen_and_remove_links() {
        let dir = TempDir::new("chat").unwrap();
        let home = dir.path();
        let sessions = home.join("sessions");
        crate::sessions::record(&sessions, "project", "root").unwrap();
        assert!(parents(home).unwrap().is_empty());
        let batch = [
            link("root", "child"),
            link("root", "root"),
            link("child", "child"),
        ];
        save(home, &batch).unwrap();
        save(home, &batch).unwrap();
        assert_eq!(parents(home).unwrap()["child"], "root");
        assert_eq!(links(home, "child").unwrap().len(), 2);
        assert!(links(home, "root").unwrap().contains(&batch[0]));
        for nested in [
            link("child", "next"),
            link("next", "root"),
            link("next", "child"),
        ] {
            assert!(save(home, &[link("other", "other"), nested]).is_err());
            assert!(links(home, "other").unwrap().is_empty());
        }
        crate::sessions::remove(&sessions, "child", || Ok(true)).unwrap();
        assert!(parents(home).unwrap().is_empty());
        assert_eq!(links(home, "root").unwrap(), [batch[1].clone()]);
        assert_eq!(
            crate::sessions::latest(&sessions, "project")
                .unwrap()
                .as_deref(),
            Some("root")
        );
    }
}
