//! File-backed plugin storage. The host owns namespace selection and commit.
use oven_agent::CancellationToken;
use oven_plugin::{Request, Result, valid_name};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, TryLockError},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const LIMIT: usize = 64 * 1024;
const LOCK_WAIT: Duration = Duration::from_millis(250);
const MAX_SAFE: i64 = (1 << 53) - 1;

#[derive(Debug)]
pub(super) struct Storage {
    workspace: PathBuf,
    global: PathBuf,
}

impl Storage {
    pub(super) fn new(home: &Path, root: &Path, origin: &str, runtime: &str, id: &str) -> Self {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_owned());
        // Preserve existing workspace filenames. Global files have their own prefix.
        let path = |prefix: &str, scope: &[u8]| {
            let digest = Sha256::new()
                .chain_update(runtime)
                .chain_update([0])
                .chain_update(scope)
                .chain_update([0])
                .chain_update(origin)
                .chain_update([0])
                .chain_update(id)
                .finalize();
            home.join("plugin-data")
                .join(format!("{prefix}{digest:x}.json"))
        };
        Self {
            workspace: path("", root.as_os_str().as_encoded_bytes()),
            global: path("global-", &[]),
        }
    }

    pub(super) async fn request(
        &self,
        request: Request,
        cancel: CancellationToken,
    ) -> Result<Value> {
        let (path, request) = match request {
            Request::GlobalKv(op) => (self.global.clone(), op.into()),
            other => (self.workspace.clone(), other),
        };
        // Dropping the host future (timeout, disable, worker exit) signals the
        // blocking task even when it is already waiting for the file lock.
        let _guard = cancel.clone().drop_guard();
        tokio::task::spawn_blocking(move || store(&path, request, &cancel))
            .await
            .map_err(|e| e.to_string())?
    }

    pub(super) async fn manage(&self, id: &str, args: &[&str]) -> Result<String> {
        let (scope, path, args) = match args {
            ["global", rest @ ..] => ("global", self.global.clone(), rest),
            _ => ("workspace", self.workspace.clone(), args),
        };
        let clear = match args {
            [] => false,
            ["clear"] => true,
            _ => return Err("Expected /plugins storage <id> [global] [clear]".into()),
        };
        let label = format!("{id} ({scope})");
        let cancel = CancellationToken::new();
        let _guard = cancel.clone().drop_guard();
        tokio::task::spawn_blocking(move || {
            if clear {
                store(&path, Request::Clear, &cancel)?;
                return Ok(format!("Cleared plugin storage for {label}"));
            }
            locked(&path, &cancel, || {
                let (data, bytes) = read(&path)?;
                let keys = data
                    .keys()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join(", ");
                Ok(format!(
                    "{label} · {bytes}/{LIMIT} bytes · {} keys\n{keys}",
                    data.len()
                ))
            })
        })
        .await
        .map_err(|e| e.to_string())?
    }
}

fn check(cancel: &CancellationToken) -> Result<()> {
    if cancel.is_cancelled() {
        return Err("plugin storage cancelled".into());
    }
    Ok(())
}

fn locked<T>(
    path: &Path,
    cancel: &CancellationToken,
    access: impl FnOnce() -> Result<T>,
) -> Result<T> {
    check(cancel)?;
    let dir = path.parent().ok_or("missing plugin data directory")?;
    let io = |e: std::io::Error| e.to_string();
    fs::create_dir_all(dir).map_err(io)?;
    // A stable lock file also serializes writers in other Oven processes.
    let lock = File::options()
        .create(true)
        .append(true)
        .read(true)
        .open(path.with_extension("lock"))
        .map_err(io)?;
    let deadline = Instant::now() + LOCK_WAIT;
    loop {
        check(cancel)?;
        match lock.try_lock() {
            Ok(()) => break,
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(TryLockError::WouldBlock) => return Err("plugin storage busy".into()),
            Err(TryLockError::Error(e)) => return Err(io(e)),
        }
    }
    let result = check(cancel).and_then(|_| access());
    lock.unlock().map_err(io)?;
    result
}

fn read(path: &Path) -> Result<(BTreeMap<String, Value>, usize)> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((BTreeMap::new(), 0)),
        Err(e) => return Err(e.to_string()),
    };
    let mut bytes = Vec::new();
    file.take((LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > LIMIT {
        return Err("plugin data exceeds 64 KiB".into());
    }
    let data = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    Ok((data, bytes.len()))
}

fn store(path: &Path, request: Request, cancel: &CancellationToken) -> Result<Value> {
    match &request {
        Request::Get(k) | Request::Set(k, _) | Request::Delete(k) | Request::Increment(k, _) => {
            if !valid_name(k) {
                return Err("invalid storage key".into());
            }
        }
        Request::Keys | Request::Clear => {}
        _ => return Err("expected a storage request".into()),
    }
    locked(path, cancel, || access(path, request, cancel))
}

fn access(path: &Path, request: Request, cancel: &CancellationToken) -> Result<Value> {
    // Explicit clear works even if the existing JSON is corrupt or oversized.
    if matches!(request, Request::Clear) {
        check(cancel)?;
        return match fs::remove_file(path) {
            Ok(()) => Ok(Value::Null),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
            Err(e) => Err(e.to_string()),
        };
    }
    let (mut data, _) = read(path)?;
    let mut result = Value::Null;
    match request {
        Request::Get(key) => {
            return Ok(data
                .remove(&key)
                .map_or_else(|| json!({}), |v| json!({"value":v})));
        }
        Request::Keys => return Ok(Value::Array(data.into_keys().map(Value::String).collect())),
        Request::Set(key, value) => {
            data.insert(key, value);
        }
        Request::Delete(key) => {
            if data.remove(&key).is_none() {
                return Ok(Value::Null);
            }
        }
        Request::Increment(key, delta) => {
            let current = match data.get(&key) {
                None => 0,
                Some(v) => v.as_i64().ok_or("expected a safe integer counter")?,
            };
            let next = current.checked_add(delta).ok_or("counter overflow")?;
            if [current, delta, next]
                .iter()
                .any(|v| !(-MAX_SAFE..=MAX_SAFE).contains(v))
            {
                return Err("counter exceeds JavaScript safe integer range".into());
            }
            result = json!(next);
            data.insert(key, result.clone());
        }
        _ => unreachable!(),
    }
    let bytes = serde_json::to_vec(&data).map_err(|e| e.to_string())?;
    if bytes.len() > LIMIT {
        return Err("plugin data exceeds 64 KiB".into());
    }
    let dir = path.parent().ok_or("missing plugin data directory")?;
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    file.write_all(&bytes).map_err(|e| e.to_string())?;
    // Cancellation after this commit point cannot roll back the replacement.
    check(cancel)?;
    file.persist(path).map_err(|e| e.to_string())?;
    Ok(result)
}

#[cfg(test)]
mod tests;
