use oven_plugin::{Request, Result, valid_name};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, File, TryLockError},
    io::{Read, Write},
    path::Path,
    time::{Duration, Instant},
};

const LIMIT: usize = 64 * 1024;
const LOCK_WAIT: Duration = Duration::from_millis(250);

pub(super) fn store(path: &Path, request: Request) -> Result<Value> {
    let key = match &request {
        Request::Get(k) | Request::Set(k, _) | Request::Delete(k) => k,
        _ => return Err("expected a storage request".into()),
    };
    if !valid_name(key) {
        return Err("invalid storage key".into());
    }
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
        match lock.try_lock() {
            Ok(()) => break,
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(TryLockError::WouldBlock) => return Err("plugin storage busy".into()),
            Err(TryLockError::Error(e)) => return Err(io(e)),
        }
    }
    let result = access(dir, path, request);
    // Release explicitly even when a child process briefly inherits the descriptor.
    lock.unlock().map_err(io)?;
    result
}

fn access(dir: &Path, path: &Path, request: Request) -> Result<Value> {
    let io = |e: std::io::Error| e.to_string();
    let mut data: BTreeMap<String, Value> = match File::open(path) {
        Ok(f) => {
            let mut bytes = Vec::new();
            f.take((LIMIT + 1) as u64)
                .read_to_end(&mut bytes)
                .map_err(io)?;
            if bytes.len() > LIMIT {
                return Err("plugin data exceeds 64 KiB".into());
            }
            serde_json::from_slice(&bytes).map_err(|e| e.to_string())?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
        Err(e) => return Err(e.to_string()),
    };
    match request {
        Request::Get(key) => {
            return Ok(data
                .get(&key)
                .map_or_else(|| json!({}), |v| json!({"value":v})));
        }
        Request::Set(key, value) => {
            data.insert(key, value);
        }
        Request::Delete(key) => {
            data.remove(&key);
        }
        _ => unreachable!(),
    }
    let bytes = serde_json::to_vec(&data).map_err(|e| e.to_string())?;
    if bytes.len() > LIMIT {
        return Err("plugin data exceeds 64 KiB".into());
    }
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(io)?;
    file.write_all(&bytes).map_err(io)?;
    file.persist(path).map_err(|e| e.to_string())?;
    Ok(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::store;
    use oven_plugin::Request;
    use serde_json::{Value, json};

    #[test]
    fn failed_updates_leave_corrupt_or_oversized_storage_intact() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.json");
        for data in [b"{broken".to_vec(), vec![b' '; super::LIMIT + 1]] {
            std::fs::write(&path, &data).unwrap();
            assert!(store(&path, Request::Set("key".into(), json!(1))).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), data);
        }
        assert!(store(&path.join("nested"), Request::Get("key".into())).is_err());
        let directory = dir.path().join("directory.json");
        std::fs::create_dir(&directory).unwrap();
        assert!(store(&directory, Request::Get("key".into())).is_err());
        assert!(directory.is_dir());
    }

    #[test]
    fn concurrent_writers_preserve_other_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.json");
        std::thread::scope(|scope| {
            let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));
            for i in 0..4 {
                let barrier = barrier.clone();
                let path = &path;
                scope.spawn(move || {
                    barrier.wait();
                    store(path, Request::Set(i.to_string(), json!(i))).unwrap();
                });
            }
        });
        for i in 0..4 {
            assert_eq!(
                store(&path, Request::Get(i.to_string())).unwrap(),
                json!({"value":i})
            );
        }
    }

    #[test]
    fn storage_rejects_invalid_keys_and_preserves_prior_values_on_quota_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.json");
        assert!(store(&path, Request::Get("bad/key".into())).is_err());
        store(&path, Request::Set("key".into(), Value::Null)).unwrap();
        assert!(
            store(
                &path,
                Request::Set("key".into(), Value::String("x".repeat(65536)))
            )
            .is_err()
        );
        assert_eq!(
            store(&path, Request::Get("key".into())).unwrap(),
            json!({"value":null})
        );
        store(&path, Request::Delete("key".into())).unwrap();
        assert_eq!(store(&path, Request::Get("key".into())).unwrap(), json!({}));
    }
}
