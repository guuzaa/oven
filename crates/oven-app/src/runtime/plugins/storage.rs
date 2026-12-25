//! SQLite-backed plugin storage. The host owns namespace selection and commit.
use oven_agent::CancellationToken;
use oven_plugin::{Request, Result, valid_name};
use oven_store::plugin::{self, LIMIT};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io,
    path::{Path, PathBuf},
};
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
        // blocking task even when it is already waiting for the transaction.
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
            plugin::access(
                &path,
                false,
                || cancel.is_cancelled(),
                |data| {
                    let bytes = data.bytes()?;
                    let keys = data.keys()?;
                    Ok(format!(
                        "{label} · {bytes}/{LIMIT} bytes · {} keys\n{}",
                        keys.len(),
                        keys.join(", ")
                    ))
                },
            )
            .map_err(plugin::message)
        })
        .await
        .map_err(|e| e.to_string())?
    }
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
    plugin::access(
        path,
        matches!(request, Request::Clear),
        || cancel.is_cancelled(),
        |data| {
            match request {
                Request::Get(key) => {
                    return Ok(data
                        .get(&key)?
                        .map_or_else(|| json!({}), |v| json!({"value":v})));
                }
                Request::Keys => return Ok(json!(data.keys()?)),
                Request::Set(key, value) => data.set(&key, &value)?,
                Request::Delete(key) => data.delete(&key)?,
                Request::Increment(key, delta) => {
                    let current = match data.get(&key)? {
                        None => 0,
                        Some(v) => v
                            .as_i64()
                            .ok_or_else(|| io::Error::other("expected a safe integer counter"))?,
                    };
                    let next = current
                        .checked_add(delta)
                        .ok_or_else(|| io::Error::other("counter overflow"))?;
                    if [current, delta, next]
                        .iter()
                        .any(|v| !(-MAX_SAFE..=MAX_SAFE).contains(v))
                    {
                        return Err(io::Error::other(
                            "counter exceeds JavaScript safe integer range",
                        )
                        .into());
                    }
                    let value = json!(next);
                    data.set(&key, &value)?;
                    return Ok(value);
                }
                Request::Clear => (),
                _ => unreachable!(),
            }
            Ok(Value::Null)
        },
    )
    .map_err(plugin::message)
}

#[cfg(test)]
mod tests;
