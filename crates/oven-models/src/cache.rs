use super::{CURRENT, Catalog, models_dev};
use anyhow::{Result, ensure};
use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tempfile::NamedTempFile;

const MIN_INTERVAL: Duration = Duration::from_secs(3600);
const TOO_LARGE: &str = "model cache too large";
const MAX_BYTES: usize = 32 * 1024 * 1024;

fn read(path: &Path) -> Result<Catalog> {
    let file = File::open(path)?;
    let size = file.metadata()?.len();
    ensure!(size <= MAX_BYTES as u64, TOO_LARGE);
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= MAX_BYTES, TOO_LARGE);
    // An untagged enum buffers every model and field before decoding it.
    // Only retry as a provider map for pre-directory snapshots.
    let catalog = serde_json::from_slice(&bytes)
        .or_else(|_| serde_json::from_slice(&bytes).map(Catalog::from_legacy))?;
    ensure!(
        !catalog.models.is_empty()
            && catalog.models.values().all(|models| {
                !models.is_empty()
                    && models.values().all(|m| {
                        m.context_window.is_some_and(|n| {
                            n > 0 && m.max_output_tokens.is_none_or(|out| out > 0 && out <= n)
                        })
                    })
            }),
        "invalid model cache"
    );
    Ok(catalog)
}

/// Also pick up a snapshot another process published since startup.
pub fn load_cache(path: &Path) -> bool {
    let Ok(modified) = fs::metadata(path).and_then(|m| m.modified()) else {
        return false;
    };
    if super::snapshot().modified == Some(modified) {
        return false;
    }
    let Ok(mut catalog) = read(path) else {
        return false;
    };
    catalog.modified = Some(modified);
    CURRENT.send_replace(catalog.into());
    true
}

/// Lock only the check and timestamp write. The stamp survives process exits
/// and failed downloads without changing the last valid catalog.
fn reserve(path: &Path, now: SystemTime) -> Result<bool> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut stamp = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_extension("last-attempt"))?;
    stamp.lock()?;
    let recent = |time| now.duration_since(time).unwrap_or_default() < MIN_INTERVAL;
    let metadata = stamp.metadata()?;
    if (metadata.len() != 0 && recent(metadata.modified()?))
        || fs::metadata(path)
            .and_then(|m| m.modified())
            .is_ok_and(recent)
    {
        return Ok(false);
    }
    stamp.write_all(b"1")?;
    stamp.set_modified(now)?;
    stamp.sync_data()?;
    Ok(true)
}

fn persist(path: &Path, bytes: &[u8]) -> Result<Catalog> {
    let mut catalog = models_dev::parse(bytes)?;
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let mut file = NamedTempFile::new_in(dir)?;
    {
        let mut writer = BufWriter::new(&mut file);
        serde_json::to_writer(&mut writer, &catalog)?;
        writer.flush()?;
    }
    ensure!(
        file.as_file().metadata()?.len() <= MAX_BYTES as u64,
        TOO_LARGE
    );
    file.as_file().sync_all()?;
    catalog.modified = Some(file.persist(path)?.metadata()?.modified()?);
    Ok(catalog)
}

/// Returns whether the in-memory catalog changed. A fresh local snapshot
/// may have been published by the other frontend.
pub async fn refresh(path: PathBuf) -> Result<bool> {
    let (path, allowed) = tokio::task::spawn_blocking(move || {
        let allowed = reserve(&path, SystemTime::now());
        (path, allowed)
    })
    .await?;
    if !allowed? {
        return Ok(tokio::task::spawn_blocking(move || load_cache(&path)).await?);
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()?;
    let mut response = client
        .get("https://models.dev/api.json")
        .send()
        .await?
        .error_for_status()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= MAX_BYTES,
            "model catalog too large"
        );
        bytes.extend_from_slice(&chunk);
    }
    let catalog = tokio::task::spawn_blocking(move || persist(&path, &bytes)).await??;
    CURRENT.send_replace(catalog.into());
    Ok(true)
}

#[cfg(test)]
#[path = "cache_test.rs"]
mod tests;
