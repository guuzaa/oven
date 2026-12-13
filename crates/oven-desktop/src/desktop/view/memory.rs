use super::*;
use oven_mem::{Memory, MemoryScope, MemoryStore};

pub(in crate::desktop) struct Notes {
    store: Arc<MemoryStore>,
    pub rows: Vec<Memory>,
    pub search: Entity<Field>,
    pub description: Entity<Field>,
    pub body: Entity<Field>,
    pub selected: Option<usize>,
    pub busy: bool,
    confirm: bool,
    error: Option<Caption>,
}

impl Notes {
    pub(in crate::desktop) fn new(store: Arc<MemoryStore>, cx: &mut Context<Desktop>) -> Self {
        let search = Field::new(Key::NoteSearch, false, cx);
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        Self {
            store,
            search,
            rows: vec![],
            selected: None,
            busy: false,
            confirm: false,
            error: None,
            description: Field::new(Key::NoteSummary, false, cx),
            body: Field::new(Key::NoteBody, false, cx),
        }
    }

    pub(super) fn focus(&self) -> &Entity<Field> {
        if self.selected.is_some() {
            &self.body
        } else {
            &self.search
        }
    }

    pub(in crate::desktop) fn select(&mut self, index: Option<usize>, cx: &mut App) {
        self.confirm = false;
        self.error = None;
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

async fn load(root: PathBuf) -> anyhow::Result<Vec<Memory>> {
    // Re-scan on open to pick up other sessions' edits and newly added notes.
    let store = MemoryStore::load(oven_mem::MemoryRoots {
        workspace: oven_app::dirs::memory_roots(&root).workspace,
        user: None,
    })
    .await;
    let mut rows = vec![];
    for entry in store
        .entries()
        .into_iter()
        .filter(|e| e.scope == MemoryScope::Workspace)
    {
        rows.push(store.read(entry.scope, &entry.id).await?);
    }
    Ok(rows)
}

impl Desktop {
    pub(in crate::desktop) fn open_notes(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        let chat = self.chats.get_mut(&id).unwrap();
        chat.switch_panel(Panel::Memory);
        self.refocus = true;
        cx.notify();
        if chat.notes.busy || chat.notes.selected.is_some() {
            return;
        }
        chat.notes.busy = true;
        chat.notes.error = None;
        let job = self.workers.rt.spawn(load(chat.root.clone()));
        cx.spawn(async move |view, cx| {
            let result = job.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = view.update(cx, |s, cx| {
                let Some(chat) = s.chats.get_mut(&id) else {
                    return;
                };
                chat.notes.busy = false;
                match result {
                    Ok(rows) => chat.notes.rows = rows,
                    Err(e) => chat.notes.error = Some(e.to_string().into()),
                }
                cx.notify()
            });
        })
        .detach();
    }

    pub(in crate::desktop) fn save_note(&mut self, expire: bool, cx: &mut Context<Self>) {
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
        let store = n.store.clone();
        let title = n.description.read(cx).text.clone();
        let body = n.body.read(cx).text.clone();
        let job = self.workers.rt.spawn(async move {
            if !store.edit_if_unchanged(&old, title, body, expire).await? {
                return Ok(None);
            }
            store.read(old.scope, &old.id).await.map(Some)
        });
        cx.spawn(async move |view, cx| {
            let result = job
                .await
                .map_err(anyhow::Error::from)
                .and_then(|r| r.map_err(Into::into));
            let _ = view.update(cx, |s, cx| {
                let Some(chat) = s.chats.get_mut(&id) else {
                    return;
                };
                let n = &mut chat.notes;
                n.busy = false;
                match result {
                    Ok(Some(note)) => {
                        n.rows[index] = note;
                        n.select(None, cx);
                        if s.active == Some(id) && chat.panel == Panel::Memory {
                            s.refocus = true;
                        }
                    }
                    Ok(None) => n.error = Some(Key::NoteChanged.into()),
                    Err(e) => n.error = Some(e.to_string().into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn notes_panel(&self, w: &Window, chat: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let n = &chat.notes;
        let mut panel = column()
            .flex_1()
            .p_5()
            .gap_2()
            .child(heading(self.t(Key::Memory)));
        if n.busy {
            return panel.child(t.muted(self.t(Key::NoteBusy)));
        }
        if let Some(e) = &n.error {
            panel = panel.child(t.muted(e.render(self.lang)).text_color(rgb(t.bad)));
        }
        if let Some(i) = n.selected {
            let row = &n.rows[i];
            let mut actions = bar()
                .child(self.action(
                    "cancel-note",
                    self.t(Key::CancelDelete),
                    false,
                    cx,
                    |c, cx| c.notes.select(None, cx),
                ))
                .child(div().flex_1());
            if row.metadata.current() {
                actions = actions.child(
                    t.button(
                        "expire",
                        self.t(if n.confirm {
                            Key::NoteConfirm
                        } else {
                            Key::NoteExpire
                        }),
                        false,
                    )
                    .text_color(rgb(t.bad))
                    .on_click(cx.listener(|s, _, _, cx| s.save_note(true, cx))),
                );
            }
            actions = actions.child(
                t.button("save-note", self.t(Key::NoteSave), true)
                    .on_click(cx.listener(|s, _, _, cx| s.save_note(false, cx))),
            );
            return panel
                .child(
                    column()
                        .id("note-editor")
                        .flex_1()
                        .gap_2()
                        .overflow_y_scroll()
                        .child(t.muted(format!(".oven/memory/{}.md", row.id)))
                        .children(
                            row.source
                                .as_ref()
                                .map(|v| t.muted(format!("{} · {v}", self.t(Key::NoteSource)))),
                        )
                        .child(self.t(Key::NoteSummary))
                        .child(t.field(&n.description, w, cx))
                        .child(self.t(Key::NoteBody))
                        .child(t.field(&n.body, w, cx)),
                )
                .child(actions);
        }
        let query = n.search.read(cx).text.trim().to_lowercase();
        let mut list = column().id("notes").flex_1().gap_2().overflow_y_scroll();
        let mut count = 0;
        for (i, row) in n
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| matches(r, &query))
        {
            count += 1;
            let label = if row.metadata.current() {
                row.id.to_string()
            } else {
                format!("{} · {}", self.t(Key::NoteOld), row.id)
            };
            list = list.child(
                column()
                    .id(("note", i))
                    .p_3()
                    .gap_1()
                    .rounded_lg()
                    .bg(rgb(t.surface))
                    .cursor_pointer()
                    .flex_shrink_0()
                    .hover(|d| d.bg(rgb(t.selected)))
                    .child(div().truncate().child(row.description.clone()))
                    .child(t.muted(label).truncate())
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let Some(id) = s.active else { return };
                        let n = &mut s.chats.get_mut(&id).unwrap().notes;
                        if !n.busy && i < n.rows.len() {
                            n.select(Some(i), cx);
                            s.refocus = true;
                            cx.notify()
                        }
                    })),
            );
        }
        panel
            .child(
                bar()
                    .child(div().flex_1().min_w_0().child(t.field(&n.search, w, cx)))
                    .child(
                        t.button("reload-notes", self.t(Key::Reload), false)
                            .on_click(cx.listener(|s, _, _, cx| s.open_notes(cx))),
                    ),
            )
            .when(count == 0, |d| d.child(t.muted(self.t(Key::NoteEmpty))))
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}
