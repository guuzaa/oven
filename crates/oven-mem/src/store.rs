mod bundle;
mod index;
use index::Index;
pub use index::{TopicEntry, TopicPage};

mod search;
mod usage;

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
    frozen: std::sync::OnceLock<crate::CatalogCounts>,
    index: RwLock<Index>,
}

impl MemoryStore {
    pub async fn load(roots: MemoryRoots) -> Self {
        // Keep the filesystem traversal off the async executor without
        // dispatching a blocking task for every stat, read and pin lookup.
        tokio::task::spawn_blocking(move || Self::load_from_disk(roots))
            .await
            .expect("memory scan worker failed")
    }

    fn load_from_disk(roots: MemoryRoots) -> Self {
        let mut index = Index::default();
        let mut load = |dir: &Path, scope| {
            let load_stats = usage::load_stats(&roots, scope);
            scan_root(dir, scope, index_entry, |prefix, entries| {
                index.ensure_folder(scope, prefix);
                for mut entry in entries {
                    load_stats(&mut entry);
                    index.insert(entry);
                }
            });
        };
        load(&roots.workspace, MemoryScope::Workspace);
        if let Some(user) = &roots.user {
            load(user, MemoryScope::User);
        }
        Self::from_index(roots, index)
    }

    /// Read workspace notes for an editor in ID order. This uses the same
    /// validation as the index, without loading usage statistics or opening
    /// each file a second time to retrieve its body.
    pub async fn workspace_notes(root: PathBuf) -> io::Result<Vec<Memory>> {
        tokio::task::spawn_blocking(move || {
            let mut rows = Vec::new();
            scan_root(
                &root,
                MemoryScope::Workspace,
                |memory, _| memory,
                |_, notes| rows.extend(notes),
            );
            rows.sort_unstable_by(|a, b| a.id.cmp(&b.id));
            rows
        })
        .await
        .map_err(io::Error::other)
    }

    fn from_index(roots: MemoryRoots, index: Index) -> Self {
        Self {
            roots,
            mutation: Default::default(),
            changes: Default::default(),
            frozen: Default::default(),
            index: RwLock::new(index),
        }
    }

    pub async fn read(&self, scope: MemoryScope, id: &MemoryId) -> Result<Memory, MemoryError> {
        let path = self.path(scope, id).await?;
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

    /// Update a note from an editor without replacing a newer on-disk revision.
    /// Returns false when the note changed since the editor opened it.
    pub async fn edit_if_unchanged(
        &self,
        original: &Memory,
        description: String,
        body: String,
        deprecate: bool,
    ) -> Result<bool, MemoryError> {
        let _guard = self.mutation.lock().await;
        let mut current = self.read(original.scope, &original.id).await?;
        if &current != original {
            return Ok(false);
        }
        current.description = description.trim().to_owned();
        current.body = body;
        crate::format::validate(&current.description, &current.body)?;
        if deprecate && current.metadata.current() {
            current.metadata.status = Some("deprecated".into());
            current.metadata.superseded_by = None;
        }
        self.publish(current, false).await?;
        Ok(true)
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
        let path = self.path(memory.scope, &memory.id).await?;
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
            for entry in self
                .siblings(&memory)
                .into_iter()
                .filter(|e| e.kind == memory.kind && e.description == memory.description)
            {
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
        let path = self.path(memory.scope, &memory.id).await?;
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
        self.note_written(&memory, &path).await;
        self.refresh_listing(memory.scope, &memory.id).await;
        Ok(())
    }

    async fn note_written(&self, memory: &Memory, path: &Path) {
        let modified = fs::metadata(path)
            .await
            .ok()
            .and_then(|meta| meta.modified().ok())
            .unwrap_or_else(SystemTime::now);
        self.upsert(memory, modified);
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
        let modified = fs::metadata(self.path(scope, id).await?)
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
        let path = self.path(scope, id).await?;
        match fs::remove_file(&path).await {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                if self.contains(scope, id) {
                    self.remove_index(scope, id).await;
                    self.record_change(scope, id, None);
                    self.refresh_listing(scope, id).await;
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
        self.refresh_listing(scope, id).await;
        Ok(())
    }

    /// The catalog as the model receives it: its text, and how many of the
    /// indexed memories it holds.
    pub fn catalog(&self) -> Option<Catalog> {
        let guard = self
            .index
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        render_refs(guard.notes.values())
    }

    pub async fn path(&self, scope: MemoryScope, id: &MemoryId) -> Result<PathBuf, MemoryError> {
        let root = self.scope_root(scope)?;
        let path = memory_path(root, id);
        bundle::check_path(root, &path)
            .await
            .map_err(|e| MemoryError::Io {
                message: e.to_string(),
            })?;
        Ok(path)
    }

    /// Whether a memory with this scope and id is in the index.
    pub fn contains(&self, scope: MemoryScope, id: &MemoryId) -> bool {
        let guard = self
            .index
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.notes.contains_key(&(scope, id.clone()))
    }

    /// The scopes a memory id is indexed under, in scope order.
    pub fn scopes_of(&self, id: &MemoryId) -> Vec<MemoryScope> {
        let guard = self
            .index
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        [MemoryScope::Workspace, MemoryScope::User]
            .into_iter()
            .filter(|scope| guard.notes.contains_key(&(*scope, id.clone())))
            .collect()
    }

    pub fn entries(&self) -> Vec<IndexEntry> {
        let guard = self
            .index
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.notes.values().cloned().collect()
    }

    fn upsert(&self, memory: &Memory, modified: SystemTime) {
        let mut guard = self
            .index
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let prior = guard.notes.get(&(memory.scope, memory.id.clone()));
        let pinned = prior.is_some_and(|e| e.pinned);
        let reads = prior.map_or(0, |e| e.reads);
        let last_read = prior.and_then(|e| e.last_read);
        guard.insert(IndexEntry {
            scope: memory.scope,
            id: memory.id.clone(),
            kind: memory.kind,
            description: memory.description.clone(),
            modified,
            metadata: memory.metadata.indexed(),
            pinned,
            reads,
            last_read,
        });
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
        guard.remove(scope, id);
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

fn scan_root<T>(
    dir: &Path,
    scope: MemoryScope,
    convert: fn(Memory, SystemTime) -> T,
    mut visit: impl FnMut(&str, Vec<T>),
) {
    let mut pending = vec![String::new()];
    while let Some(prefix) = pending.pop() {
        match scan_folder(dir, &prefix, scope, convert) {
            Ok(folder) => {
                visit(&prefix, folder.notes);
                pending.extend(folder.children);
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => {
                warn!(path=%dir.join(&prefix).display(),error=%err,"memory directory unreadable")
            }
        }
    }
}

struct Directory<T = IndexEntry> {
    children: Vec<String>,
    notes: Vec<T>,
}

impl<T> Default for Directory<T> {
    fn default() -> Self {
        Self {
            children: vec![],
            notes: vec![],
        }
    }
}

fn index_entry(memory: Memory, modified: SystemTime) -> IndexEntry {
    IndexEntry {
        scope: memory.scope,
        id: memory.id,
        kind: memory.kind,
        description: memory.description,
        modified,
        metadata: memory.metadata.indexed(),
        pinned: false,
        reads: 0,
        last_read: None,
    }
}

async fn scan_directory(root: &Path, prefix: &str, scope: MemoryScope) -> io::Result<Directory> {
    let root = root.to_owned();
    let prefix = prefix.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut folder = scan_folder(&root, &prefix, scope, index_entry)?;
        folder.notes.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(folder)
    })
    .await?
}

fn scan_folder<T>(
    root: &Path,
    prefix: &str,
    scope: MemoryScope,
    convert: fn(Memory, SystemTime) -> T,
) -> io::Result<Directory<T>> {
    use std::fs;
    let mut folder = Directory::default();
    let dir = if prefix.is_empty() {
        root.to_owned()
    } else {
        root.join(prefix)
    };
    if fs::symlink_metadata(&dir)?.file_type().is_symlink() {
        return Err(io::Error::other("expected memory directory, found symlink"));
    }
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let path = entry.path();
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let relative = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        let ty = match entry.file_type() {
            Ok(ty) => ty,
            Err(error) => {
                warn!(path=%path.display(),%error,"unreadable memory entry");
                continue;
            }
        };
        if ty.is_dir() {
            // Leave room for a slash and a one-character filename.
            if relative.len() + 2 <= crate::MAX_ID && MemoryId::validate_segment(&name).is_ok() {
                folder.children.push(relative);
            }
            continue;
        }
        if !ty.is_file() {
            continue;
        }
        let Some(stem) = relative.strip_suffix(".md") else {
            continue;
        };
        let id = match MemoryId::new(stem) {
            Ok(id) => id,
            Err(MemoryError::ReservedId) => continue,
            Err(err) => {
                warn!(path=%path.display(),error=%err,"skipping invalid memory id");
                continue;
            }
        };
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() => meta,
            Ok(_) => continue,
            Err(err) => {
                warn!(path = %path.display(), error = %err, "skipping unreadable memory file");
                continue;
            }
        };
        let raw = match fs::read_to_string(&path) {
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
        folder.notes.push(convert(memory, modified));
    }
    folder.children.sort();
    Ok(folder)
}

fn memory_path(root: &Path, id: &MemoryId) -> PathBuf {
    root.join(format!("{}.{MARKDOWN_EXT}", id.as_str()))
}

impl MemoryStore {
    pub fn freeze_catalog(&self) -> Option<Catalog> {
        let catalog = self.catalog();
        let _ = self
            .frozen
            .set(catalog.as_ref().map(Catalog::counts).unwrap_or_default());
        catalog
    }

    pub fn current_count(&self) -> usize {
        self.index
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .notes
            .values()
            .filter(|e| e.metadata.current())
            .count()
    }

    pub fn frozen_counts(&self) -> Option<(usize, usize)> {
        self.frozen.get().map(|c| (c.shown, c.total))
    }

    pub fn frozen_summary(&self) -> Option<crate::CatalogCounts> {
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
    async fn editor_scan_matches_index_and_rereads_bodies_in_id_order() {
        let tmp = tempdir::TempDir::new("editor-scan").unwrap();
        let workspace = tmp.path().join("workspace");
        let user = tmp.path().join("user");
        let changed = write_memory(&workspace, "z", MemoryKind::Fact, "last");
        write_memory(
            &workspace.join("a"),
            "nested",
            MemoryKind::Preference,
            "first",
        );
        write_memory(&workspace, "index", MemoryKind::Fact, "reserved");
        write_memory(&user, "outside", MemoryKind::Fact, "other scope");
        std::fs::write(workspace.join("bad.md"), [0xff]).unwrap();
        let store = MemoryStore::load(MemoryRoots {
            workspace: workspace.clone(),
            user: Some(user),
        })
        .await;
        let mut expected = Vec::new();
        for entry in store
            .entries()
            .into_iter()
            .filter(|e| e.scope == MemoryScope::Workspace)
        {
            expected.push(store.read(entry.scope, &entry.id).await.unwrap());
        }
        let rows = MemoryStore::workspace_notes(workspace.clone())
            .await
            .unwrap();
        assert_eq!(rows, expected);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id.as_str(), "a/nested");
        std::fs::write(changed, memory_file(MemoryKind::Fact, "updated")).unwrap();
        let rows = MemoryStore::workspace_notes(workspace).await.unwrap();
        assert_eq!(rows[1].description, "updated");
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
    async fn loads_nested_notes_but_ignores_temp_and_non_markdown() {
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
        assert!(catalog.text.contains("workspace/nested/ (1 memory)"));
        assert!(!catalog.text.contains("hidden-fact"));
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
    async fn editor_preserves_source_and_rejects_changed_or_deleted_notes() {
        let (_tmp, _, store) = workspace_store("memory-editor").await;
        let note = sample("design", "before", "detail", Some("session-1"));
        store.put(note.clone()).await.unwrap();
        let before = store.read(note.scope, &note.id).await.unwrap();
        assert!(
            store
                .edit_if_unchanged(&before, "after".into(), "edited".into(), true)
                .await
                .unwrap()
        );
        assert!(
            !store
                .edit_if_unchanged(&before, "stale".into(), "".into(), false)
                .await
                .unwrap()
        );
        let after = store.read(note.scope, &note.id).await.unwrap();
        assert_eq!(after.source, note.source);
        assert_eq!(after.description, "after");
        assert_eq!(after.body.trim(), "edited");
        assert!(!after.metadata.current());
        store.forget(note.scope, &note.id).await.unwrap();
        assert!(
            store
                .edit_if_unchanged(&after, "restore".into(), "".into(), false)
                .await
                .is_err()
        );
        assert!(!store.contains(note.scope, &note.id));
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

    #[tokio::test]
    async fn nested_and_flat_notes_coexist_with_local_indexes() {
        let (_tmp, root, store) = workspace_store("memory-topics").await;
        let index = |name: &str| std::fs::read_to_string(root.join(name)).unwrap();
        let scope = MemoryScope::Workspace;
        for name in ["build", "rust/build", "python/build", "rust/ci/build"] {
            let note = sample(
                name,
                "test command",
                "[Test](test.md) [up](../lint.md) [root](/build.md) [bad](../../../out.md)",
                None,
            );
            assert_eq!(store.put(note).await.unwrap(), PutOutcome::Created);
        }
        let top = index("index.md");
        assert!(top.starts_with("---\nokf_version: \"0.3\""));
        assert!(
            top.contains("[build](build.md)")
                && top.contains("[rust](rust/)")
                && !top.contains("rust/build.md")
        );
        let rust = index("rust/index.md");
        assert!(!rust.starts_with("---"));
        assert!(rust.contains("[ci](ci/)") && rust.contains("[build](build.md)"));
        assert!(index("rust/ci/index.md").contains("[build](build.md)"));
        let id = MemoryId::new("rust/ci/build").unwrap();
        let related = store.read(scope, &id).await.unwrap().related();
        assert_eq!(
            related.iter().map(MemoryId::as_str).collect::<Vec<_>>(),
            ["rust/ci/test", "rust/lint", "build"]
        );
        store.set_pin(scope, &id, true).await.unwrap();
        store.record_read(scope, &id).await;
        let reopened = MemoryStore::load(MemoryRoots {
            workspace: root.clone(),
            user: None,
        })
        .await;
        assert_eq!(reopened.entries().len(), 4);
        assert!(reopened.entries().iter().all(|e| e.pinned == (e.id == id)));
        assert_eq!(
            reopened.search("rust/ci/build", None, None, 5).await[0].id,
            id
        );
        let target = MemoryId::new("python/build").unwrap();
        reopened.deprecate(scope, &id, Some(&target)).await.unwrap();
        assert_eq!(
            reopened
                .read(scope, &id)
                .await
                .unwrap()
                .metadata
                .superseded_by
                .as_deref(),
            Some("/python/build.md")
        );
        assert!(index("rust/ci/index.md").contains("deprecated"));
        reopened.forget(scope, &id).await.unwrap();
        assert!(!index("rust/ci/index.md").contains("build.md"));
        assert!(root.join("build.md").exists() && root.join("rust/build.md").exists());
    }

    #[tokio::test]
    async fn manual_index_rebuild_preserves_custom_content_and_legacy_notes() {
        let (_tmp, root, store) = workspace_store("memory-rebuild").await;
        let scope = MemoryScope::Workspace;
        write_memory(&root, "single", MemoryKind::Fact, "flat");
        write_memory(&root.join("topic"), "other", MemoryKind::Fact, "nested");
        let before = std::fs::read(root.join("single.md")).unwrap();
        let custom = "---\nokf_version: \"0.3\"\nx-meta: [1,2] # custom\n---\n\nMy notes\n";
        std::fs::write(root.join("index.md"), custom).unwrap();
        std::fs::write(root.join("topic/log.md"), "history").unwrap();
        for _ in 0..2 {
            assert_eq!(store.rebuild_index(scope).await.unwrap(), 2);
        }
        let text = std::fs::read_to_string(root.join("index.md")).unwrap();
        assert!(text.starts_with(custom));
        assert_eq!(text.matches("(single.md)").count(), 1);
        assert_eq!(before, std::fs::read(root.join("single.md")).unwrap());
        assert_eq!(
            std::fs::read_to_string(root.join("topic/log.md")).unwrap(),
            "history"
        );
        assert!(
            !std::fs::read_to_string(root.join("topic/index.md"))
                .unwrap()
                .contains("log.md")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn skips_linked_topics() {
        let (tmp, root, store) = workspace_store("memory-links").await;
        let other = tmp.path().join("other");
        write_memory(&other, "build", MemoryKind::Fact, "outside");
        std::fs::create_dir_all(&root).unwrap();
        std::os::unix::fs::symlink(&other, root.join("topic")).unwrap();
        std::os::unix::fs::symlink(other.join("build.md"), root.join("link.md")).unwrap();
        assert!(
            MemoryStore::workspace_notes(root.clone())
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            store
                .put(sample("topic/build", "new", "x", None))
                .await
                .is_err()
        );
        assert_eq!(
            store.rebuild_index(MemoryScope::Workspace).await.unwrap(),
            0
        );
        assert!(!other.join("index.md").exists());
    }

    #[tokio::test]
    async fn automatic_index_uses_cached_siblings_until_rebuild() {
        let (_tmp, root, store) = workspace_store("cached-siblings").await;
        let scope = MemoryScope::Workspace;
        store
            .put(sample("rust/a", "cached", "private body", None))
            .await
            .unwrap();
        let dir = root.join("rust");
        let index = || std::fs::read_to_string(dir.join("index.md")).unwrap();
        std::fs::write(dir.join("a.md"), memory_file(MemoryKind::Fact, "external")).unwrap();
        write_memory(&dir, "c", MemoryKind::Fact, "extra");
        store
            .put(sample("rust/b", "new", "other", None))
            .await
            .unwrap();
        assert!(index().contains("cached") && index().contains("(b.md)"));
        assert!(!index().contains("external") && !index().contains("extra"));
        let a = MemoryId::new("rust/a").unwrap();
        store.refresh_edited(scope, &a).await.unwrap();
        assert!(index().contains("external") && !index().contains("extra"));
        assert_eq!(store.rebuild_index(scope).await.unwrap(), 3);
        assert!(index().contains("extra"));
        assert!(
            store
                .list_topic(scope, "rust", 0, 20)
                .unwrap()
                .contains("rust/c")
        );
        assert!(store.catalog().unwrap().text.contains("rust/ (3 memories)"));
    }

    #[tokio::test]
    async fn topic_pages_use_current_metadata_without_fetching_bodies() {
        let (_tmp, root, store) = workspace_store("topic-pages").await;
        let scope = MemoryScope::Workspace;
        for name in ["rust/ci/test", "rust/build", "rust/flags", "ruby/gem"] {
            store
                .put(sample(name, name, "not in the list", None))
                .await
                .unwrap();
        }
        store
            .put(sample("rust/build", "revised", "new", None))
            .await
            .unwrap();
        let frozen = store.freeze_catalog().unwrap();
        assert!(frozen.text.contains("workspace/rust/ (3 memories)"));
        assert!(!frozen.text.contains("revised"));
        let first = store.list_topic(scope, "rust/", 0, 1).unwrap();
        assert!(first.contains("rust/ci/ (1 memory)") && first.contains("offset 1"));
        assert!(!first.contains("test"));
        std::fs::remove_file(root.join("rust/flags.md")).unwrap();
        let page = store.list_topic(scope, "rust", 1, 2).unwrap();
        assert!(page.contains("revised") && page.contains("rust/flags"));
        assert!(
            !page.contains("offset") && !page.contains("not in the list") && !page.contains("ruby")
        );
        assert!(
            store
                .list_topic(scope, "rust/ci", 0, 5)
                .unwrap()
                .contains("rust/ci/test")
        );
        let test = MemoryId::new("rust/ci/test").unwrap();
        store.deprecate(scope, &test, None).await.unwrap();
        store
            .forget(scope, &MemoryId::new("rust/build").unwrap())
            .await
            .unwrap();
        let root = store.list_topic(scope, "", 0, 5).unwrap();
        assert!(root.contains("rust/ (1 memory)"));
        assert!(
            !store
                .list_topic(scope, "rust", 0, 20)
                .unwrap()
                .contains("ci/")
        );
        assert_eq!(store.frozen_counts(), Some((0, 4)));
        assert!(store.list_topic(scope, "../rust", 0, 10).is_err());
    }
}
