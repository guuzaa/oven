use crate::desktop::{Caption, Desktop, Field, Key, LocalSessionId, Panel, runtime};
use crate::i18n::error::describe;
use gpui::{App, Context, Entity, PathPromptOptions, UniformListScrollHandle, Window};
use oven_app::{AgentMode, memory::Evidence};
use oven_mem::{Memory, MemoryKind, MemoryStore};
use runtime::memory::{load, preview, save};
use std::sync::Arc;
#[derive(Default)]
pub(in crate::desktop) struct Results {
    pub revision: u64,
    pub current: Option<bool>,
    pub query: String,
    pub cursor: Option<usize>,
    indices: Vec<usize>,
}

impl Results {
    fn filtered(&self) -> bool {
        self.current.is_some() || !self.query.is_empty()
    }

    fn rebuild(&mut self, rows: &[Memory]) {
        self.revision += 1;
        self.cursor = None;
        self.indices.clear();
        if self.filtered() {
            self.indices
                .extend(rows.iter().enumerate().filter_map(|(i, row)| {
                    (self
                        .current
                        .is_none_or(|current| row.metadata.current() == current)
                        && matches(row, &self.query))
                    .then_some(i)
                }));
        }
    }
    pub fn len(&self, total: usize) -> usize {
        if !self.filtered() {
            total
        } else {
            self.indices.len()
        }
    }
    pub fn index(&self, position: usize) -> usize {
        if !self.filtered() {
            position
        } else {
            self.indices[position]
        }
    }
}

fn matches(note: &Memory, query: &str) -> bool {
    [
        note.id.as_str(),
        &note.description,
        &note.body,
        note.source.as_deref().unwrap_or_default(),
    ]
    .iter()
    .any(|s| query.is_empty() || s.to_lowercase().contains(query))
}

pub(in crate::desktop) struct Notes {
    pub results: Results,
    pub scroll: UniformListScrollHandle,
    pub(in crate::desktop) store: Option<Arc<MemoryStore>>,
    pub rows: Vec<Memory>,
    pub search: Entity<Field>,
    pub description: Entity<Field>,
    pub body: Entity<Field>,
    pub selected: Option<usize>,
    pub busy: bool,
    pub(in crate::desktop) revision: Option<Key>,
    pub editing: bool,
    pub(in crate::desktop) confirm: bool,
    pub(in crate::desktop) importing: bool,
    pub(in crate::desktop) error: Option<Caption>,
}

impl Notes {
    pub(in crate::desktop) fn new(
        store: Option<Arc<MemoryStore>>,
        cx: &mut Context<Desktop>,
    ) -> Self {
        let search = Field::new(Key::NoteSearch, false, cx);
        cx.observe(&search, |s, field, cx| {
            if let Some(session) = s.sessions.values_mut().find(|c| c.notes.search == field) {
                let query = field.read(cx).text.trim().to_lowercase();
                if query != session.notes.results.query {
                    session.notes.results.query = query;
                    session.notes.results.rebuild(&session.notes.rows);
                    session.notes.scroll = UniformListScrollHandle::new();
                    cx.notify();
                }
            }
        })
        .detach();
        Self {
            store,
            search,
            rows: vec![],
            results: Results::default(),
            scroll: UniformListScrollHandle::new(),
            selected: None,
            busy: false,
            revision: None,
            editing: false,
            confirm: false,
            importing: false,
            error: None,
            description: Field::new(Key::NoteSummary, false, cx),
            body: Field::new(Key::NoteBody, false, cx),
        }
    }

    pub(in crate::desktop) fn focus(&self) -> Option<&Entity<Field>> {
        if self.selected.is_none() {
            Some(&self.search)
        } else {
            self.editing.then_some(&self.body)
        }
    }

    pub(in crate::desktop) fn back(&mut self, cx: &mut App) -> bool {
        let Some(index) = self.selected else {
            return false;
        };
        if !self.busy {
            let revision = self.revision;
            if self.editing && !self.importing {
                self.select(Some(index), cx);
                self.revision = revision;
            } else {
                self.select(None, cx);
            }
        }
        true
    }

    pub(in crate::desktop) fn select(&mut self, index: Option<usize>, cx: &mut App) {
        if self.importing && index.is_none() {
            self.rows.pop();
            self.importing = false;
        }
        self.revision = None;
        self.confirm = false;
        self.error = None;
        self.selected = index;
        if self.importing {
            self.edit(cx);
        } else if self.editing {
            self.editing = false;
            self.description
                .update(cx, |f, cx| f.set(String::new(), cx));
            self.body.update(cx, |f, cx| f.set(String::new(), cx));
        }
    }

    pub(in crate::desktop) fn filter(&mut self, current: Option<bool>) {
        self.results.current = current;
        self.results.rebuild(&self.rows);
        self.scroll = UniformListScrollHandle::new();
    }

    pub(in crate::desktop) fn release_list(&mut self) {
        // Reopening rescans the store. Keep any in-flight operation or draft.
        if !self.busy && self.selected.is_none() {
            self.rows = Vec::new();
            self.results.cursor = None;
            self.results.indices = Vec::new();
            self.scroll = UniformListScrollHandle::new();
        }
    }

    pub(in crate::desktop) fn edit(&mut self, cx: &mut App) {
        let Some(i) = self.selected else { return };
        self.editing = true;
        let row = &self.rows[i];
        self.description
            .update(cx, |f, cx| f.set(row.description.clone(), cx));
        self.body.update(cx, |f, cx| f.set(row.body.clone(), cx));
    }
}

impl Desktop {
    pub(in crate::desktop) fn copy_note(&mut self, id: LocalSessionId, cx: &mut Context<Self>) {
        let notes = &self.sessions[&id].notes;
        if let Some(i) = notes.selected
            && !notes.editing
        {
            self.copy_text(notes.rows[i].body.clone(), cx);
        }
    }

    pub(in crate::desktop) fn inspect_note(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        let session = self.sessions.get_mut(&id).unwrap();
        if session.frame.levels.permissions.settings.guard_context() {
            session.notes.error = Some(Caption::Diagnostic(
                Key::NoteSummary,
                "Memory disabled by session permissions".into(),
            ));
            cx.notify();
            return;
        }
        let n = &mut session.notes;
        if n.busy || index >= n.rows.len() || n.selected.is_some() {
            return;
        }
        n.select(Some(index), cx);
        self.refocus = true;
        cx.notify();
        let Some(evidence) = Evidence::from_note(&n.rows[index]) else {
            return;
        };
        let root = session.root.clone();
        let job = self.workers.rt.spawn(async move {
            let status = match evidence.changed(&root).await {
                Some(true) => Key::CodeChanged,
                Some(false) => Key::CodeMatches,
                None => Key::CodeUnknown,
            };
            (evidence, status)
        });
        cx.spawn(async move |view, cx| {
            let Ok((expected, status)) = job.await else {
                return;
            };
            let _ = view.update(cx, |s, cx| {
                let Some(session) = s.sessions.get_mut(&id) else {
                    return;
                };
                let n = &mut session.notes;
                if n.selected == Some(index)
                    && Evidence::from_note(&n.rows[index]) == Some(expected)
                {
                    n.revision = Some(status);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(in crate::desktop) fn compact_notes(&self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        self.confirm_warning(
            Key::CompactNotes,
            self.lang.get(Key::ConfirmCompact),
            Key::CompactNotes,
            w,
            cx,
            move |s, _, cx| {
                if s.memory_session() != Some(id) {
                    return;
                }
                let c = s.sessions.get_mut(&id).unwrap();
                if c.idle()
                    && c.frame.levels.mode == AgentMode::Agent
                    && c.slash("compact", String::new())
                {
                    c.switch_panel(Panel::Session);
                    s.close_settings(cx);
                }
            },
        );
    }

    fn finish_note_task(&mut self, id: LocalSessionId) -> Option<&mut Notes> {
        let notes = &mut self.sessions.get_mut(&id)?.notes;
        notes.busy = false;
        Some(notes)
    }

    pub(in crate::desktop) fn pick_note(&mut self, kind: MemoryKind, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        let session = self.sessions.get_mut(&id).unwrap();
        if session.frame.levels.permissions.settings.guard_context() {
            session.notes.error = Some(Caption::Diagnostic(
                Key::NoteSummary,
                "Memory disabled by session permissions".into(),
            ));
            cx.notify();
            return;
        }
        if session.notes.busy || session.notes.selected.is_some() {
            return;
        }
        let root = session.root.clone();
        let rt = self.workers.rt.handle().clone();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        session.notes.busy = true;
        cx.notify();
        let job = async move {
            let Some(path) = picker.await??.and_then(|mut p| p.pop()) else {
                return Ok::<_, anyhow::Error>(None);
            };
            rt.spawn_blocking(move || preview(&root, &path, kind))
                .await?
                .map(Some)
        };
        Self::on_task(job, cx, move |s, result, cx| {
            let Some(n) = s.finish_note_task(id) else {
                return;
            };
            match result {
                Ok(Some(note)) => {
                    n.rows.push(note);
                    n.importing = true;
                    n.select(Some(n.rows.len() - 1), cx);
                }
                Ok(None) => {}
                Err(e) => n.error = Some(describe(Key::NoteImportFailed, e)),
            }
            if s.memory_session() == Some(id) {
                s.refocus = true;
            }
        });
    }

    pub(in crate::desktop) fn reload_notes(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        let session = self.sessions.get_mut(&id).unwrap();
        if session.frame.levels.permissions.settings.guard_context() {
            session.notes.error = Some(Caption::Diagnostic(
                Key::NoteSummary,
                "Memory disabled by session permissions".into(),
            ));
            cx.notify();
            return;
        }
        if session.notes.busy || session.notes.selected.is_some() {
            return;
        }
        session.notes.busy = true;
        session.notes.error = None;
        let job = self.workers.rt.spawn(load(session.root.clone()));
        Self::on_result(job, cx, move |s, result, _| {
            let visible = s.memory_session() == Some(id);
            let Some(n) = s.finish_note_task(id) else {
                return;
            };
            if !visible {
                n.release_list();
                return;
            }
            match result {
                Ok(rows) => {
                    n.results.rebuild(&rows);
                    n.rows = rows;
                }
                Err(e) => n.error = Some(describe(Key::NotesLoadFailed, e)),
            }
        });
    }

    pub(in crate::desktop) fn save_note(&mut self, expire: bool, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        let session = self.sessions.get_mut(&id).unwrap();
        if session.frame.levels.permissions.settings.guard_context() {
            session.notes.error = Some(Caption::Diagnostic(
                Key::NoteSummary,
                "Memory disabled by session permissions".into(),
            ));
            cx.notify();
            return;
        }
        let n = &mut session.notes;
        let Some(index) = n.selected else { return };
        if n.busy || n.body.read(cx).composing() || n.description.read(cx).composing() {
            return;
        }
        if expire && !n.confirm {
            n.confirm = true;
            cx.notify();
            return;
        }
        n.busy = true;
        n.error = None;
        let old = n.rows[index].clone();
        let importing = n.importing;
        let store = n.store.clone();
        let root = session.root.clone();
        let title = n.description.read(cx).text.clone();
        let body = n.body.read(cx).text.clone();
        let job = self.workers.background(async move {
            // A minimal runtime profile can omit memory entirely. Build an
            // editor-only index on the first write in that case.
            let store = match store {
                Some(store) => store,
                None => runtime::memory::editor_store(&root).await,
            };
            let saved = save(store.clone(), old, importing, title, body, expire).await?;
            Ok::<_, oven_mem::MemoryError>((store, saved))
        });
        Self::on_result(job, cx, move |s, result, cx| {
            let visible = s.memory_session() == Some(id);
            let Some(n) = s.finish_note_task(id) else {
                return;
            };
            match result {
                Ok((store, Some(note))) => {
                    n.store = Some(store);
                    if n.importing {
                        n.results = Results::default();
                        n.scroll = UniformListScrollHandle::new();
                        n.search.update(cx, |f, cx| f.set(String::new(), cx));
                        n.importing = false;
                    }
                    n.rows[index] = note;
                    n.results.rebuild(&n.rows);
                    n.select(None, cx);
                    if visible {
                        s.refocus = true;
                    } else {
                        n.release_list();
                    }
                }
                Ok((_, None)) => n.error = Some(Key::NoteChanged.into()),
                Err(e) => n.error = Some(describe(Key::NoteSaveFailed, e)),
            }
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Results, load, matches};

    #[tokio::test]
    async fn filters_workspace_notes_by_body_or_source() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join(".oven/memory");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("test.md"),
            "---\nkind: fact\ndescription: 约定\nsource: README.md\n---\n\n分支名称\n",
        )
        .unwrap();
        let rows = load(root.path().into()).await.unwrap();
        assert_eq!(rows.len(), 1);
        for q in ["test", "分支", "readme", "约定"] {
            assert!(matches(&rows[0], q));
        }
        assert!(!matches(&rows[0], "unknown"));
        let mut rows = vec![rows[0].clone(), rows[0].clone()];
        rows[1].body = "Rust".into();
        let mut results = Results {
            query: "rust".into(),
            ..Default::default()
        };
        results.rebuild(&rows);
        assert_eq!(results.len(rows.len()), 1);
        assert_eq!(results.index(0), 1);
        results.cursor = Some(0);
        rows[1].metadata.status = Some("deprecated".into());
        results.current = Some(true);
        results.rebuild(&rows);
        assert_eq!(results.len(rows.len()), 0);
        assert_eq!(results.cursor, None);
        results.current = Some(false);
        results.rebuild(&rows);
        assert_eq!(results.index(0), 1);
        rows[1].body.clear();
        results.rebuild(&rows);
        assert_eq!(results.len(rows.len()), 0);
        results.query.clear();
        results.rebuild(&rows);
        assert_eq!(results.len(rows.len()), 1);
        results.current = None;
        results.rebuild(&rows);
        assert_eq!(results.len(rows.len()), 2);
        assert_eq!(results.index(0), 0);
    }
}
