use super::*;
use crate::desktop::preferences::memory::Notes;
use oven_app::memory::Evidence;
use oven_mem::{Memory, MemoryKind};
fn excerpt(body: &str, query: &str) -> String {
    let line = body
        .lines()
        .find(|line| {
            !line.trim().is_empty() && (query.is_empty() || line.to_lowercase().contains(query))
        })
        .unwrap_or(body);
    let start = if query.is_empty() {
        0
    } else {
        let lower = line.to_lowercase();
        lower.find(query).map_or(0, |offset| {
            lower[..offset].chars().count().saturating_sub(18)
        })
    };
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
    use super::markdown::{self, RenderBlock};
    let mut content = column()
        .gap_3()
        .flex_shrink_0()
        .text_size(px(ui::BODY))
        .line_height(px(24.));
    let blocks = markdown::markdown(text, t);
    if blocks.is_empty() {
        return content.child(text.to_owned());
    }
    for block in blocks {
        let (style, rich) = match block {
            RenderBlock::Heading(_, rich) => (markdown::heading(div(), 17.), rich),
            RenderBlock::Text(rich) | RenderBlock::Image(_, rich) => (div(), rich),
            RenderBlock::Code(_, rich) => (markdown::code_block(div(), t).p_3(), rich),
            RenderBlock::Table(table) => {
                for (i, cells) in table.rows.into_iter().enumerate() {
                    content = content.child(
                        markdown::table_row(i).items_start().gap_2().children(
                            cells
                                .into_iter()
                                .map(|cell| markdown::table_cell().child(cell.styled())),
                        ),
                    );
                }
                continue;
            }
        };
        content = content.child(style.flex_shrink_0().child(rich.styled()));
    }
    content
}

impl Session {
    pub(in crate::desktop::view) fn can_compact_notes(&self) -> bool {
        self.idle()
            && self.frame.levels.mode == AgentMode::Agent
            && !self.frame.history.blocks.is_empty()
    }
}

impl Desktop {
    pub(super) fn notes_panel(&self, w: &Window, session: &Session, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let n = &session.notes;
        let mut panel = column()
            .flex_1()
            .p_4()
            .gap_2()
            .child(heading(self.t(Key::Memory)))
            .child(
                bar().child(
                    t.muted(oven_host::display_path(&session.root))
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis_start(),
                ),
            );
        if n.busy && n.selected.is_none() {
            return panel.child(t.muted(self.t(Key::NoteBusy)));
        }
        if n.selected.is_none()
            && let Some(e) = &n.error
        {
            panel = panel.child(t.muted(e.render(self.lang)).text_color(rgb(t.bad)));
        }
        // Imported drafts are appended to rows until saved or cancelled.
        let total = n.rows.len() - usize::from(n.importing);
        let count = n.results.len(total);
        panel
            .child(
                bar()
                    .child(div().flex_1().min_w_0().child(t.field(&n.search, w, cx)))
                    .child(
                        t.muted(format!("{count} / {total}"))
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
                    .flex_wrap()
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
                    .when(session.can_compact_notes(), |d| {
                        d.child(
                            t.button("compact-notes", self.t(Key::CompactNotes), false)
                                .text_color(rgb(t.accent))
                                .on_click(cx.listener(|s, _, w, cx| s.compact_notes(w, cx))),
                        )
                    }),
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
                let (icon, key) = if total == 0 {
                    (Icon::Folder, Key::NoteStart)
                } else {
                    (Icon::Search, Key::NoteEmpty)
                };
                d.child(t.empty_state(icon.draw(22.).text_color(rgb(t.muted)), self.t(key)))
            })
            .when(count > 0, |d| d.child(self.note_list(n, count, cx)))
    }
    fn note_list(&self, n: &Notes, count: usize, cx: &Context<Self>) -> impl IntoElement + use<> {
        let id = self.active.unwrap();
        uniform_list(
            "notes",
            count,
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                let n = &s.sessions[&id].notes;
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
        .w_full()
    }
    fn note_card(
        &self,
        id: LocalSessionId,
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
    pub(super) fn note_detail(
        &self,
        session: &Session,
        i: usize,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme;
        let n = &session.notes;
        let mut panel = column().p_4().gap_2();
        if n.busy {
            return panel.child(t.muted(self.t(Key::NoteBusy)));
        }
        if let Some(e) = &n.error {
            panel = panel.child(t.muted(e.render(self.lang)).text_color(rgb(t.bad)));
        }
        let row = &n.rows[i];
        let mut actions = bar().flex_shrink_0().child(div().flex_1());
        if !n.editing {
            let id = self.active.unwrap();
            actions = actions
                .child(
                    t.button("copy-note", self.t(Key::Copy), false)
                        .child(Icon::Copy.draw(14.))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if s.active == Some(id) {
                                s.copy_note(id, cx);
                            }
                        })),
                )
                .child(
                    self.action("edit-note", self.t(Key::Edit), true, cx, |c, cx| {
                        c.notes.edit(cx)
                    }),
                );
        } else {
            actions = actions.child(
                t.button("cancel-note", self.t(Key::CancelDelete), false)
                    .on_click(cx.listener(|s, _, _, cx| s.navigate_back(cx))),
            );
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
                        d.child(
                            ui::labeled_field(
                                self.t(Key::NoteSummary),
                                t.field(&n.description, w, cx),
                            )
                            .gap_2()
                            .flex_shrink_0(),
                        )
                        .child(
                            ui::labeled_field(self.t(Key::NoteBody), t.field(&n.body, w, cx))
                                .gap_2()
                                .flex_shrink_0(),
                        )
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
