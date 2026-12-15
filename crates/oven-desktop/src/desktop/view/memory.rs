use super::*;
use oven_app::memory::Evidence;
use oven_mem::{Memory, MemoryKind};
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

impl Desktop {
    pub(super) fn notes_panel(&self, w: &Window, chat: &Chat, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let n = &chat.notes;
        let mut panel = column().flex_1().p_5().gap_2().child(
            bar().child(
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
            let mut actions = bar().child(div().flex_1());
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
                            .on_click(cx.listener(|s, _, _, cx| s.reload_notes(cx))),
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
    use super::{excerpt, matches};
    use crate::runtime::memory::load;

    #[test]
    fn excerpt_finds_matching_line() {
        assert_eq!(
            excerpt("  第一行  \n  second   LINE", "line"),
            "second LINE"
        );
        assert_eq!(excerpt("第一行\n下一行", ""), "第一行");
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
