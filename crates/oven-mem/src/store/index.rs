//! Directory membership and recursive counts share the note index's lock.
//! Only note IDs are duplicated. Bodies never enter either index.
use super::{Directory, IndexEntry, MemoryId, MemoryScope, MemoryStore};
use crate::MemoryError;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Folder {
    children: BTreeSet<String>,
    ids: BTreeSet<MemoryId>,
    current: usize,
}

#[derive(Default)]
pub(super) struct Index {
    pub(super) notes: BTreeMap<(MemoryScope, MemoryId), IndexEntry>,
    folders: BTreeMap<(MemoryScope, String), Folder>,
}

impl Index {
    pub(super) fn ensure_folder(&mut self, scope: MemoryScope, path: &str) {
        let mut child = path;
        while !child.is_empty() {
            let parent = child.rsplit_once('/').map_or("", |(parent, _)| parent);
            self.folders
                .entry((scope, parent.to_owned()))
                .or_default()
                .children
                .insert(child.to_owned());
            child = parent;
        }
        self.folders.entry((scope, path.to_owned())).or_default();
    }

    fn adjust_count(&mut self, scope: MemoryScope, mut path: &str, add: bool) {
        loop {
            let folder = self
                .folders
                .get_mut(&(scope, path.to_owned()))
                .expect("indexed parent");
            if add {
                folder.current += 1;
            } else {
                folder.current -= 1;
            }
            if path.is_empty() {
                break;
            }
            path = path.rsplit_once('/').map_or("", |(parent, _)| parent);
        }
    }

    pub(super) fn insert(&mut self, entry: IndexEntry) {
        let scope = entry.scope;
        let id = entry.id.clone();
        let current = entry.metadata.current();
        let old = self.notes.insert((scope, id.clone()), entry);
        let dir = id.directory();
        if old.is_none() {
            self.ensure_folder(scope, dir);
            self.folders
                .get_mut(&(scope, dir.to_owned()))
                .unwrap()
                .ids
                .insert(id.clone());
        }
        if current != old.is_some_and(|e| e.metadata.current()) {
            self.adjust_count(scope, dir, current);
        }
    }

    pub(super) fn remove(&mut self, scope: MemoryScope, id: &MemoryId) {
        if let Some(entry) = self.notes.remove(&(scope, id.clone())) {
            let dir = id.directory();
            self.folders
                .get_mut(&(scope, dir.to_owned()))
                .unwrap()
                .ids
                .remove(id);
            if entry.metadata.current() {
                self.adjust_count(scope, dir, false);
            }
        }
    }

    pub(super) fn directory(&self, scope: MemoryScope, path: &str) -> Directory {
        let Some(folder) = self.folders.get(&(scope, path.to_owned())) else {
            return Directory::default();
        };
        Directory {
            children: folder.children.iter().cloned().collect(),
            notes: folder
                .ids
                .iter()
                .map(|id| self.notes[&(scope, id.clone())].clone())
                .collect(),
        }
    }

    pub(super) fn replace_scope(&mut self, scope: MemoryScope, mut fresh: Index) {
        for (key, note) in &mut fresh.notes {
            if let Some(old) = self.notes.get(key) {
                note.pinned = old.pinned;
                note.reads = old.reads;
                note.last_read = old.last_read;
            }
        }
        self.notes.retain(|(s, _), _| *s != scope);
        self.folders.retain(|(s, _), _| *s != scope);
        self.notes.append(&mut fresh.notes);
        self.folders.append(&mut fresh.folders);
    }
}

impl MemoryStore {
    pub(super) fn siblings(&self, memory: &crate::Memory) -> Vec<IndexEntry> {
        self.index
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .directory(memory.scope, memory.id.directory())
            .notes
    }

    /// List one page of immediate children without reading memory files.
    pub fn list_topic(
        &self,
        scope: MemoryScope,
        path: &str,
        offset: usize,
        limit: usize,
    ) -> Result<String, MemoryError> {
        self.scope_root(scope)?;
        let path = path.strip_suffix('/').unwrap_or(path);
        if !path.is_empty() {
            for part in path.split('/') {
                MemoryId::validate_segment(part)?;
            }
            if path.len() + 2 > crate::MAX_ID {
                return Err(MemoryError::IdTooLong);
            }
        }
        let index = self.index.read().unwrap_or_else(|e| e.into_inner());
        let Some(folder) = index.folders.get(&(scope, path.to_owned())) else {
            return Ok("No current memories in this topic".into());
        };
        let children = folder
            .children
            .iter()
            .filter_map(|child| {
                let count = index.folders[&(scope, child.clone())].current;
                (count > 0).then_some((child, count))
            })
            .map(|(child, count)| {
                format!(
                    "- {scope}/{child}/ ({count} {})",
                    if count == 1 { "memory" } else { "memories" }
                )
            });
        let notes = folder
            .ids
            .iter()
            .map(|id| &index.notes[&(scope, id.clone())])
            .filter(|e| e.metadata.current())
            .map(|e| format!("- {scope}/{} ({}) {}", e.id, e.kind.as_str(), e.description));
        let limit = limit.clamp(1, 30);
        let mut lines: Vec<_> = children.chain(notes).skip(offset).take(limit + 1).collect();
        if lines.is_empty() {
            return Ok("No current memories on this page".into());
        }
        if lines.len() > limit {
            lines[limit] = format!(
                "More entries: repeat memory_list with offset {}",
                offset + limit
            );
        }
        Ok(lines.join("\n"))
    }
}
