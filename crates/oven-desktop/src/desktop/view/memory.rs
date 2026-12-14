use super::*;
use oven_app::memory::Evidence;
use oven_mem::{Memory, MemoryId, MemoryKind, MemoryScope, MemoryStore, PutOutcome};
use std::path::Path;

pub(in crate::desktop) struct Notes {
    store: Arc<MemoryStore>,
    pub rows: Vec<Memory>,
    pub search: Entity<Field>,
    pub description: Entity<Field>,
    pub body: Entity<Field>,
    pub selected: Option<usize>,
    pub busy: bool,
    revision: Option<Key>,
    pub editing: bool,
    confirm: bool,
    importing: bool,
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

    pub(in crate::desktop) fn select(&mut self, index: Option<usize>, cx: &mut App) {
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

fn excerpt(body: &str, query: &str) -> String {
    let line = body
        .lines()
        .find(|line| {
            !line.trim().is_empty() && (query.is_empty() || line.to_lowercase().contains(query))
        })
        .unwrap_or(body);
    let lower = line.to_lowercase();
    let start = lower.find(query).map_or(0, |offset| {
        lower[..offset].chars().count().saturating_sub(18)
    });
    let mut snippet = line
        .chars()
        .skip(start)
        .take(120)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if start > 0 {
        snippet.insert(0, '…');
    }
    snippet
}

fn preview_body(text: &str, t: Theme) -> Div {
    use super::markdown::{Block, markdown};
    let mut content = column()
        .gap_3()
        .flex_shrink_0()
        .text_size(px(15.))
        .line_height(px(24.));
    let blocks = markdown(text, t);
    if blocks.is_empty() {
        return content.child(text.to_owned());
    }
    for block in blocks {
        let (style, rich) = match block {
            Block::Heading(_, rich) => (
                div().font_weight(FontWeight::SEMIBOLD).text_size(px(17.)),
                rich,
            ),
            Block::Text(rich) => (div(), rich),
            Block::Code(_, rich) => (div().bg(rgb(t.faint)).p_3().rounded_md(), rich),
            Block::Table(table) => {
                for (i, cells) in table.rows.into_iter().enumerate() {
                    content = content.child(
                        bar()
                            .items_start()
                            .when(i == 0, |b| b.font_weight(FontWeight::SEMIBOLD))
                            .children(cells.into_iter().map(|cell| {
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .child(StyledText::new(cell.text).with_highlights(cell.styles))
                            })),
                    );
                }
                continue;
            }
        };
        content = content.child(
            style
                .flex_shrink_0()
                .child(StyledText::new(rich.text).with_highlights(rich.styles)),
        );
    }
    content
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

fn preview(root: &Path, path: &Path, kind: MemoryKind) -> anyhow::Result<Memory> {
    use std::io::Read;
    let metadata = path.metadata()?;
    anyhow::ensure!(metadata.is_file(), "Select a text file");
    let mut text = String::new();
    const LIMIT: u64 = 256 * 1024;
    std::fs::File::open(path)?
        .take(LIMIT + 1)
        .read_to_string(&mut text)?;
    anyhow::ensure!(
        text.len() as u64 <= LIMIT && !text.contains('\0'),
        "Select UTF-8 text up to 256 KiB"
    );
    let body = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    anyhow::ensure!(!body.trim().is_empty(), "Empty file");
    let title = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .chars()
        .take(oven_mem::MAX_DESCRIPTION)
        .collect();
    let source = path
        .strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string();
    let category = match kind {
        MemoryKind::Preference => "instruction",
        MemoryKind::Fact => "reference",
    };
    Ok(Memory {
        id: MemoryId::new(&format!(
            "imports/{category}-{}",
            uuid::Uuid::new_v4().simple()
        ))?,
        kind,
        scope: MemoryScope::Workspace,
        description: title,
        body,
        source: Some(source),
        metadata: oven_mem::Metadata {
            tags: Some(vec![category.into()]),
            ..Default::default()
        },
    })
}

impl Desktop {
    fn inspect_note(&mut self, index: usize, cx: &mut Context<Self>) {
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

    fn compact_notes(&self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        let prompt = w.prompt(
            PromptLevel::Warning,
            self.t(Key::CompactNotes),
            Some(self.t(Key::ConfirmCompact)),
            &[
                PromptButton::cancel(self.t(Key::CancelDelete)),
                PromptButton::new(self.t(Key::CompactNotes)),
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
                    if c.panel == Panel::Memory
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

    fn pick_note(&mut self, kind: MemoryKind, cx: &mut Context<Self>) {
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
        cx.spawn(async move |view, cx| {
            let result: anyhow::Result<Option<Memory>> = async {
                let Some(path) = picker.await??.and_then(|mut p| p.pop()) else {
                    return Ok(None);
                };
                rt.spawn_blocking(move || preview(&root, &path, kind))
                    .await?
                    .map(Some)
            }
            .await;
            let _ = view.update(cx, |s, cx| {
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
                if s.active == Some(id) && chat.panel == Panel::Memory {
                    s.refocus = true;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::desktop) fn open_notes(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        self.navigation.cancel();
        self.clear_search(cx);
        if self.preferences.open {
            self.close_settings(cx);
        }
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
        let mut old = n.rows[index].clone();
        let importing = n.importing;
        let store = n.store.clone();
        let title = n.description.read(cx).text.clone();
        let body = n.body.read(cx).text.clone();
        let job = self.workers.rt.spawn(async move {
            if importing {
                old.description = title;
                old.body = body;
                if !matches!(
                    store.insert_candidate(old.clone()).await?,
                    PutOutcome::Created
                ) {
                    return Err(oven_mem::MemoryError::Conflict);
                }
            } else if !store.edit_if_unchanged(&old, title, body, expire).await? {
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
                        if n.importing {
                            n.search.update(cx, |f, cx| f.set(String::new(), cx));
                            n.importing = false;
                        }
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
        let mut panel = column().flex_1().p_5().gap_2().child(
            bar().gap_3().child(heading(self.t(Key::Memory))).child(
                t.muted(chat.root.display().to_string())
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_start(),
            ),
        );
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
                    self.t(if n.editing {
                        Key::CancelDelete
                    } else {
                        Key::GoBack
                    }),
                    false,
                    cx,
                    |c, cx| c.notes.select(None, cx),
                ))
                .child(div().flex_1());
            if !n.editing {
                let body = row.body.clone();
                actions = actions
                    .child(
                        t.button("copy-note", self.t(Key::Copy), false)
                            .child(Icon::Copy.draw(14.))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(body.clone()))
                            }),
                    )
                    .child(
                        self.action("edit-note", self.t(Key::Edit), true, cx, |c, _| {
                            c.notes.editing = true
                        }),
                    );
            } else {
                if !n.importing && row.metadata.current() {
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
            }
            return panel
                .child(
                    column()
                        .id(if n.editing {
                            "note-editor"
                        } else {
                            "note-preview"
                        })
                        .flex_1()
                        .gap_2()
                        .overflow_y_scroll()
                        .when(!n.editing, |d| d.child(heading(row.description.clone())))
                        .when(n.importing, |d| d.child(t.muted(self.t(Key::NoteReview))))
                        .child(t.muted(self.t(if row.kind == MemoryKind::Preference {
                            Key::NotePreference
                        } else {
                            Key::NoteFact
                        })))
                        .child(t.muted(format!(".oven/memory/{}.md", row.id)))
                        .children(
                            row.source
                                .as_ref()
                                .map(|v| t.muted(format!("{} · {v}", self.t(Key::NoteSource)))),
                        )
                        .when_some(Evidence::from_note(row), |d, e| {
                            d.child(t.muted(format!(
                                "Git · {}\n{}",
                                &e.commit[..12],
                                e.files.join("\n")
                            )))
                            .child(
                                t.muted(self.t(n.revision.unwrap_or(Key::NoteBusy)))
                                    .text_color(rgb(if n.revision == Some(Key::CodeChanged) {
                                        t.bad
                                    } else {
                                        t.muted
                                    })),
                            )
                        })
                        .when(!n.editing, |d| {
                            d.child(
                                preview_body(&row.body, t)
                                    .mt_2()
                                    .pt_3()
                                    .border_t_1()
                                    .border_color(rgb(t.line)),
                            )
                        })
                        .when(n.editing, |d| {
                            d.child(self.t(Key::NoteSummary))
                                .child(t.field(&n.description, w, cx))
                                .child(self.t(Key::NoteBody))
                                .child(t.field(&n.body, w, cx))
                        }),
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
                    .role(Role::Button)
                    .aria_label(row.description.clone())
                    .child(
                        bar()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(row.description.clone()),
                            )
                            .child(t.muted(self.t(if row.kind == MemoryKind::Preference {
                                Key::NotePreference
                            } else {
                                Key::NoteFact
                            }))),
                    )
                    .child(
                        div()
                            .text_size(px(14.))
                            .truncate()
                            .child(excerpt(&row.body, &query)),
                    )
                    .child(
                        t.muted(match &row.source {
                            Some(source) => format!("{label} · {source}"),
                            None => label,
                        })
                        .truncate(),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| s.inspect_note(i, cx))),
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
            .child(
                bar()
                    .gap_2()
                    .child(
                        t.button("import-instruction", self.t(Key::NoteInstruction), false)
                            .on_click(
                                cx.listener(|s, _, _, cx| s.pick_note(MemoryKind::Preference, cx)),
                            ),
                    )
                    .child(
                        t.button("import-reference", self.t(Key::NoteReference), false)
                            .on_click(cx.listener(|s, _, _, cx| s.pick_note(MemoryKind::Fact, cx))),
                    ),
            )
            .when(
                chat.idle()
                    && chat.frame.levels.mode == AgentMode::Agent
                    && !chat.frame.history.rows.is_empty(),
                |d| {
                    d.child(
                        t.button("compact-notes", self.t(Key::CompactNotes), false)
                            .on_click(cx.listener(|s, _, w, cx| s.compact_notes(w, cx))),
                    )
                },
            )
            .when(count == 0, |d| d.child(t.muted(self.t(Key::NoteEmpty))))
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::{MemoryKind, MemoryStore, excerpt, load, matches, preview};

    #[test]
    fn excerpt_finds_matching_line() {
        assert_eq!(
            excerpt("  第一行  \n  second   LINE", "line"),
            "second LINE"
        );
        assert_eq!(excerpt("第一行\n下一行", ""), "第一行");
    }

    #[tokio::test]
    async fn preview_requires_save_and_preserves_source_and_kind() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("项目 规则.md");
        std::fs::write(&path, "构建\r\n测试").unwrap();
        let note = preview(root.path(), &path, MemoryKind::Preference).unwrap();
        assert!(load(root.path().into()).await.unwrap().is_empty());
        assert_eq!(note.body, "构建\n测试");
        let store = MemoryStore::load(oven_mem::MemoryRoots {
            workspace: root.path().join(".oven/memory"),
            user: None,
        })
        .await;
        store.insert_candidate(note.clone()).await.unwrap();
        let saved = load(root.path().into()).await.unwrap().pop().unwrap();
        assert_eq!(saved.source.as_deref(), Some("项目 规则.md"));
        assert_eq!(saved.kind, MemoryKind::Preference);
        assert!(store.insert_candidate(note).await.is_err());
        std::fs::write(&path, [0, 1, 2]).unwrap();
        assert!(preview(root.path(), &path, MemoryKind::Fact).is_err());
    }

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
