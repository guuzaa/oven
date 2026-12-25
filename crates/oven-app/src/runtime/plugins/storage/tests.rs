use oven_agent::CancellationToken;
use oven_plugin::Request;
use serde_json::{Value, json};
use std::{
    path::Path,
    time::{Duration, Instant},
};

fn store(path: &Path, request: Request) -> oven_plugin::Result<Value> {
    super::store(path, request, &CancellationToken::new())
}

// A busy attempt timed out before acquiring the lock, so even an increment is safe to retry.
fn concurrent_store(path: &Path, request: impl Fn() -> Request) -> Value {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match store(path, request()) {
            Err(e) if e == "plugin storage busy" && Instant::now() < deadline => continue,
            result => return result.unwrap(),
        }
    }
}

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
                concurrent_store(path, || Request::Set(i.to_string(), json!(i)));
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

#[test]
fn concurrent_increments_return_every_value_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("counter.json");
    let mut results = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    (0..25)
                        .map(|_| {
                            concurrent_store(&path, || Request::Increment("count".into(), 1))
                                .as_i64()
                                .unwrap()
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        threads
            .into_iter()
            .flat_map(|t| t.join().unwrap())
            .collect::<Vec<_>>()
    });
    results.sort_unstable();
    assert_eq!(results, (1..=100).collect::<Vec<_>>());
    assert_eq!(
        store(&path, Request::Increment("count".into(), -101)).unwrap(),
        json!(-1)
    );
}

#[test]
fn busy_increment_does_not_commit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("counter.json");

    let increment = || store(&path, Request::Increment("count".into(), 1));
    oven_store::state(dir.path(), |_| {
        assert_eq!(increment().unwrap_err(), "plugin storage busy");
        Ok(())
    })
    .unwrap();
    assert_eq!(increment().unwrap(), json!(1));
}

#[test]
fn invalid_counters_never_overwrite_existing_data() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("counter.json");
    for (value, delta) in [
        (json!(null), 1),
        (json!("9"), 1),
        (json!(1.5), 1),
        (json!(super::MAX_SAFE), 1),
        (json!(-super::MAX_SAFE), -1),
        (json!(0), super::MAX_SAFE + 1),
        (json!(i64::MAX), 1),
    ] {
        store(&path, Request::Set("n".into(), value.clone())).unwrap();
        assert!(store(&path, Request::Increment("n".into(), delta)).is_err());
        assert_eq!(
            store(&path, Request::Get("n".into())).unwrap(),
            json!({"value":value})
        );
    }
    assert!(store(&path, Request::Increment("bad/key".into(), 1)).is_err());
}

#[test]
fn clear_recovers_broken_data_without_reimport() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data.json");
    std::fs::write(&path, b"{broken").unwrap();
    assert!(store(&path, Request::Keys).is_err());
    store(&path, Request::Clear).unwrap();
    store(&path, Request::Clear).unwrap();
    assert!(!path.with_extension("lock").exists());
    assert_eq!(std::fs::read(&path).unwrap(), b"{broken");
    assert_eq!(store(&path, Request::Keys).unwrap(), json!([]));
}

#[test]
fn dropping_pending_host_request_cancels_locked_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let storage = super::Storage::new(tmp.path(), tmp.path(), "plugin.js", "js", "test");
    let path = &storage.workspace;
    store(path, Request::Set("n".into(), json!(1))).unwrap();

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    oven_store::state(tmp.path(), |_| {
        rt.block_on(async {
            for op in [Request::Increment("n".into(), 1), Request::Clear] {
                let cancel = CancellationToken::new();
                let task = storage.request(op, cancel.clone());
                assert!(
                    tokio::time::timeout(Duration::from_millis(20), task)
                        .await
                        .is_err()
                );
                assert!(cancel.is_cancelled());
            }
        });
        Ok(())
    })
    .unwrap();
    drop(rt); // Join the blocking tasks before checking the committed file.
    assert_eq!(
        store(path, Request::Get("n".into())).unwrap(),
        json!({"value":1})
    );
}

#[test]
#[ignore = "manual plugin storage latency benchmark including locking and disk I/O"]
fn bench_plugin_storage() {
    let dir = tempfile::tempdir().unwrap();
    for kib in [1, 63] {
        let path = dir.path().join(format!("{kib}.json"));
        store(
            &path,
            Request::Set("padding".into(), json!("x".repeat(kib * 1024))),
        )
        .unwrap();
        store(&path, Request::Set("n".into(), json!(0))).unwrap();
        for op in ["get", "keys", "set", "increment"] {
            let mut samples = Vec::new();
            for i in 0..201 {
                let request = match op {
                    "get" => Request::Get("n".into()),
                    "keys" => Request::Keys,
                    "set" => Request::Set("n".into(), json!(i)),
                    _ => Request::Increment("n".into(), 1),
                };
                let start = Instant::now();
                std::hint::black_box(store(&path, request).unwrap());
                samples.push(start.elapsed());
            }
            samples.sort_unstable();
            println!(
                "{kib} KiB {op}: p50 {:?}, p95 {:?}",
                samples[100], samples[190]
            );
        }
    }
}

#[test]
fn workspace_storage_imports_existing_files_once() {
    use sha2::{Digest, Sha256};
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let root = home.canonicalize().unwrap();
    let old = Sha256::new()
        .chain_update(b"js\0")
        .chain_update(root.as_os_str().as_encoded_bytes())
        .chain_update(b"\0review.js\0review")
        .finalize();
    let dir = home.join("plugin-data");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join(format!("{old:x}.json")), br#"{"z":null,"a":3}"#).unwrap();
    let storage = super::Storage::new(home, home, "review.js", "js", "review");
    assert_eq!(
        store(&storage.workspace, Request::Keys).unwrap(),
        json!(["a", "z"])
    );
    assert_eq!(
        store(&storage.workspace, Request::Increment("a".into(), 1)).unwrap(),
        json!(4)
    );
    assert_eq!(store(&storage.global, Request::Keys).unwrap(), json!([]));
}

#[test]
fn compact_json_quota_counts_unicode_and_rolls_back_overflow() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("quota.json");
    let padding = super::LIMIT - serde_json::to_vec(&json!({"x":"你好"})).unwrap().len();
    let value = json!(format!("你好{}", "a".repeat(padding)));
    store(&path, Request::Set("x".into(), value.clone())).unwrap();
    assert!(store(&path, Request::Set("y".into(), json!(0))).is_err());
    assert_eq!(
        store(&path, Request::Get("x".into())).unwrap(),
        json!({"value":value})
    );
    assert_eq!(store(&path, Request::Keys).unwrap(), json!(["x"]));
}
