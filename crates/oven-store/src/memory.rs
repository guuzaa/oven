use crate::{Result, database::access, import, state, state_path};
use std::{collections::HashMap, fs, io, path::PathBuf, time::UNIX_EPOCH};

#[derive(Default)]
pub struct Stat {
    pub reads: i64,
    pub last_read_ms: Option<i64>,
    pub pinned: bool,
}

pub struct Stats {
    pub home: PathBuf,
    pub scope: String,
    pub legacy: [PathBuf; 2],
}

impl Stats {
    fn import(&self, tx: &rusqlite::Transaction<'_>) -> Result<()> {
        if !import(tx, "memory", &self.scope)? {
            return Ok(());
        }
        let mut rows = HashMap::<String, Stat>::new();
        for dir in &self.legacy {
            read_legacy(dir, &mut rows)?;
        }
        for (note, stat) in rows {
            tx.execute(
                "INSERT INTO memory_stats VALUES(?1,?2,?3,?4,?5)",
                (
                    &self.scope,
                    note,
                    stat.reads,
                    stat.last_read_ms,
                    stat.pinned,
                ),
            )?;
        }
        Ok(())
    }

    pub fn load(&self) -> Result<HashMap<String, Stat>> {
        if !state_path(&self.home).try_exists()?
            && !self.legacy[0].try_exists()?
            && !self.legacy[1].try_exists()?
        {
            return Ok(HashMap::new());
        }
        access(&self.home, Some(("memory", &self.scope)), |tx| {
            self.import(tx)?;
            Ok(tx
                .prepare("SELECT note,reads,last_read_ms,pinned FROM memory_stats WHERE scope=?1")?
                .query_map([&self.scope], |r| {
                    Ok((
                        r.get(0)?,
                        Stat {
                            reads: r.get(1)?,
                            last_read_ms: r.get(2)?,
                            pinned: r.get(3)?,
                        },
                    ))
                })?
                .collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn pinned(&self, note: &str) -> Result<bool> {
        access(&self.home, Some(("memory", &self.scope)), |tx| {
            self.import(tx)?;
            Ok(tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM memory_stats WHERE scope=?1 AND note=?2 AND pinned)",
                [self.scope.as_str(), note],
                |r| r.get(0),
            )?)
        })
    }

    pub fn update(&self, note: &str, pin: Option<bool>, read_ms: Option<i64>) -> Result<i64> {
        state(&self.home, |tx| {
            self.import(tx)?;
            let key = [self.scope.as_str(), note];
            tx.execute(
                "INSERT OR IGNORE INTO memory_stats(scope,note) VALUES(?1,?2)",
                key,
            )?;
            if let Some(pin) = pin {
                tx.execute(
                    "UPDATE memory_stats SET pinned=?3 WHERE scope=?1 AND note=?2",
                    (&self.scope, note, pin),
                )?;
            }
            if let Some(at) = read_ms {
                tx.execute(
                    "UPDATE memory_stats SET reads=min(reads,?4)+1,
                      last_read_ms=max(coalesce(last_read_ms,0),?3)
                      WHERE scope=?1 AND note=?2",
                    (&self.scope, note, at, i64::MAX - 1),
                )?;
            }
            Ok(tx.query_row(
                "SELECT reads FROM memory_stats WHERE scope=?1 AND note=?2",
                key,
                |r| r.get(0),
            )?)
        })
    }

    pub fn remove(&self, note: &str) -> Result<()> {
        state(&self.home, |tx| {
            self.import(tx)?;
            tx.execute(
                "DELETE FROM memory_stats WHERE scope=?1 AND note=?2",
                [self.scope.as_str(), note],
            )?;
            Ok(())
        })
    }
}

fn read_legacy(dir: &std::path::Path, rows: &mut HashMap<String, Stat>) -> Result<()> {
    let entries = match fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_type()?.is_file() {
            continue;
        }
        let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let id = name.replace('+', "/");
        match path.extension().and_then(|s| s.to_str()) {
            Some("pin") => rows.entry(id).or_default().pinned = true,
            Some("reads") => {
                let row = rows.entry(id).or_default();
                if row.last_read_ms.is_none() {
                    row.reads = fs::read_to_string(&path)?
                        .trim()
                        .parse::<u64>()
                        .unwrap_or(0)
                        .min(i64::MAX as u64) as i64;
                    row.last_read_ms = Some(
                        entry
                            .metadata()?
                            .modified()?
                            .duration_since(UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_millis() as i64,
                    );
                }
            }
            _ => (),
        }
    }
    Ok(())
}
