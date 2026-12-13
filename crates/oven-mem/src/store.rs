mod search;
mod usage;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::time::SystemTime;
use usage::{is_pinned, stats_paths};

use tokio::fs;
use tracing::warn;

use crate::catalog::{Catalog, IndexEntry, render_refs};
use crate::error::MemoryError;
use crate::format::{parse, render};
use crate::model::{Memory, MemoryId, MemoryScope};

const MARKDOWN_EXT: &str = "md";

pub struct MemoryRoots {
    pub workspace: PathBuf,
    pub user: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PutOutcome {
    Created,
    Duplicate { existing: MemoryId },
    Replaced { previous_description: String },
}

pub struct MemoryStore {
    roots: MemoryRoots,
    mutation: tokio::sync::Mutex<()>,
    changes: RwLock<Vec<(MemoryScope, MemoryId, Option<String>)>>,
    frozen: std::sync::OnceLock<(usize, usize)>,
    index: RwLock<BTreeMap<(MemoryScope, MemoryId), IndexEntry>>,
}

impl MemoryStore {
    pub async fn load(roots: MemoryRoots) -> Self {
        let mut index = BTreeMap::new();
        load_root(&mut index, &roots.workspace, MemoryScope::Workspace).await;
        if let Some(user) = &roots.user {
            load_root(&mut index, user, MemoryScope::User).await;
        }
        for entry in index.values_mut() {
            entry.pinned = is_pinned(&roots, entry.scope, &entry.id)
                .await
                .unwrap_or(false);
            for path in stats_paths(&roots, entry.scope, &entry.id) {
                if let Ok(raw) = fs::read_to_string(&path).await {
                    entry.reads = raw.trim().parse().unwrap_or(0);
                    entry.last_read = fs::metadata(&path)
                        .await
                        .ok()
                        .and_then(|m| m.modified().ok());
                    break;
                }
            }
        }
        Self {
            roots,
            mutation: Default::default(),
            changes: Default::default(),
            frozen: Default::default(),
            index: RwLock::new(index),
        }
    }

    pub async fn read(&self, scope: MemoryScope, id: &MemoryId) -> Result<Memory, MemoryError> {
        let path = memory_path(self.scope_root(scope)?, id);
        let raw = match fs::read_to_string(&path).await {
            Ok(raw) => raw,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                return Err(MemoryError::NotFound {
                    scope,
                    id: id.clone(),
                });
            }
            Err(err) => {
                return Err(MemoryError::Io {
                    message: err.to_string(),
                });
            }
        };
        parse(id.clone(), scope, &raw)
    }

    pub async fn put(&self, memory: Memory) -> Result<PutOutcome, MemoryError> {
        self.save(memory, false).await
    }

    /// Compaction may only add new knowledge.
    pub async fn insert_candidate(&self, memory: Memory) -> Result<PutOutcome, MemoryError> {
        self.save(memory, true).await
    }

    async fn save(&self, mut memory: Memory, candidate: bool) -> Result<PutOutcome, MemoryError> {
        let _guard = self.mutation.lock().await;
        memory.description = memory.description.trim().to_owned();
        crate::format::validate(&memory.description, &memory.body)?;
        if candidate
            && (self
                .changes
                .read()
                .unwrap()
                .iter()
                .any(|(scope, id, _)| *scope == memory.scope && id == &memory.id)
                || !self.similar(&memory).is_empty())
        {
            return Err(MemoryError::Conflict);
        }
        let root = self.scope_root(memory.scope)?.to_path_buf();
        let path = memory_path(&root, &memory.id);
        let outcome = match fs::read_to_string(&path).await {
            Ok(raw) => {
                if candidate {
                    return Err(MemoryError::Conflict);
                }
                let old = parse(memory.id.clone(), memory.scope, &raw)?;
                let previous_description = old.description;
                memory.metadata.inherit(old.metadata);
                PutOutcome::Replaced {
                    previous_description,
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => PutOutcome::Created,
            Err(err) => {
                return Err(MemoryError::Io {
                    message: err.to_string(),
                });
            }
        };
        if matches!(outcome, PutOutcome::Created) {
            for entry in self.entries().into_iter().filter(|e| {
                e.scope == memory.scope
                    && e.kind == memory.kind
                    && e.description == memory.description
            }) {
                if let Ok(other) = self.read(entry.scope, &entry.id).await
                    && other.kind == memory.kind
                    && other.description == memory.description
                    && other.body == memory.body
                    && other.metadata.current()
                    && other.metadata.tags == memory.metadata.tags
                    && other.metadata.title == memory.metadata.title
                    && other.metadata.stale_after == memory.metadata.stale_after
                {
                    return Ok(PutOutcome::Duplicate { existing: entry.id });
                }
            }
        }
        self.publish(memory, candidate).await?;
        Ok(outcome)
    }

    pub async fn deprecate(
        &self,
        scope: MemoryScope,
        id: &MemoryId,
        replacement: Option<&MemoryId>,
    ) -> Result<(), MemoryError> {
        let _guard = self.mutation.lock().await;
        let mut memory = self.read(scope, id).await?;
        if let Some(target) = replacement {
            if target == id || !self.read(scope, target).await?.metadata.current() {
                return Err(MemoryError::InvalidReplacement);
            }
            memory.metadata.superseded_by = Some(format!("/{target}.md"));
        } else {
            memory.metadata.superseded_by = None;
        }
        memory.metadata.status = Some("deprecated".into());
        self.publish(memory, false).await
    }

    async fn publish(&self, mut memory: Memory, candidate: bool) -> Result<(), MemoryError> {
        let path = self.path(memory.scope, &memory.id)?;
        memory.metadata.legacy = false;
        memory.metadata.timestamp =
            Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
        memory.metadata.deadline()?;
        let rendered = render(&memory)?;
        let result = if candidate {
            oven_host::create_atomic(&path, rendered).await
        } else {
            oven_host::write_atomic(&path, rendered).await
        };
        if let Err(err) = result {
            warn!(path = %path.display(), error = %err, "memory write failed");
            return Err(MemoryError::Io {
                message: err.to_string(),
            });
        }
        let modified = fs::metadata(&path)
            .await
            .ok()
            .and_then(|meta| meta.modified().ok())
            .unwrap_or_else(SystemTime::now);
        self.upsert(&memory, modified);
        self.record_change(
            memory.scope,
            &memory.id,
            Some(if memory.metadata.current() {
                format!("{} {}", memory.kind.as_str(), memory.description)
            } else {
                format!(
                    "[{}] {}",
                    memory.metadata.status(),
                    memory.metadata.superseded_by.as_deref().unwrap_or("")
                )
            }),
        );
        Ok(())
    }

    pub async fn forget(&self, scope: MemoryScope, id: &MemoryId) -> Result<(), MemoryError> {
        let _guard = self.mutation.lock().await;
        self.forget_locked(scope, id).await
    }

    /// Recheck the preview against disk before removing a batch item.
    pub async fn forget_unchanged_fact(&self, entry: &IndexEntry) -> Result<bool, MemoryError> {
        let _guard = self.mutation.lock().await;
        let scope = entry.scope;
        let id = &entry.id;
        let io_error = |err: io::Error| MemoryError::Io {
            message: err.to_string(),
        };
        if entry.pinned || is_pinned(&self.roots, scope, id).await.map_err(io_error)? {
            return Ok(false);
        }
        let memory = self.read(scope, id).await?;
        let modified = fs::metadata(self.path(scope, id)?)
            .await
            .and_then(|meta| meta.modified())
            .map_err(io_error)?;
        if memory.kind != crate::MemoryKind::Fact
            || modified != entry.modified
            || memory.metadata.indexed() != entry.metadata
            || memory.metadata.deadline().is_err()
        {
            return Ok(false);
        }
        self.forget_locked(scope, id).await?;
        Ok(true)
    }

    async fn forget_locked(&self, scope: MemoryScope, id: &MemoryId) -> Result<(), MemoryError> {
        let root = self.scope_root(scope)?.to_path_buf();
        let path = memory_path(&root, id);
        match fs::remove_file(&path).await {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                if self.contains(scope, id) {
                    self.remove_index(scope, id).await;
                    self.record_change(scope, id, None);
                }
                return Err(MemoryError::NotFound {
                    scope,
                    id: id.clone(),
                });
            }
            Err(err) => {
                return Err(MemoryError::Io {
                    message: err.to_string(),
                });
            }
        }
        self.remove_index(scope, id).await;
        self.record_change(scope, id, None);
        Ok(())
    }

    /// The catalog as the model receives it: its text, and how many of the
    /// indexed memories it holds.
    pub fn catalog(&self) -> Option<Catalog> {
        let guard = self
            .index
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entries: Vec<&IndexEntry> = guard.values().collect();
        render_refs(&entries)
    }

    pub fn path(&self, scope: MemoryScope, id: &MemoryId) -> Result<PathBuf, MemoryError> {
        Ok(memory_path(self.scope_root(scope)?, id))
    }

    /// Whether a memory with this scope and id is in the index.
    pub fn contains(&self, scope: MemoryScope, id: &MemoryId) -> bool {
        let guard = self
            .index
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.contains_key(&(scope, id.clone()))
    }

    /// The scopes a memory id is indexed under, in scope order.
    pub fn scopes_of(&self, id: &MemoryId) -> Vec<MemoryScope> {
        let guard = self
            .index
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        [MemoryScope::Workspace, MemoryScope::User]
            .into_iter()
            .filter(|scope| guard.contains_key(&(*scope, id.clone())))
            .collect()
    }

    pub fn entries(&self) -> Vec<IndexEntry> {
        let guard = self
            .index
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.values().cloned().collect()
    }

    fn upsert(&self, memory: &Memory, modified: SystemTime) {
        let mut guard = self
            .index
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let prior = guard.get(&(memory.scope, memory.id.clone()));
        let pinned = prior.is_some_and(|e| e.pinned);
        let reads = prior.map_or(0, |e| e.reads);
        let last_read = prior.and_then(|e| e.last_read);
        guard.insert(
            (memory.scope, memory.id.clone()),
            IndexEntry {
                scope: memory.scope,
                id: memory.id.clone(),
                kind: memory.kind,
                description: memory.description.clone(),
                modified,
                metadata: memory.metadata.indexed(),
                pinned,
                reads,
                last_read,
            },
        );
    }

    async fn remove_index(&self, scope: MemoryScope, id: &MemoryId) {
        for path in stats_paths(&self.roots, scope, id) {
            let _ = fs::remove_file(path.with_extension("pin")).await;
            let _ = fs::remove_file(path).await;
        }
        let mut guard = self
            .index
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.remove(&(scope, id.clone()));
    }

    fn scope_root(&self, scope: MemoryScope) -> Result<&Path, MemoryError> {
        match scope {
            MemoryScope::Workspace => Ok(&self.roots.workspace),
            MemoryScope::User => self
                .roots
                .user
                .as_deref()
                .ok_or(MemoryError::UserScopeUnavailable),
        }
    }
}

async fn load_root(
    index: &mut BTreeMap<(MemoryScope, MemoryId), IndexEntry>,
    dir: &Path,
    scope: MemoryScope,
) {
    let mut entries = match fs::read_dir(dir).await {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return,
        Err(err) => {
            warn!(path = %dir.display(), error = %err, "memory directory unreadable");
            return;
        }
    };
    loop {
        let entry = match entries.next_entry().await {
            Ok(Some(entry)) => entry,
            Ok(None) => break,
            Err(err) => {
                warn!(path = %dir.display(), error = %err, "memory directory entry unreadable");
                continue;
            }
        };
        let path = entry.path();
        let Some(id) = markdown_id(&path) else {
            continue;
        };
        let meta = match fs::metadata(&path).await {
            Ok(meta) if meta.is_file() => meta,
            Ok(_) => continue,
            Err(err) => {
                warn!(path = %path.display(), error = %err, "skipping unreadable memory file");
                continue;
            }
        };
        let raw = match fs::read_to_string(&path).await {
            Ok(raw) => raw,
            Err(err) => {
                warn!(path = %path.display(), error = %err, "skipping unreadable memory file");
                continue;
            }
        };
        let memory = match parse(id, scope, &raw) {
            Ok(memory) => memory,
            Err(err) => {
                warn!(path = %path.display(), error = %err, "skipping unparsable memory");
                continue;
            }
        };
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        index.insert(
            (scope, memory.id.clone()),
            IndexEntry {
                scope,
                id: memory.id,
                kind: memory.kind,
                description: memory.description,
                modified,
                metadata: memory.metadata.indexed(),
                pinned: false,
                reads: 0,
                last_read: None,
            },
        );
    }
}

fn memory_path(root: &Path, id: &MemoryId) -> PathBuf {
    root.join(format!("{}.{MARKDOWN_EXT}", id.as_str()))
}

fn markdown_id(path: &Path) -> Option<MemoryId> {
    if path.extension().and_then(|ext| ext.to_str()) != Some(MARKDOWN_EXT) {
        return None;
    }
    let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
        warn!(path = %path.display(), "skipping memory file with invalid id");
        return None;
    };
    if matches!(stem, "index" | "log") {
        return None;
    }
    match MemoryId::new(stem) {
        Ok(id) => Some(id),
        Err(err) => {
            warn!(path = %path.display(), error = %err, "skipping memory file with invalid id");
            None
        }
    }
}

impl MemoryStore {
    pub fn freeze_catalog(&self) -> Option<Catalog> {
        let catalog = self.catalog();
        let _ = self.frozen.set((
            catalog.as_ref().map_or(0, |c| c.shown),
            self.current_count(),
        ));
        catalog
    }

    pub fn current_count(&self) -> usize {
        self.index
            .read()
            .unwrap()
            .values()
            .filter(|e| e.metadata.current())
            .count()
    }

    pub fn frozen_counts(&self) -> Option<(usize, usize)> {
        self.frozen.get().copied()
    }

    fn record_change(&self, scope: MemoryScope, id: &MemoryId, description: Option<String>) {
        let mut changes = self.changes.write().unwrap();
        changes.retain(|(s, i, _)| *s != scope || i != id);
        changes.push((scope, id.clone(), description));
    }

    pub fn delta(&self) -> Option<String> {
        use std::fmt::Write;
        let changes = self.changes.read().unwrap();
        if changes.is_empty() {
            return None;
        }
        let mut text = String::from(
            "<memory_changes>\nThese notes supersede the frozen catalog. Read before relying on them.\n",
        );
        if changes.len() > 12 {
            text.push_str("Only recent changes shown. Verify all other entries with memory_read or memory_search.\n");
        }
        for (scope, id, value) in changes.iter().rev().take(12) {
            let _ = writeln!(
                text,
                "- {scope}/{id} {}",
                value.as_deref().unwrap_or("[removed]")
            );
        }
        text.push_str("</memory_changes>");
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime};

    use super::{MemoryRoots, MemoryStore, PutOutcome};
    use crate::error::{
        BODY_TOO_LONG, DESCRIPTION_TOO_LONG, MemoryError, NOT_FOUND, USER_SCOPE_UNAVAILABLE,
    };
    use crate::model::{
        MAX_BODY, MAX_CATALOG_CHARS, MAX_DESCRIPTION, Memory, MemoryId, MemoryKind, MemoryScope,
    };

    const BODY_TOKEN: &str = "BODY-NOT-IN-CATALOG";

    fn memory_file(kind: MemoryKind, description: &str) -> String {
        format!(
            "---\nkind: {}\ndescription: {description}\n---\n\n{BODY_TOKEN}\n",
            kind.as_str()
        )
    }

    fn write_memory(dir: &Path, id: &str, kind: MemoryKind, description: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let path = dir.join(format!("{id}.md"));
        std::fs::write(&path, memory_file(kind, description)).unwrap();
        path
    }

    #[tokio::test]
    async fn loads_both_scopes_from_their_roots() {
        let tmp = tempdir::TempDir::new("mem-scopes").unwrap();
        let workspace = tmp.path().join("workspace");
        let user = tmp.path().join("user");
        write_memory(
            &workspace,
            "proxy-requires-http2",
            MemoryKind::Fact,
            "proxy fact",
        );
        write_memory(
            &user,
            "clippy-before-done",
            MemoryKind::Preference,
            "run clippy",
        );
        let store = MemoryStore::load(MemoryRoots {
            workspace,
            user: Some(user),
        })
        .await;
        let catalog = store.catalog().unwrap();
        assert!(
            catalog
                .text
                .contains("- workspace/proxy-requires-http2 proxy fact")
        );
        assert!(
            catalog
                .text
                .contains("- user/clippy-before-done run clippy")
        );
        assert!(!catalog.text.contains(BODY_TOKEN));
    }

    #[tokio::test]
    async fn skips_invalid_filename() {
        let tmp = tempdir::TempDir::new("mem-bad-name").unwrap();
        let workspace = tmp.path().join("workspace");
        write_memory(&workspace, "ok", MemoryKind::Fact, "kept");
        std::fs::write(
            workspace.join("Bad.md"),
            memory_file(MemoryKind::Fact, "rejected"),
        )
        .unwrap();
        let store = MemoryStore::load(MemoryRoots {
            workspace,
            user: None,
        })
        .await;
        let catalog = store.catalog().unwrap();
        assert!(catalog.text.contains("- workspace/ok kept"));
        assert!(!catalog.text.contains("rejected"));
        assert!(!catalog.text.contains("Bad"));
    }

    #[tokio::test]
    async fn skips_unparsable_file() {
        let tmp = tempdir::TempDir::new("mem-unparsable").unwrap();
        let workspace = tmp.path().join("workspace");
        write_memory(&workspace, "ok", MemoryKind::Fact, "kept");
        std::fs::write(workspace.join("broken.md"), "no frontmatter").unwrap();
        let store = MemoryStore::load(MemoryRoots {
            workspace,
            user: None,
        })
        .await;
        let catalog = store.catalog().unwrap();
        assert!(catalog.text.contains("- workspace/ok kept"));
        assert!(!catalog.text.contains("broken"));
        assert!(!catalog.text.contains("no frontmatter"));
    }

    #[tokio::test]
    async fn ignores_temp_non_md_and_nested_files() {
        let tmp = tempdir::TempDir::new("mem-ignore").unwrap();
        let workspace = tmp.path().join("workspace");
        write_memory(&workspace, "ok", MemoryKind::Fact, "kept");
        std::fs::write(
            workspace.join(".ok.md.tmp-1-1"),
            memory_file(MemoryKind::Fact, "temp file"),
        )
        .unwrap();
        std::fs::write(
            workspace.join("notes.txt"),
            memory_file(MemoryKind::Fact, "plain text"),
        )
        .unwrap();
        let nested = workspace.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(
            nested.join("hidden-fact.md"),
            memory_file(MemoryKind::Fact, "nested fact"),
        )
        .unwrap();
        let store = MemoryStore::load(MemoryRoots {
            workspace,
            user: None,
        })
        .await;
        let catalog = store.catalog().unwrap();
        assert!(catalog.text.contains("- workspace/ok kept"));
        assert!(!catalog.text.contains("temp file"));
        assert!(!catalog.text.contains("plain text"));
        assert!(!catalog.text.contains("nested fact"));
    }

    #[tokio::test]
    async fn missing_directory_is_empty() {
        let tmp = tempdir::TempDir::new("mem-missing").unwrap();
        let store = MemoryStore::load(MemoryRoots {
            workspace: tmp.path().join("missing"),
            user: Some(tmp.path().join("also-missing")),
        })
        .await;
        assert!(store.catalog().is_none());
    }

    #[tokio::test]
    async fn read_sees_a_body_edited_after_load() {
        let tmp = tempdir::TempDir::new("mem-read-edit").unwrap();
        let workspace = tmp.path().join("workspace");
        let path = write_memory(
            &workspace,
            "proxy-requires-http2",
            MemoryKind::Fact,
            "proxy fact",
        );
        let store = MemoryStore::load(MemoryRoots {
            workspace,
            user: None,
        })
        .await;
        std::fs::write(
            &path,
            "---\nkind: fact\ndescription: proxy fact\n---\n\nedited body\n",
        )
        .unwrap();
        let memory = store
            .read(
                MemoryScope::Workspace,
                &MemoryId::new("proxy-requires-http2").unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(memory.body, "edited body\n");
        assert_eq!(memory.description, "proxy fact");
    }

    #[tokio::test]
    async fn read_unknown_id_is_not_found() {
        let tmp = tempdir::TempDir::new("mem-read-missing").unwrap();
        let store = MemoryStore::load(MemoryRoots {
            workspace: tmp.path().join("workspace"),
            user: None,
        })
        .await;
        let id = MemoryId::new("missing").unwrap();
        let err = store.read(MemoryScope::Workspace, &id).await.unwrap_err();
        assert_eq!(
            err,
            MemoryError::NotFound {
                scope: MemoryScope::Workspace,
                id: id.clone(),
            }
        );
        assert_eq!(err.to_string(), format!("{NOT_FOUND}: workspace/{id}"));
    }

    #[tokio::test]
    async fn read_user_scope_without_a_root_is_unavailable() {
        let tmp = tempdir::TempDir::new("mem-read-no-user").unwrap();
        let workspace = tmp.path().join("workspace");
        write_memory(&workspace, "shared-id", MemoryKind::Fact, "workspace only");
        let store = MemoryStore::load(MemoryRoots {
            workspace,
            user: None,
        })
        .await;
        let err = store
            .read(MemoryScope::User, &MemoryId::new("shared-id").unwrap())
            .await
            .unwrap_err();
        assert_eq!(err, MemoryError::UserScopeUnavailable);
        assert_eq!(err.to_string(), USER_SCOPE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn orders_by_mtime_without_sleeping() {
        let tmp = tempdir::TempDir::new("mem-mtime").unwrap();
        let workspace = tmp.path().join("workspace");
        let older = write_memory(&workspace, "older", MemoryKind::Fact, "old fact");
        let newer = write_memory(&workspace, "newer", MemoryKind::Fact, "new fact");
        // SetFileTime needs FILE_WRITE_ATTRIBUTES; a read-only handle is denied on Windows.
        for (path, secs) in [(&older, 10), (&newer, 20)] {
            File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
                .unwrap();
        }
        let store = MemoryStore::load(MemoryRoots {
            workspace,
            user: None,
        })
        .await;
        let catalog = store.catalog().unwrap();
        let new_at = catalog.text.find("- workspace/newer new fact").unwrap();
        let old_at = catalog.text.find("- workspace/older old fact").unwrap();
        assert!(new_at < old_at);
    }

    fn sample(id: &str, description: &str, body: &str, source: Option<&str>) -> Memory {
        Memory {
            id: MemoryId::new(id).unwrap(),
            kind: MemoryKind::Fact,
            description: description.to_owned(),
            body: body.to_owned(),
            scope: MemoryScope::Workspace,
            source: source.map(str::to_owned),
            metadata: Default::default(),
        }
    }

    async fn workspace_store(name: &str) -> (tempdir::TempDir, PathBuf, MemoryStore) {
        let tmp = tempdir::TempDir::new(name).unwrap();
        let workspace = tmp.path().join("workspace");
        let store = MemoryStore::load(MemoryRoots {
            workspace: workspace.clone(),
            user: None,
        })
        .await;
        (tmp, workspace, store)
    }

    #[tokio::test]
    async fn put_creates_a_memory() {
        let (_tmp, workspace, store) = workspace_store("mem-put-create").await;
        let outcome = store
            .put(sample("proxy-requires-http2", "proxy fact", "body\n", None))
            .await
            .unwrap();
        assert_eq!(outcome, PutOutcome::Created);
        assert!(workspace.join("proxy-requires-http2.md").is_file());
        assert!(
            store
                .catalog()
                .unwrap()
                .text
                .contains("- workspace/proxy-requires-http2 proxy fact")
        );
    }

    #[tokio::test]
    async fn put_replaced_quotes_a_file_written_behind_the_store() {
        let (_tmp, workspace, store) = workspace_store("mem-put-replace").await;
        store
            .put(sample(
                "proxy-requires-http2",
                "indexed fact",
                "body\n",
                None,
            ))
            .await
            .unwrap();
        std::fs::write(
            workspace.join("proxy-requires-http2.md"),
            "---\nkind: fact\ndescription: from disk\n---\n\nsecret\n",
        )
        .unwrap();
        let outcome = store
            .put(sample(
                "proxy-requires-http2",
                "revised fact",
                "new body\n",
                None,
            ))
            .await
            .unwrap();
        assert_eq!(
            outcome,
            PutOutcome::Replaced {
                previous_description: "from disk".into(),
            }
        );
    }

    #[tokio::test]
    async fn put_rejects_each_limit_by_name() {
        let (_tmp, workspace, store) = workspace_store("mem-put-limits").await;
        let long_description = "d".repeat(MAX_DESCRIPTION + 1);
        let err = store
            .put(sample("too-long", &long_description, "body", None))
            .await
            .unwrap_err();
        assert_eq!(err, MemoryError::DescriptionTooLong);
        assert_eq!(
            err.to_string(),
            format!("{DESCRIPTION_TOO_LONG} ({MAX_DESCRIPTION})")
        );
        assert!(!workspace.join("too-long.md").exists());

        let long_body = "b".repeat(MAX_BODY + 1);
        let err = store
            .put(sample("too-long", "ok", &long_body, None))
            .await
            .unwrap_err();
        assert_eq!(err, MemoryError::BodyTooLong);
        assert_eq!(err.to_string(), format!("{BODY_TOO_LONG} ({MAX_BODY})"));
        assert!(store.catalog().is_none());
    }

    #[tokio::test]
    async fn overflow_remains_searchable() {
        let (_tmp, _, store) = workspace_store("overflow").await;
        for n in 0..90 {
            store
                .put(sample(
                    &format!("m{n}"),
                    &"字".repeat(MAX_DESCRIPTION),
                    &format!("测试 [{n}]"),
                    None,
                ))
                .await
                .unwrap();
        }
        let catalog = store.catalog().unwrap();
        assert!(catalog.shown < 90 && catalog.text.chars().count() <= MAX_CATALOG_CHARS);
        assert_eq!(
            store.search("测试 [0]", None, None, 3).await[0].id.as_str(),
            "m0"
        );
    }

    #[tokio::test]
    async fn put_disk_failure_leaves_the_index_unchanged() {
        let (_tmp, workspace, store) = workspace_store("mem-put-disk").await;
        store
            .put(sample("kept", "kept fact", "body\n", None))
            .await
            .unwrap();
        let before = store.catalog();
        std::fs::remove_dir_all(&workspace).unwrap();
        std::fs::write(&workspace, "not a directory").unwrap();
        let err = store
            .put(sample("other", "other fact", "body\n", None))
            .await
            .unwrap_err();
        assert!(matches!(err, MemoryError::Io { .. }));
        assert_eq!(store.catalog(), before);
        assert!(before.unwrap().text.contains("kept fact"));
    }

    #[tokio::test]
    async fn put_persists_source() {
        let (_tmp, _workspace, store) = workspace_store("mem-put-source").await;
        store
            .put(sample(
                "proxy-requires-http2",
                "proxy fact",
                "body\n",
                Some("01J8Z"),
            ))
            .await
            .unwrap();
        let memory = store
            .read(
                MemoryScope::Workspace,
                &MemoryId::new("proxy-requires-http2").unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(memory.source.as_deref(), Some("01J8Z"));
    }

    #[tokio::test]
    async fn forget_removes_the_file_and_the_index_entry() {
        let (_tmp, workspace, store) = workspace_store("mem-forget").await;
        store
            .put(sample("proxy-requires-http2", "proxy fact", "body\n", None))
            .await
            .unwrap();
        store
            .put(sample("kept", "kept fact", "body\n", None))
            .await
            .unwrap();
        store
            .forget(
                MemoryScope::Workspace,
                &MemoryId::new("proxy-requires-http2").unwrap(),
            )
            .await
            .unwrap();
        assert!(!workspace.join("proxy-requires-http2.md").exists());
        let catalog = store.catalog().unwrap();
        assert!(!catalog.text.contains("proxy-requires-http2"));
        assert!(catalog.text.contains("- workspace/kept kept fact"));
    }

    #[tokio::test]
    async fn forget_unknown_id_is_not_found() {
        let (_tmp, workspace, store) = workspace_store("mem-forget-missing").await;
        store
            .put(sample("kept", "kept fact", "body\n", None))
            .await
            .unwrap();
        let before = store.catalog();
        let id = MemoryId::new("missing").unwrap();
        let err = store.forget(MemoryScope::Workspace, &id).await.unwrap_err();
        assert_eq!(
            err,
            MemoryError::NotFound {
                scope: MemoryScope::Workspace,
                id: id.clone(),
            }
        );
        assert_eq!(err.to_string(), format!("{NOT_FOUND}: workspace/{id}"));
        assert_eq!(store.catalog(), before);
        assert!(workspace.join("kept.md").is_file());
    }

    #[tokio::test]
    async fn changes_track_replacement_and_external_removal() {
        let (_tmp, root, store) = workspace_store("changes").await;
        let m = sample("a", "initial", "body", None);
        store.put(m.clone()).await.unwrap();
        store
            .put(sample("a", "changed", "body", None))
            .await
            .unwrap();
        assert!(!store.delta().unwrap().contains("initial"));
        std::fs::remove_file(root.join("a.md")).unwrap();
        assert!(store.forget(m.scope, &m.id).await.is_err());
        assert!(!store.contains(m.scope, &m.id));
        assert!(store.delta().unwrap().contains("workspace/a [removed]"));
        assert!(store.insert_candidate(m).await.is_err());
    }

    #[tokio::test]
    async fn candidate_cannot_overwrite_or_duplicate() {
        let (_tmp, root, store) = workspace_store("candidate").await;
        let m = sample("item", "build test command", "body", None);
        store.insert_candidate(m.clone()).await.unwrap();
        assert_eq!(
            store
                .put(sample("other", "build test command", "body", None))
                .await
                .unwrap(),
            PutOutcome::Duplicate {
                existing: m.id.clone()
            }
        );
        assert!(
            store
                .insert_candidate(sample("item", "different", "changed", None))
                .await
                .is_err()
        );
        assert!(
            store
                .insert_candidate(sample("other", "build test command here", "changed", None))
                .await
                .is_err()
        );
        let mut saved = store.read(m.scope, &m.id).await.unwrap();
        assert!(saved.metadata.timestamp.take().is_some());
        assert_eq!(saved, m);
        std::fs::write(root.join("bad.md"), "human notes").unwrap();
        assert!(
            store
                .put(sample("bad", "valid", "body", None))
                .await
                .is_err()
        );
        assert_eq!(
            std::fs::read_to_string(root.join("bad.md")).unwrap(),
            "human notes"
        );
        assert_eq!(
            store.put(sample("multi", "a\nb", "body", None)).await,
            Err(MemoryError::Multiline)
        );
    }

    #[tokio::test]
    async fn pins_and_reads_survive_reopen_without_rewriting_notes() {
        let tmp = tempdir::TempDir::new("usage").unwrap();
        let roots = || MemoryRoots {
            workspace: tmp.path().join("workspace"),
            user: Some(tmp.path().join("user")),
        };
        let store = MemoryStore::load(roots()).await;
        let m = sample("older", "old", "body", None);
        store.put(m.clone()).await.unwrap();
        store
            .put(sample("later", "new", "body", None))
            .await
            .unwrap();
        store.set_pin(m.scope, &m.id, true).await.unwrap();
        store.record_read(m.scope, &m.id).await;
        let reopened = MemoryStore::load(roots()).await;
        let entry = reopened
            .entries()
            .into_iter()
            .find(|e| e.id == m.id)
            .unwrap();
        assert!(entry.pinned && entry.reads == 1 && entry.last_read.is_some());
        let text = reopened.catalog().unwrap().text;
        assert!(text.find("workspace/older") < text.find("workspace/later"));
        reopened.set_pin(m.scope, &m.id, false).await.unwrap();
        let mut saved = reopened.read(m.scope, &m.id).await.unwrap();
        assert!(saved.metadata.timestamp.take().is_some());
        assert_eq!(saved, m);
    }

    #[tokio::test]
    async fn same_store_writes_are_serialized() {
        let (_tmp, _, store) = workspace_store("concurrent").await;
        let (left, right) = tokio::join!(
            store.put(sample("x", "one", "a", None)),
            store.put(sample("x", "two", "b", None))
        );
        assert_ne!(
            left.unwrap() == PutOutcome::Created,
            right.unwrap() == PutOutcome::Created
        );
        let entry = store.entries().pop().unwrap();
        assert_eq!(
            entry.description,
            store
                .read(entry.scope, &entry.id)
                .await
                .unwrap()
                .description
        );
    }

    #[tokio::test]
    async fn okf_upsert_preserves_extensions_and_reserves_bundle_files() {
        let tmp = tempdir::TempDir::new("okf").unwrap();
        let dir = tmp.path().join("memory");
        std::fs::create_dir_all(&dir).unwrap();
        let raw = "---\ntype: fact\ntitle: Build\ntags: [rust, cli]\nstale_after: 2050-01-01\nx-oven-session: before\nsources:\n  - id: ref\n    x-extra: [one, two]\n---\n\ntext";
        for id in ["build", "index", "log"] {
            std::fs::write(dir.join(format!("{id}.md")), raw).unwrap();
        }
        let store = MemoryStore::load(MemoryRoots {
            workspace: dir.clone(),
            user: None,
        })
        .await;
        assert_eq!(store.entries().len(), 1);
        assert_eq!(store.entries()[0].description, "Build");
        for id in ["index", "log"] {
            assert_eq!(MemoryId::new(id), Err(MemoryError::ReservedId));
        }
        let m = sample(
            "build",
            "new",
            "[Link](./abc.md#build) [same](/abc.md) [remote](https://test/a.md) `[inline](no.md)`",
            Some("after"),
        );
        store.put(m.clone()).await.unwrap();
        let read = store.read(m.scope, &m.id).await.unwrap();
        assert_eq!(
            read.metadata.extra["sources"][0]["x-extra"][1].as_str(),
            Some("two")
        );
        assert_eq!(read.metadata.tags.unwrap(), ["rust", "cli"]);
        assert_eq!(read.metadata.stale_after.as_deref(), Some("2050-01-01"));
        assert_eq!(read.source.as_deref(), Some("after"));
        assert_eq!(m.related(), vec![MemoryId::new("abc").unwrap()]);
        assert_eq!(std::fs::read_to_string(dir.join("index.md")).unwrap(), raw);
    }

    #[tokio::test]
    async fn okf_deprecation_preserves_old_source_and_is_searchable() {
        let (_tmp, dir, store) = workspace_store("okf-retire").await;
        let target = sample("target", "new", "new body", None);
        store.put(target.clone()).await.unwrap();
        let old = MemoryId::new("old").unwrap();
        let scope = target.scope;
        std::fs::write(
            dir.join("old.md"),
            "---\nkind: fact\nsource: session\ndescription: old\n---\n\nbody",
        )
        .unwrap();
        assert!(store.deprecate(scope, &old, Some(&old)).await.is_err());
        store
            .deprecate(scope, &old, Some(&target.id))
            .await
            .unwrap();
        let raw = std::fs::read_to_string(dir.join("old.md")).unwrap();
        assert!(
            raw.contains("type: fact")
                && raw.contains("x-oven-session: session")
                && !raw.contains("kind:")
        );
        let note = store.read(scope, &old).await.unwrap();
        assert_eq!(note.body, "body");
        assert_eq!(note.metadata.superseded_by.as_deref(), Some("/target.md"));
        assert_eq!(store.catalog().unwrap().shown, 1);
        assert!(!store.catalog().unwrap().text.contains("workspace/old"));
        assert_eq!(
            store
                .search_filtered("", None, None, &[], Some("deprecated"), 5)
                .await[0]
                .id,
            old
        );
        assert!(
            store
                .deprecate(scope, &target.id, Some(&old))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn okf_old_stats_still_protect_pinned_notes() {
        let tmp = tempdir::TempDir::new("okf-stats").unwrap();
        let user = tmp.path().join("memory");
        std::fs::create_dir_all(user.join(".stats")).unwrap();
        std::fs::write(user.join("note.md"), "---\ntype: fact\n---\n\nx").unwrap();
        std::fs::write(user.join(".stats/note.pin"), "").unwrap();
        std::fs::write(user.join(".stats/note.reads"), "4").unwrap();
        let store = MemoryStore::load(MemoryRoots {
            workspace: tmp.path().join("workspace"),
            user: Some(user),
        })
        .await;
        let entry = store.entries().pop().unwrap();
        assert!(entry.pinned && entry.reads == 4);
        store.record_read(entry.scope, &entry.id).await;
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("memory-stats/note.reads")).unwrap(),
            "5"
        );
    }
}
