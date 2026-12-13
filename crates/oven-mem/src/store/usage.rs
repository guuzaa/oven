use super::{MemoryError, MemoryId, MemoryRoots, MemoryScope, MemoryStore};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::{io, path::PathBuf, time::SystemTime};
use tokio::fs;
use tracing::warn;

// Keep personal ranking data out of a shared repository when a home exists.
pub(super) fn stats_paths(roots: &MemoryRoots, scope: MemoryScope, id: &MemoryId) -> [PathBuf; 2] {
    let root = roots.user.as_ref().unwrap_or(&roots.workspace);
    let mut dir = PathBuf::new();
    if scope == MemoryScope::Workspace {
        let mut hash = DefaultHasher::new();
        roots.workspace.hash(&mut hash);
        dir.push(format!("{:016x}", hash.finish()));
    }
    // '+' cannot occur in a slug. Keep existing flat stats paths unchanged.
    let file = dir.join(format!("{}.reads", id.as_str().replace('/', "+")));
    let runtime = if root.ends_with("memory") {
        root.with_file_name("memory-stats")
    } else {
        root.join(".runtime-stats")
    };
    [runtime.join(&file), root.join(".stats").join(file)]
}

pub(super) async fn is_pinned(
    roots: &MemoryRoots,
    scope: MemoryScope,
    id: &MemoryId,
) -> io::Result<bool> {
    for path in stats_paths(roots, scope, id) {
        if fs::try_exists(path.with_extension("pin")).await? {
            return Ok(true);
        }
    }
    Ok(false)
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
        let paths = stats_paths(&self.roots, scope, id);
        if pinned {
            oven_host::write_atomic(&paths[0].with_extension("pin"), "")
                .await
                .map_err(|e| MemoryError::Io {
                    message: e.to_string(),
                })?;
        } else {
            for path in paths {
                if let Err(e) = fs::remove_file(path.with_extension("pin")).await
                    && e.kind() != io::ErrorKind::NotFound
                {
                    return Err(MemoryError::Io {
                        message: e.to_string(),
                    });
                }
            }
        }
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
        let [path, _] = stats_paths(&self.roots, scope, id);
        let reads = {
            let mut index = self.index.write().unwrap();
            let Some(entry) = index.notes.get_mut(&(scope, id.clone())) else {
                return;
            };
            entry.reads = entry.reads.saturating_add(1);
            entry.last_read = Some(SystemTime::now());
            entry.reads
        };
        if self.roots.user.is_some()
            && let Err(err) = oven_host::write_atomic(&path, reads.to_string()).await
        {
            warn!(%err,"could not persist memory usage");
        }
    }
}
