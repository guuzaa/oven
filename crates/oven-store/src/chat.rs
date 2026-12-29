//! Durable Desktop links. Session files remain the authority for message bodies.
use crate::{
    Result,
    database::{imported, state_snapshot},
    import,
};
use rusqlite::{ErrorCode, Transaction, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

const MARKER: &str = "chat-links-v1";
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

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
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

fn setup(tx: &Transaction<'_>) -> Result<()> {
    if import(tx, MARKER, "")? {
        tx.execute_batch(SCHEMA)?;
    }
    Ok(())
}

pub(crate) fn remove(tx: &Transaction<'_>, session: &str) -> Result<()> {
    if imported(tx, MARKER, "")? {
        tx.execute(
            "DELETE FROM chat_links WHERE source=?1 OR target=?1",
            [session],
        )?;
    }
    Ok(())
}

fn check(deadline: Option<Instant>) -> Result<()> {
    if deadline.is_some_and(|end| Instant::now() >= end) {
        return Err(io::Error::from(io::ErrorKind::TimedOut).into());
    }
    Ok(())
}

// A concurrent WAL open can briefly return SQLITE_BUSY even for readers.
// Drop the failed connection before backing off. Never renew the UI's deadline.
pub(crate) fn read_snapshot<T>(
    deadline: Option<Instant>,
    mut read: impl FnMut() -> Result<T>,
) -> Result<T> {
    const MAX_BACKOFF: Duration = Duration::from_millis(32);
    let Some(end) = deadline else { return read() };
    let mut delay = Duration::from_millis(1);
    loop {
        check(deadline)?;
        match read() {
            Err(crate::Error::Sql(e))
                if matches!(
                    e.sqlite_error_code(),
                    Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
                ) =>
            {
                std::thread::sleep(delay.min(end.saturating_duration_since(Instant::now())));
                delay = (delay * 2).min(MAX_BACKOFF);
            }
            result => return result,
        }
    }
}

pub fn parents(home: &Path) -> Result<HashMap<String, String>> {
    parents_until(home, None)
}

pub fn parents_until(home: &Path, deadline: Option<Instant>) -> Result<HashMap<String, String>> {
    read_snapshot(deadline, || {
        state_snapshot(home, MARKER, |tx| {
            let mut query =
                tx.prepare("SELECT target,source FROM chat_links WHERE source<>target")?;
            let mut rows = query.query([])?;
            let mut parents = HashMap::new();
            while let Some(row) = rows.next()? {
                check(deadline)?;
                parents.insert(row.get(0)?, row.get(1)?);
            }
            Ok(parents)
        })
    })
}

pub fn links(home: &Path, session: &str) -> Result<Vec<Link>> {
    links_until(home, session, None)
}

pub fn links_until(home: &Path, session: &str, deadline: Option<Instant>) -> Result<Vec<Link>> {
    read_snapshot(deadline, || {
        state_snapshot(home, MARKER, |tx| {
            let mut query =
                tx.prepare("SELECT payload FROM chat_links WHERE source=?1 OR target=?1")?;
            let mut rows = query.query([session])?;
            let mut links = Vec::new();
            while let Some(row) = rows.next()? {
                check(deadline)?;
                links.push(serde_json::from_str(
                    row.get_ref(0)?.as_str().map_err(io::Error::other)?,
                )?);
            }
            Ok(links)
        })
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
    use rusqlite::{Connection, ErrorCode};
    use std::{
        io,
        time::{Duration, Instant},
    };
    use tempdir::TempDir;

    #[test]
    fn locked_snapshot_retries_until_release_or_the_original_deadline() -> crate::Result<()> {
        let dir = TempDir::new("chat-locked")?;
        let home = dir.path();
        save(home, &[link("parent", "child")])?;
        let writer = Connection::open(crate::state_path(home))?;
        writer.execute_batch(
            "PRAGMA locking_mode=EXCLUSIVE; BEGIN EXCLUSIVE; DELETE FROM chat_links",
        )?;

        let mut attempts = 0;
        let immediate = super::read_snapshot(None, || {
            attempts += 1;
            parents(home)
        });
        assert!(matches!(immediate, Err(crate::Error::Sql(e)) if matches!(
            e.sqlite_error_code(), Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
        )));
        assert_eq!(attempts, 1);
        let deadline = Some(Instant::now() + Duration::from_millis(15));
        assert!(
            matches!(super::parents_until(home, deadline), Err(crate::Error::Io(e)) if e.kind() == io::ErrorKind::TimedOut)
        );

        // Release on the seventh failed read, after the old six backoffs.
        // Closing the writer rolls back the uncommitted deletion.
        let mut lock = Some(writer);
        let mut attempts = 0;
        let deadline = Some(Instant::now() + Duration::from_secs(5));
        let restored = super::read_snapshot(deadline, || {
            attempts += 1;
            let result = parents(home);
            if attempts == 7 {
                drop(lock.take());
            }
            result
        })?;
        assert_eq!(attempts, 8);
        assert_eq!(restored["child"], "parent");
        Ok(())
    }

    #[test]
    fn only_transient_snapshot_errors_retry_within_the_original_deadline() {
        let deadline = Some(Instant::now() + Duration::from_secs(5));
        let mut attempts = 0;
        let result = super::read_snapshot(deadline, || {
            attempts += 1;
            match attempts {
                1..=4 => Err(rusqlite::Error::SqliteFailure(
                    rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_LOCKED_SHAREDCACHE),
                    None,
                )
                .into()),
                _ => Ok(42),
            }
        });
        assert_eq!(result.unwrap(), 42);
        assert_eq!(attempts, 5);

        let bad = super::read_snapshot::<()>(deadline, || {
            attempts += 1;
            Err(crate::Error::Version(9))
        });
        assert!(matches!(bad, Err(crate::Error::Version(9))));
        assert_eq!(attempts, 6);
        assert!(super::read_snapshot::<()>(Some(Instant::now()), || panic!("expired")).is_err());
    }

    #[test]
    fn reads_are_optional_and_never_install_the_schema() {
        let dir = TempDir::new("chat-read").unwrap();
        let home = dir.path();
        assert!(parents(home).unwrap().is_empty());
        assert!(links(home, "root").unwrap().is_empty());
        assert!(!crate::state_path(home).exists());

        crate::sessions::record(home, "project", "root").unwrap();
        crate::state(home, |tx| {
            assert!(parents(home)?.is_empty());
            assert!(links(home, "root")?.is_empty());
            assert!(!super::imported(tx, super::MARKER, "")?);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn expired_read_skips_saved_links_without_losing_them() {
        let dir = TempDir::new("chat-expired").unwrap();
        let home = dir.path();
        save(home, &[link("root", "child")]).unwrap();
        let expired = Some(Instant::now());
        assert!(
            matches!(super::parents_until(home, expired), Err(crate::Error::Io(e)) if e.kind() == std::io::ErrorKind::TimedOut)
        );
        assert!(
            matches!(super::links_until(home, "root", expired), Err(crate::Error::Io(e)) if e.kind() == std::io::ErrorKind::TimedOut)
        );
        assert_eq!(links(home, "root").unwrap().len(), 1);
    }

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
