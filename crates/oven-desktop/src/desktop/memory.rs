use super::*;
use oven_app::{AgentMode, memory::Evidence};
use oven_mem::{Memory, MemoryKind, MemoryStore};
use runtime::memory::{load, preview, save};
pub(super) struct Notes {
    store: Arc<MemoryStore>,
    pub rows: Vec<Memory>,
    pub search: Entity<Field>,
    pub description: Entity<Field>,
    pub body: Entity<Field>,
    pub selected: Option<usize>,
    pub busy: bool,
    pub(super) revision: Option<Key>,
    pub editing: bool,
    pub(super) confirm: bool,
    pub(super) importing: bool,
    pub(super) error: Option<Caption>,
}

impl Notes {
    pub(super) fn new(store: Arc<MemoryStore>, cx: &mut Context<Desktop>) -> Self {
        let search = Field::new(Key::NoteSearch, false, cx);
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        Self {
            store,
            search,
            rows: vec![],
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

    pub(super) fn focus(&self) -> Option<&Entity<Field>> {
        if self.selected.is_none() {
            Some(&self.search)
        } else {
            self.editing.then_some(&self.body)
        }
    }

    pub(super) fn back(&mut self, cx: &mut App) -> bool {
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

    pub(super) fn select(&mut self, index: Option<usize>, cx: &mut App) {
        if self.importing && index.is_none() {
            self.rows.pop();
            self.importing = false;
        }
        self.revision = None;
        self.confirm = false;
        self.error = None;
        self.editing = self.importing;
        self.selected = index;
        let row = index.map(|i| &self.rows[i]);
        self.description.update(cx, |f, cx| {
            f.set(row.map(|r| r.description.clone()).unwrap_or_default(), cx)
        });
        self.body.update(cx, |f, cx| {
            f.set(row.map(|r| r.body.clone()).unwrap_or_default(), cx)
        });
    }
}

impl Desktop {
    pub(super) fn inspect_note(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        let chat = self.chats.get_mut(&id).unwrap();
        let n = &mut chat.notes;
        if n.busy || index >= n.rows.len() || n.selected.is_some() {
            return;
        }
        n.select(Some(index), cx);
        self.refocus = true;
        cx.notify();
        let Some(evidence) = Evidence::from_note(&n.rows[index]) else {
            return;
        };
        let root = chat.root.clone();
        let job = self.workers.rt.spawn(async move {
            let status = match evidence.changed(&root).await {
                Some(true) => Key::CodeChanged,
                Some(false) => Key::CodeMatches,
                None => Key::CodeUnknown,
            };
            (evidence, status)
        });
        cx.spawn(async move |view, cx| {
            if let Ok((expected, status)) = job.await {
                let _ = view.update(cx, |s, cx| {
                    let Some(chat) = s.chats.get_mut(&id) else {
                        return;
                    };
                    let n = &mut chat.notes;
                    if n.selected == Some(index)
                        && Evidence::from_note(&n.rows[index]) == Some(expected)
                    {
                        n.revision = Some(status);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    pub(super) fn compact_notes(&self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        let prompt = w.prompt(
            PromptLevel::Warning,
            self.lang.get(Key::CompactNotes),
            Some(self.lang.get(Key::ConfirmCompact)),
            &[
                PromptButton::cancel(self.lang.get(Key::CancelDelete)),
                PromptButton::new(self.lang.get(Key::CompactNotes)),
            ],
            cx,
        );
        cx.spawn(async move |view, cx| {
            if matches!(prompt.await, Ok(1)) {
                let _ = view.update(cx, |s, cx| {
                    if s.active != Some(id) {
                        return;
                    }
                    let c = s.chats.get_mut(&id).unwrap();
                    if c.panel() == Panel::Memory
                        && c.idle()
                        && c.frame.levels.mode == AgentMode::Agent
                        && c.command(oven_app::Command::Submit {
                            input: oven_app::Input::Slash {
                                name: "compact".into(),
                                args: String::new(),
                            },
                        })
                    {
                        c.switch_panel(Panel::Chat);
                        s.refocus = true;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    pub(super) fn pick_note(&mut self, kind: MemoryKind, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        let chat = self.chats.get_mut(&id).unwrap();
        if chat.notes.busy || chat.notes.selected.is_some() {
            return;
        }
        let root = chat.root.clone();
        let rt = self.workers.rt.handle().clone();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        chat.notes.busy = true;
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
            let Some(chat) = s.chats.get_mut(&id) else {
                return;
            };
            let n = &mut chat.notes;
            n.busy = false;
            match result {
                Ok(Some(note)) => {
                    n.rows.push(note);
                    n.importing = true;
                    n.select(Some(n.rows.len() - 1), cx);
                }
                Ok(None) => {}
                Err(e) => n.error = Some(e.to_string().into()),
            }
            if s.active == Some(id) && chat.panel() == Panel::Memory {
                s.refocus = true;
            }
        });
    }

    pub(super) fn reload_notes(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        let chat = self.chats.get_mut(&id).unwrap();
        if chat.notes.busy || chat.notes.selected.is_some() {
            return;
        }
        chat.notes.busy = true;
        chat.notes.error = None;
        let job = self.workers.rt.spawn(load(chat.root.clone()));
        Self::on_result(job, cx, move |s, result, _| {
            let Some(chat) = s.chats.get_mut(&id) else {
                return;
            };
            chat.notes.busy = false;
            match result {
                Ok(rows) => chat.notes.rows = rows,
                Err(e) => chat.notes.error = Some(e.to_string().into()),
            }
        });
    }

    pub(super) fn save_note(&mut self, expire: bool, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        let n = &mut self.chats.get_mut(&id).unwrap().notes;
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
        let title = n.description.read(cx).text.clone();
        let body = n.body.read(cx).text.clone();
        let job = self
            .workers
            .background(save(store, old, importing, title, body, expire));
        Self::on_result(job, cx, move |s, result, cx| {
            let Some(chat) = s.chats.get_mut(&id) else {
                return;
            };
            let n = &mut chat.notes;
            n.busy = false;
            match result {
                Ok(Some(note)) => {
                    if n.importing {
                        n.search.update(cx, |f, cx| f.set(String::new(), cx));
                        n.importing = false;
                    }
                    n.rows[index] = note;
                    n.select(None, cx);
                    if s.active == Some(id) && chat.panel() == Panel::Memory {
                        s.refocus = true;
                    }
                }
                Ok(None) => n.error = Some(Key::NoteChanged.into()),
                Err(e) => n.error = Some(e.to_string().into()),
            }
        });
        cx.notify();
    }
}
