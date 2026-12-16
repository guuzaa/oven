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
        .text_size(px(ui::BODY))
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
            Block::Code(_, rich) => (div().bg(rgb(t.faint)).p_3().rounded(px(ui::RADIUS)), rich),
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
            return self.note_detail(panel, chat, i, w, cx);
        }
        let count = n.results.len(n.rows.len());
        let id = self.active.unwrap();
        let list = uniform_list(
            "notes",
            count,
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                let n = &s.chats[&id].notes;
                range
                    .map(|position| {
                        let index = n.results.index(position);
                        div().h(px(98.)).child(s.note_card(
                            id,
                            index,
                            &n.rows[index],
                            &n.results.query,
                            n.results.cursor == Some(position),
                            cx,
                        ))
                    })
                    .collect()
            }),
        )
        .track_scroll(&n.scroll)
        .flex_1()
        .w_full();
        panel
            .child(
                bar()
                    .child(div().flex_1().min_w_0().child(t.field(&n.search, w, cx)))
                    .child(
                        t.muted(format!("{count} / {}", n.rows.len()))
                            .px_2()
                            .rounded(px(ui::RADIUS))
                            .bg(rgb(t.surface)),
                    )
                    .child(
                        t.button("reload-notes", self.t(Key::Reload), false)
                            .on_click(cx.listener(|s, _, _, cx| s.reload_notes(cx))),
                    ),
            )
            .child(
                bar()
                    .gap_1()
                    .child(
                        t.button("import-instruction", self.t(Key::NoteInstruction), false)
                            .bg(rgb(t.surface))
                            .on_click(
                                cx.listener(|s, _, _, cx| s.pick_note(MemoryKind::Preference, cx)),
                            ),
                    )
                    .child(
                        t.button("import-reference", self.t(Key::NoteReference), false)
                            .bg(rgb(t.surface))
                            .on_click(cx.listener(|s, _, _, cx| s.pick_note(MemoryKind::Fact, cx))),
                    )
                    .child(div().flex_1())
                    .when(
                        chat.idle()
                            && chat.frame.levels.mode == AgentMode::Agent
                            && !chat.frame.history.rows.is_empty(),
                        |d| {
                            d.child(
                                t.button("compact-notes", self.t(Key::CompactNotes), false)
                                    .text_color(rgb(t.accent))
                                    .on_click(cx.listener(|s, _, w, cx| s.compact_notes(w, cx))),
                            )
                        },
                    ),
            )
            .child(
                bar().gap_1().children(
                    [
                        ("all-notes", Key::NoteAll, None),
                        ("current-notes", Key::NoteCurrent, Some(true)),
                        ("old-notes", Key::NoteOld, Some(false)),
                    ]
                    .into_iter()
                    .map(|(id, key, filter)| {
                        let active = n.results.current == filter;
                        self.action(id, self.t(key), false, cx, move |c, _| {
                            c.notes.filter(filter)
                        })
                        .aria_selected(active)
                        .h(px(28.))
                        .when(active, |b| {
                            b.bg(rgb(t.selected))
                                .text_color(rgb(t.accent))
                                .font_weight(FontWeight::MEDIUM)
                        })
                    }),
                ),
            )
            .when(count == 0 && n.error.is_none(), |d| {
                let empty = n.rows.is_empty();
                d.child(
                    column()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .child(
                            if empty { Icon::Folder } else { Icon::Search }
                                .draw(22.)
                                .text_color(rgb(t.muted)),
                        )
                        .child(
                            t.muted(self.t(if empty {
                                Key::NoteStart
                            } else {
                                Key::NoteEmpty
                            }))
                            .text_center(),
                        ),
                )
            })
            .when(count > 0, |d| d.child(list))
    }
    fn note_card(
        &self,
        id: ChatId,
        i: usize,
        row: &Memory,
        query: &str,
        focused: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        let label = if row.metadata.current() {
            row.id.to_string()
        } else {
            format!("{} · {}", self.t(Key::NoteOld), row.id)
        };
        column()
            .id(("note", i))
            .h(px(90.))
            .px_3()
            .justify_center()
            .border_1()
            .border_color(rgb(t.line))
            .gap_1()
            .rounded(px(ui::RADIUS))
            .bg(rgb(t.page))
            .cursor_pointer()
            .flex_shrink_0()
            .hover(|d| d.bg(rgb(t.faint)).border_color(rgb(t.accent)))
            .role(Role::Button)
            .aria_label(row.description.clone())
            .aria_selected(focused)
            .when(focused, |d| {
                d.bg(rgb(t.selected)).border_color(rgb(t.focus))
            })
            .child(
                bar()
                    .child(Icon::Book.draw(15.).text_color(rgb(t.accent)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(row.description.clone()),
                    )
                    .child(
                        t.muted(self.t(if row.kind == MemoryKind::Preference {
                            Key::NotePreference
                        } else {
                            Key::NoteFact
                        }))
                        .px_2()
                        .rounded(px(ui::RADIUS))
                        .bg(rgb(t.surface))
                        .text_color(rgb(t.accent)),
                    ),
            )
            .child(
                div()
                    .text_size(px(14.))
                    .truncate()
                    .child(excerpt(&row.body, query)),
            )
            .child(
                t.muted(match &row.source {
                    Some(source) => format!("{label} · {source}"),
                    None => label,
                })
                .when(!row.metadata.current(), |d| d.text_color(rgb(t.bad)))
                .truncate(),
            )
            .on_click(cx.listener(move |s, _, _, cx| {
                if s.active == Some(id) {
                    s.inspect_note(i, cx);
                }
            }))
    }
    fn note_detail(
        &self,
        panel: Div,
        chat: &Chat,
        i: usize,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        let n = &chat.notes;
        let row = &n.rows[i];
        let mut actions = bar().child(div().flex_1());
        if !n.editing {
            let id = self.active.unwrap();
            actions = actions
                .child(
                    t.button("copy-note", self.t(Key::Copy), false)
                        .child(Icon::Copy.draw(14.))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if s.active == Some(id) {
                                s.chats[&id].notes.copy(cx);
                            }
                        })),
                )
                .child(
                    self.action("edit-note", self.t(Key::Edit), true, cx, |c, cx| {
                        c.notes.edit(cx)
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
        panel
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
            .child(actions)
    }
}

#[cfg(test)]
mod tests {
    use super::excerpt;

    #[test]
    fn excerpt_finds_matching_line() {
        assert_eq!(
            excerpt("  第一行  \n  second   LINE", "line"),
            "second LINE"
        );
        assert_eq!(excerpt("第一行\n下一行", ""), "第一行");
    }
}
