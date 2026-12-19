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

/// Structured, current entries for UI and scripting clients.
#[derive(Debug, serde::Serialize)]
#[serde(untagged)]
pub enum TopicEntry {
    Folder {
        path: String,
        count: usize,
    },
    Note {
        id: String,
        kind: &'static str,
        description: String,
    },
}
#[derive(Debug, serde::Serialize)]
pub struct TopicPage {
    pub entries: Vec<TopicEntry>,
    pub next: Option<usize>,
}
impl MemoryStore {
    pub(super) fn siblings(&self, memory: &crate::Memory) -> Vec<IndexEntry> {
        self.index
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .directory(memory.scope, memory.id.directory())
            .notes
    }

    /// Legacy text API. The QuickJS tool consumes the structured page directly.
    pub fn list_topic(
        &self,
        scope: MemoryScope,
        path: &str,
        offset: usize,
        limit: usize,
    ) -> Result<String, MemoryError> {
        let Some(page) = self.topic_page(scope, path, offset, limit)? else {
            return Ok("No current memories in this topic".into());
        };
        if page.entries.is_empty() {
            return Ok("No current memories on this page".into());
        }
        let mut lines = page
            .entries
            .into_iter()
            .map(|entry| match entry {
                TopicEntry::Folder { path, count } => format!(
                    "- {scope}/{path}/ ({count} {})",
                    if count == 1 { "memory" } else { "memories" }
                ),
                TopicEntry::Note {
                    id,
                    kind,
                    description,
                } => format!("- {scope}/{id} ({kind}) {description}"),
            })
            .collect::<Vec<_>>();
        if let Some(next) = page.next {
            lines.push(format!(
                "More entries: repeat memory_list with offset {next}"
            ));
        }
        Ok(lines.join("\n"))
    }

    /// List immediate children without opening note files. None denotes a missing topic.
    pub fn topic_page(
        &self,
        scope: MemoryScope,
        path: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Option<TopicPage>, MemoryError> {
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
            return Ok(None);
        };
        let children = folder
            .children
            .iter()
            .filter_map(|child| {
                let count = index.folders[&(scope, child.clone())].current;
                (count > 0).then_some((child, count))
            })
            .map(|(child, count)| TopicEntry::Folder {
                path: child.clone(),
                count,
            });
        let notes = folder
            .ids
            .iter()
            .map(|id| &index.notes[&(scope, id.clone())])
            .filter(|e| e.metadata.current())
            .map(|e| TopicEntry::Note {
                id: e.id.to_string(),
                kind: e.kind.as_str(),
                description: e.description.clone(),
            });
        let limit = limit.clamp(1, 30);
        let mut entries: Vec<_> = children.chain(notes).skip(offset).take(limit + 1).collect();
        let next = (entries.len() > limit).then(|| offset + limit);
        entries.truncate(limit);
        Ok(Some(TopicPage { entries, next }))
    }
}
