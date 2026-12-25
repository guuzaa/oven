use super::{MemoryError, MemoryId, MemoryRoots, MemoryScope, MemoryStore};
use oven_store::memory::Stats;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    io,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tracing::warn;

pub(super) fn stats(roots: &MemoryRoots, scope: MemoryScope) -> Stats {
    let root = roots.user.as_ref().unwrap_or(&roots.workspace);
    let key = if scope == MemoryScope::Workspace {
        let mut hash = DefaultHasher::new();
        roots.workspace.hash(&mut hash);
        format!("{:016x}", hash.finish())
    } else {
        String::new()
    };
    let runtime = if root.ends_with("memory") {
        root.with_file_name("memory-stats")
    } else {
        root.join(".runtime-stats")
    };
    // Without a home, keep pins next to the existing local statistics.
    let home = if roots.user.is_none() {
        runtime.clone()
    } else {
        oven_store::store_root(root, "memory").to_owned()
    };
    Stats {
        home,
        legacy: [runtime.join(&key), root.join(".stats").join(&key)],
        scope: key,
    }
}

pub(super) fn load_stats(
    roots: &MemoryRoots,
    scope: MemoryScope,
) -> impl Fn(&mut super::IndexEntry) + use<> {
    let rows = stats(roots, scope).load().unwrap_or_else(|err| {
        warn!(%err,"could not load memory statistics");
        Default::default()
    });
    move |entry| {
        if let Some(stat) = rows.get(entry.id.as_str()) {
            entry.pinned = stat.pinned;
            entry.reads = stat.reads as u64;
            entry.last_read = stat
                .last_read_ms
                .and_then(|ms| UNIX_EPOCH.checked_add(Duration::from_millis(ms as u64)));
        }
    }
}

pub(super) async fn is_pinned(
    roots: &MemoryRoots,
    scope: MemoryScope,
    id: &MemoryId,
) -> io::Result<bool> {
    let db = stats(roots, scope);
    let note = id.as_str().to_owned();
    oven_store::blocking(move || db.pinned(&note))
        .await
        .map_err(io::Error::other)
}

impl MemoryStore {
    pub async fn set_pin(
        &self,
        scope: MemoryScope,
        id: &MemoryId,
        pinned: bool,
    ) -> Result<(), MemoryError> {
        let _guard = self.mutation.lock().await;
        if !self.contains(scope, id) {
            return Err(MemoryError::NotFound {
                scope,
                id: id.clone(),
            });
        }
        let db = stats(&self.roots, scope);
        let note = id.as_str().to_owned();
        oven_store::blocking(move || db.update(&note, Some(pinned), None))
            .await
            .map_err(|e| MemoryError::Io {
                message: e.to_string(),
            })?;
        if let Some(entry) = self
            .index
            .write()
            .unwrap()
            .notes
            .get_mut(&(scope, id.clone()))
        {
            entry.pinned = pinned;
        }
        Ok(())
    }

    /// Only explicit recalls contribute to the ranking, never scans or previews.
    pub async fn record_read(&self, scope: MemoryScope, id: &MemoryId) {
        let _guard = self.mutation.lock().await;
        if !self.contains(scope, id) {
            return;
        }
        let mut count = None;
        let now = SystemTime::now();
        if self.roots.user.is_some() {
            let db = stats(&self.roots, scope);
            let note = id.as_str().to_owned();
            let ms = now
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64;
            match oven_store::blocking(move || db.update(&note, None, Some(ms))).await {
                Ok(n) => count = Some(n as u64),
                Err(err) => warn!(%err,"could not persist memory usage"),
            }
        }
        if let Some(entry) = self
            .index
            .write()
            .unwrap()
            .notes
            .get_mut(&(scope, id.clone()))
        {
            entry.reads = count.unwrap_or_else(|| entry.reads.saturating_add(1));
            entry.last_read = Some(now);
        }
    }
}
