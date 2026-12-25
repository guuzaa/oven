use crate::{Error, Result, database::open_with_timeout, import, state_path, store_root};
use rusqlite::{OptionalExtension, TransactionBehavior};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read},
    path::Path,
    time::Duration,
};

pub const LIMIT: usize = 64 * 1024;
const LOCK_WAIT: Duration = Duration::from_millis(250);

pub struct Namespace<'a> {
    db: &'a rusqlite::Connection,
    name: &'a str,
}

impl Namespace<'_> {
    fn migrate(&self, path: &Path) -> Result<()> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        let mut bytes = vec![];
        file.take((LIMIT + 1) as u64).read_to_end(&mut bytes)?;
        check_limit(bytes.len())?;
        for (key, value) in serde_json::from_slice::<BTreeMap<String, Value>>(&bytes)? {
            self.set(&key, &value)?;
        }
        Ok(())
    }

    pub fn keys(&self) -> Result<Vec<String>> {
        Ok(self
            .db
            .prepare("SELECT key FROM plugin_kv WHERE namespace=?1 ORDER BY key")?
            .query_map([self.name], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn get(&self, key: &str) -> Result<Option<Value>> {
        let raw: Option<String> = self
            .db
            .query_row(
                "SELECT value FROM plugin_kv WHERE namespace=?1 AND key=?2",
                [self.name, key],
                |r| r.get(0),
            )
            .optional()?;
        Ok(raw.map(|json| serde_json::from_str(&json)).transpose()?)
    }

    pub fn set(&self, key: &str, value: &Value) -> Result<()> {
        let json = serde_json::to_string(value)?;
        check_limit(json.len())?;
        self.db.execute(
            "INSERT OR REPLACE INTO plugin_kv VALUES(?1,?2,?3)",
            (self.name, key, json),
        )?;
        Ok(())
    }

    pub fn delete(&self, key: &str) -> Result<()> {
        self.db.execute(
            "DELETE FROM plugin_kv WHERE namespace=?1 AND key=?2",
            [self.name, key],
        )?;
        Ok(())
    }

    // Match the compact JSON object quota, counting UTF-8 bytes and punctuation.
    pub fn bytes(&self) -> Result<usize> {
        Ok(self.db.query_row(
            "SELECT coalesce(1+sum(length(cast(json_quote(key) AS blob))+
            length(cast(value AS blob))+2),0) FROM plugin_kv WHERE namespace=?1",
            [self.name],
            |r| r.get::<_, i64>(0),
        )? as usize)
    }
}

fn check_limit(bytes: usize) -> Result<()> {
    if bytes > LIMIT {
        return Err(io::Error::other("plugin data exceeds 64 KiB").into());
    }
    Ok(())
}

pub fn access<T>(
    path: &Path,
    clear: bool,
    cancelled: impl Fn() -> bool,
    work: impl FnOnce(&Namespace<'_>) -> Result<T>,
) -> Result<T> {
    let check = || {
        if cancelled() {
            Err(io::Error::other("plugin storage cancelled"))
        } else {
            Ok(())
        }
    };
    check()?;
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| io::Error::other("missing namespace"))?;
    let home = store_root(path.parent().unwrap(), "plugin-data");
    let mut db = open_with_timeout(&state_path(home), include_str!("state.sql"), LOCK_WAIT)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    check()?;
    let namespace = Namespace { db: &tx, name };
    let first = import(&tx, "plugin-kv", name)?;
    if clear {
        tx.execute("DELETE FROM plugin_kv WHERE namespace=?1", [name])?;
    } else if first {
        namespace.migrate(path)?;
    }
    let value = work(&namespace)?;
    if tx.total_changes() > 0 {
        check_limit(namespace.bytes()?)?;
    }
    check()?;
    tx.commit()?;
    Ok(value)
}

pub fn message(error: Error) -> String {
    if let Error::Sql(e) = &error
        && matches!(
            e.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
        )
    {
        return "plugin storage busy".into();
    }
    error.to_string()
}
