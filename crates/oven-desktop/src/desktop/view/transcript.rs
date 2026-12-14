use super::markdown::{Block, Styles, Table, markdown};
use super::{Activity, Icon, Key, Row, RowKind, Theme, TranscriptContext, bar, column};
use crate::model::FileChange;
use gpui::{prelude::*, *};
use std::collections::HashSet;

fn current_line(text: &str) -> &str {
    text.rsplit(['\n', '\r']).next().unwrap_or_default()
}

pub(super) fn thinking_preview(text: &str, style: TranscriptContext) -> AnyElement {
    let t = style.theme;
    bar()
        .w_full()
        .h(px(40.))
        .px_6()
        .gap_2()
        .overflow_hidden()
        .child(div().size(px(6.)).rounded_full().bg(rgb(t.accent)))
        .child(t.muted(style.lang.get(Key::Thinking)).flex_shrink_0())
        .child(
            div()
                .min_w_0()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis_start()
                .text_size(px(13.))
                .text_color(rgb(t.muted))
                .child(current_line(text).to_owned()),
        )
        .into_any_element()
}

fn selection_styles(styles: Styles, selected: std::ops::Range<usize>, t: Theme) -> Styles {
    // Split at selection boundaries before assigning the background. GPUI
    // doesn't guarantee precedence when two highlights set the same color.
    combine_highlights(styles, [(selected.clone(), HighlightStyle::default())])
        .map(|(range, mut style)| {
            if selected.contains(&range.start) {
                style.background_color = Some(rgb(t.highlight).into());
            }
            (range, style)
        })
        .collect()
}

pub(super) fn diff(source: &str, t: Theme) -> Styles {
    let mut start = 0;
    source
        .split_inclusive('\n')
        .filter_map(|line| {
            let range = start..start + line.len();
            start += line.len();
            let color = match line.as_bytes().first()? {
                b'+' => t.added,
                b'-' => t.removed,
                _ => return None,
            };
            Some((
                range,
                HighlightStyle {
                    background_color: Some(rgb(color).into()),
                    ..Default::default()
                },
            ))
        })
        .collect()
}

pub struct FileList {
    pub state: ListState,
    expanded: HashSet<String>,
    // One header followed by a variable number of virtualized diff chunks.
    items: Vec<(usize, Option<usize>)>,
}

impl FileList {
    pub fn new(files: &[FileChange]) -> Self {
        let mut list = Self {
            state: ListState::new(0, ListAlignment::Top, px(200.)),
            expanded: HashSet::new(),
            items: vec![],
        };
        list.refresh(files);
        list
    }

    pub fn toggle(&mut self, path: &str, files: &[FileChange]) {
        if !self.expanded.remove(path) {
            self.expanded.insert(path.to_owned());
        }
        self.refresh(files);
    }

    pub fn refresh(&mut self, files: &[FileChange]) {
        let mut next = vec![];
        for (i, file) in files.iter().enumerate() {
            next.push((i, None));
            if self.expanded.contains(&file.path) {
                next.extend((0..file.chunks.len()).map(|j| (i, Some(j))));
            }
        }
        let prefix = self
            .items
            .iter()
            .zip(&next)
            .take_while(|(a, b)| a == b)
            .count();
        if prefix != self.items.len() || prefix != next.len() {
            self.state
                .splice(prefix..self.items.len(), next.len() - prefix);
        }
        self.items = next;
    }

    pub(super) fn render(
        &self,
        index: usize,
        files: &std::sync::Arc<Vec<FileChange>>,
        reading: &Reading,
        view: WeakEntity<crate::Desktop>,
        style: TranscriptContext,
    ) -> AnyElement {
        let TranscriptContext { lang, theme: t, .. } = style;
        let (i, part) = self.items[index];
        let file = &files[i];
        if let Some(j) = part {
            let chunk = &file.chunks[j];
            let mut block = column().w_full().px_6();
            if chunk.first {
                let label = if chunk.failed { Key::Failed } else { Key::Edit };
                block = block.child(
                    t.muted(format!("#{} · {}", chunk.attempt, lang.get(label)))
                        .text_color(rgb(if chunk.failed { t.bad } else { t.muted }))
                        .py_1(),
                );
            }
            if chunk.body.is_empty() {
                return block
                    .child(t.muted(lang.get(Key::NoDetail)))
                    .into_any_element();
            }
            let highlights = if chunk.failed {
                vec![]
            } else {
                diff(&chunk.body, t)
            };
            return reading.text(
                (index, 0),
                chunk.body.to_string(),
                highlights,
                (style, true),
                block,
                view,
            );
        }
        let path = file.path.clone();
        let open = self.expanded.contains(&path);
        let copy = files.clone();
        div()
            .w_full()
            .px_6()
            .py_2()
            .flex()
            .items_center()
            .gap_2()
            .text_size(px(13.))
            .child(
                t.button(
                    ("file", i),
                    lang.get(if open { Key::Collapse } else { Key::Expand }),
                    false,
                )
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, |app, cx| {
                        let Some(chat) = style.current(app) else {
                            return;
                        };
                        chat.changes.selection = None;
                        chat.files.toggle(&path, &chat.frame.history.files);
                        cx.notify();
                    });
                }),
            )
            .child(div().flex_1().truncate().child(file.path.clone()))
            .when(file.failures > 0, |d| {
                d.child(div().text_color(rgb(t.bad)).child(format!(
                    "{} {}",
                    lang.get(Key::Failed),
                    file.failures
                )))
            })
            .when(file.edits > 0, |d| {
                d.child(div().text_color(rgb(t.muted)).child(lang.edits(file.edits)))
                    .child(
                        div()
                            .text_color(rgb(t.good))
                            .child(format!("+{}", file.added)),
                    )
                    .child(
                        div()
                            .text_color(rgb(t.bad))
                            .child(format!("−{}", file.removed)),
                    )
                    .child(
                        t.button(("copy-file", i), lang.get(Key::Copy), false)
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy[i].diff()));
                            }),
                    )
            })
            .into_any_element()
    }
}

#[derive(Default)]
pub struct Reading {
    expanded: HashSet<usize>,
    selection: Option<((usize, usize), usize, usize, String)>,
}
impl Reading {
    pub fn end_turn(&mut self, start: usize) {
        self.expanded.retain(|&i| i < start);
    }

    fn contains(&self, index: (usize, usize), pos: Option<usize>) -> bool {
        self.selection.as_ref().is_some_and(|(part, a, b, _)| {
            *part == index && pos.is_some_and(|p| (*a.min(b)..=*a.max(b)).contains(&p))
        })
    }
    pub fn clear_selection(&mut self) {
        self.selection = None;
    }
    pub fn selected(&self, index: usize) -> Option<&str> {
        let ((row, _), a, b, s) = self.selection.as_ref()?;
        (*row == index && a != b).then(|| &s[*a.min(b)..*a.max(b)])
    }
    pub fn copy(&self, cx: &mut App) {
        if let Some((_, a, b, s)) = &self.selection
            && a != b
        {
            cx.write_to_clipboard(ClipboardItem::new_string(
                s[*a.min(b)..*a.max(b)].to_owned(),
            ));
        }
    }
    pub(super) fn row(
        &self,
        index: usize,
        row: &Row,
        position: usize,
        view: WeakEntity<crate::Desktop>,
        style: TranscriptContext,
        idle: bool,
    ) -> AnyElement {
        let TranscriptContext { theme: t, lang, .. } = style;
        let mut actions = bar().gap_0();
        if idle && let Some(key) = row.branch_action() {
            let (id, icon) = if key == Key::Edit {
                ("edit", Icon::New)
            } else {
                ("branch", Icon::Fork)
            };
            let target = view.clone();
            actions = actions.child(
                t.control((id, index))
                    .w(px(28.))
                    .aria_label(lang.get(if key == Key::Edit {
                        Key::EditBranch
                    } else {
                        key
                    }))
                    .text_color(rgb(t.muted))
                    .child(icon.draw(15.))
                    .on_click(move |_, w, cx| {
                        let _ = target.update(cx, |s, cx| {
                            if style.current(s).is_some() {
                                s.message_action(index, key, w, cx);
                            }
                        });
                    }),
            );
        }
        let copy_view = view.clone();
        let copy = t
            .control(("copy", index))
            .aria_label(lang.get(Key::Copy))
            .w(px(30.))
            .text_color(rgb(t.muted))
            .child(Icon::Copy.draw(15.))
            .on_click(move |_, _, cx| {
                let _ = copy_view.update(cx, |s, cx| {
                    if style.current(s).is_some() {
                        s.copy_message(index, false, cx);
                    }
                });
            });
        match &row.kind {
            RowKind::Skipped => bar()
                .justify_end()
                .px_6()
                .py_2()
                .child(t.muted(lang.get(Key::Skipped)))
                .into_any_element(),
            RowKind::User | RowKind::Reply => {
                let bubble = div()
                    .max_w(relative(1.0))
                    .min_w_0()
                    .text_size(px(15.))
                    .line_height(px(24.))
                    .bg(rgb(t.bubble))
                    .rounded(px(16.))
                    .rounded_br(px(6.))
                    .px_4()
                    .py(px(10.));
                bar()
                    .w_full()
                    .justify_end()
                    .items_end()
                    .px_6()
                    .py_3()
                    .gap_1()
                    .child(actions.child(copy))
                    .child(
                        column()
                            .flex_shrink(1.)
                            .min_w_0()
                            .max_w(relative(0.82))
                            .items_end()
                            .gap_2()
                            .children(row.images.iter().cloned().enumerate().map(|(i, image)| {
                                let preview = image.clone();
                                let view = view.clone();
                                div()
                                    .id(("history-image", index * 4 + i))
                                    .cursor_pointer()
                                    .on_click(move |_, _, cx| {
                                        let _ = view.update(cx, |s, cx| {
                                            s.preview = Some(preview.clone());
                                            cx.notify();
                                        });
                                    })
                                    .child(
                                        crate::desktop::images::picture(image, false, lang)
                                            .w(px(220.))
                                            .h(px(144.)),
                                    )
                            }))
                            .when(!row.body.is_empty(), |b| {
                                b.child(self.text(
                                    (index, 0),
                                    row.body.clone(),
                                    vec![],
                                    (style, false),
                                    bubble,
                                    view,
                                ))
                            }),
                    )
                    .into_any_element()
            }
            RowKind::Assistant | RowKind::Stopped | RowKind::Question(_) => {
                let header = bar()
                    .gap_2()
                    .child(Icon::Oven.draw(20.).text_color(rgb(t.ink)))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Oven"))
                    .when(matches!(row.kind, RowKind::Question(_)), |b| {
                        b.child(t.muted(lang.get(Key::Question)))
                    })
                    .when(row.kind == RowKind::Stopped, |b| {
                        b.child(t.muted(lang.get(Key::Stopped)))
                    });
                let mut message = column()
                    .id(("message", index))
                    .w_full()
                    .px_6()
                    .py_2()
                    .gap(px(10.))
                    .child(header);
                // Allocate one selection ID per text block or table cell.
                let mut part = 0;
                for block in markdown(&row.body, t) {
                    let mut container = column().w_full().text_size(px(15.)).line_height(px(25.));
                    let (language, block) = match block {
                        Block::Text(text) => (None, text),
                        Block::Heading(level, text) => {
                            use pulldown_cmark::HeadingLevel::*;
                            let size = match level {
                                H1 => 21.,
                                H2 => 19.,
                                _ => 17.,
                            };
                            container = container
                                .text_size(px(size))
                                .line_height(px(size + 8.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .when(part > 0, |b| b.mt_2());
                            (None, text)
                        }
                        Block::Code(language, text) => (Some(language), text),
                        Block::Table(table) => {
                            let count = table.rows.len() * table.columns.len();
                            message = message.child(self.table(
                                (index, part),
                                table,
                                style,
                                view.clone(),
                            ));
                            part += count;
                            continue;
                        }
                    };
                    let code = language.is_some();
                    if let Some(language) = language {
                        let source = block.text.clone();
                        container = container.bg(rgb(t.faint)).rounded_lg().child(
                            bar()
                                .pl_3()
                                .pr_1()
                                .child(t.muted(language).flex_1().truncate())
                                .child(
                                    t.button(("copy-code", part), lang.get(Key::Copy), false)
                                        .child(Icon::Copy.draw(14.))
                                        .on_click(move |_, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                source.clone(),
                                            ))
                                        }),
                                ),
                        );
                    }
                    message = message.child(self.text(
                        (index, part),
                        block.text,
                        block.styles,
                        (style, code),
                        container,
                        view.clone(),
                    ));
                    part += 1;
                }
                if let RowKind::Question(options) = &row.kind {
                    for option in options {
                        message = message.child(
                            div()
                                .rounded_md()
                                .bg(rgb(t.faint))
                                .py_1()
                                .px_3()
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(option.label.clone()),
                                )
                                .when_some(option.description.clone(), |b, text| {
                                    b.child(t.muted(text))
                                }),
                        );
                    }
                }
                message.child(actions.child(copy)).into_any_element()
            }
            RowKind::Thinking(_) | RowKind::Tool(_) => {
                let thinking = matches!(row.kind, RowKind::Thinking(_));
                let expanded = self.expanded.contains(&index);
                let toggle = view.clone();
                let label = match &row.kind {
                    RowKind::Thinking(Some(ms)) if *ms < 1000 => {
                        format!("{} · {ms} ms", lang.get(Key::Thought))
                    }
                    RowKind::Thinking(Some(ms)) => {
                        format!("{} · {:.1} s", lang.get(Key::Thought), *ms as f64 / 1000.)
                    }
                    RowKind::Thinking(None) => lang.get(Key::Thought).to_owned(),
                    RowKind::Tool(s) => Activity::tool_label(s, lang),
                    _ => lang.get(Key::Tool).to_owned(),
                };
                let header = bar()
                    .gap_1()
                    .text_size(px(13.))
                    .text_color(rgb(if row.failed { t.bad } else { t.muted }))
                    .child(
                        t.control(("expand", index))
                            .aria_expanded(expanded)
                            .flex_1()
                            .min_w_0()
                            .justify_start()
                            .px_2()
                            .child(if expanded { Icon::Up } else { Icon::Down }.draw(14.))
                            .when(row.running && !thinking, |b| {
                                b.child(lang.get(Key::Running))
                            })
                            .when(row.failed, |b| b.child(lang.get(Key::Failed)))
                            .when(!thinking && !row.failed && !row.running, |b| {
                                b.child(Icon::Check.draw(14.).text_color(rgb(t.ink)))
                            })
                            .child(div().flex_1().min_w_0().truncate().child(label))
                            .on_click(move |_, _, cx| {
                                let _ = toggle.update(cx, |app, cx| {
                                    let Some(chat) = style.current(app) else {
                                        return;
                                    };
                                    let open = &mut chat.reading.expanded;
                                    if !open.remove(&index) {
                                        open.insert(index);
                                    }
                                    chat.list.remeasure_items(position..position + 1);
                                    cx.notify()
                                });
                            }),
                    )
                    .child(copy);
                let block = column().w_full().px_6().py_1().child(header);
                if !expanded {
                    return block
                        .when(row.failed, |b| {
                            b.child(
                                t.muted(row.body.lines().next().unwrap_or_default().to_owned())
                                    .px_2()
                                    .truncate(),
                            )
                        })
                        .into_any_element();
                }
                let mut content = block;
                if thinking {
                    return content
                        .child(
                            self.text(
                                (index, 0),
                                row.body.clone(),
                                vec![(
                                    0..row.body.len(),
                                    HighlightStyle {
                                        color: Some(rgb(t.muted).into()),
                                        ..Default::default()
                                    },
                                )],
                                (style, false),
                                div()
                                    .w_full()
                                    .ml_2()
                                    .pl_3()
                                    .border_l_2()
                                    .border_color(rgb(t.line)),
                                view,
                            ),
                        )
                        .into_any_element();
                }
                if let RowKind::Tool(summary) = &row.kind
                    && !summary.is_empty()
                {
                    content = content.child(div().px_2().text_size(px(13.)).child(summary.clone()));
                }
                if let Some(detail) = &row.detail {
                    content = content.child(self.text(
                        (index, 1),
                        detail.clone(),
                        diff(detail, t),
                        (style, true),
                        div().w_full(),
                        view.clone(),
                    ));
                }
                if !row.body.is_empty() {
                    content = content
                        .child(t.muted(lang.get(Key::Tool)).px_2().pt_1())
                        .child(self.text(
                            (index, 0),
                            row.body.clone(),
                            vec![],
                            (style, true),
                            div().w_full(),
                            view,
                        ));
                }
                content.into_any_element()
            }
        }
    }
    fn table(
        &self,
        (index, first): (usize, usize),
        table: Table,
        style: TranscriptContext,
        view: WeakEntity<crate::Desktop>,
    ) -> Stateful<Div> {
        use pulldown_cmark::Alignment;

        let t = style.theme;
        let columns = table.columns.len();
        // Keep all rows in a single scroll viewport so the header stays aligned.
        let mut grid = column().w_full().min_w(px(120. * columns as f32));
        for (r, cells) in table.rows.into_iter().enumerate() {
            let mut row = div()
                .flex()
                .w_full()
                .flex_shrink_0()
                .id(("row", r))
                .role(Role::Row)
                .when(r == 0, |d| {
                    d.bg(rgb(t.surface)).font_weight(FontWeight::SEMIBOLD)
                })
                .when(r > 0, |d| d.border_t_1().border_color(rgb(t.line)))
                .when(r > 0 && r % 2 == 0, |d| d.bg(rgb(t.faint)));
            for (c, (cell, align)) in cells.into_iter().zip(&table.columns).enumerate() {
                let slot = div()
                    .id(("cell", c))
                    .role(if r == 0 {
                        Role::ColumnHeader
                    } else {
                        Role::Cell
                    })
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .when(c > 0, |d| d.border_l_1().border_color(rgb(t.line)));
                let content = div().w_full().px_3().py_2().text_align(match align {
                    Alignment::Center => TextAlign::Center,
                    Alignment::Right => TextAlign::Right,
                    Alignment::None | Alignment::Left => TextAlign::Left,
                });
                row = row.child(slot.child(self.text(
                    (index, first + r * columns + c),
                    cell.text,
                    cell.styles,
                    (style, false),
                    content,
                    view.clone(),
                )));
            }
            grid = grid.child(row);
        }
        div()
            .id(("table", first))
            .role(Role::Table)
            .w_full()
            .my_2()
            .border_1()
            .border_color(rgb(t.line))
            .rounded_lg()
            .overflow_x_scroll()
            .child(grid)
    }

    pub(super) fn text(
        &self,
        index: (usize, usize),
        body: String,
        mut styles: Styles,
        presentation: (TranscriptContext, bool),
        block: Div,
        view: WeakEntity<crate::Desktop>,
    ) -> AnyElement {
        let (style, tool) = presentation;
        let t = style.theme;
        if let Some((id, a, b, text)) = &self.selection
            && *id == index
            && a != b
            && body == *text
        {
            styles = selection_styles(styles, *a.min(b)..*a.max(b), t);
        }
        let styled = StyledText::new(body.clone()).with_highlights(styles);
        let layout = styled.layout().clone();
        let context_layout = layout.clone();
        let context_view = view.clone();
        let drag = layout.clone();
        let weak = view.clone();
        block
            .child(
                div()
                    .cursor_text()
                    .text_color(rgb(t.ink))
                    .when(tool, |d| {
                        d.bg(rgb(t.faint))
                            .rounded_md()
                            .p_3()
                            .font_family(if cfg!(windows) { "Consolas" } else { "Menlo" })
                            .text_size(px(13.))
                            .line_height(px(21.))
                    })
                    .on_mouse_down(MouseButton::Right, move |e, _, cx| {
                        if style.panel != super::Panel::Chat {
                            return;
                        }
                        let _ = context_view.update(cx, |app, cx| {
                            let Some(chat) = style.current(app) else {
                                return;
                            };
                            let pos = context_layout.index_for_position(e.position).ok();
                            if !chat.reading.contains(index, pos) {
                                chat.reading.clear_selection();
                            }
                            app.show_menu(
                                e.position,
                                super::super::menu::Subject::Message(index.0),
                            );
                            cx.stop_propagation();
                            cx.notify();
                        });
                    })
                    .on_mouse_down(MouseButton::Left, move |e, w, cx| {
                        let pos = body.floor_char_boundary(
                            layout.index_for_position(e.position).unwrap_or_else(|i| i),
                        );
                        let _ = weak.update(cx, |app, cx| {
                            if style.current(app).is_none() {
                                return;
                            }
                            app.focus.focus(w, cx);
                            app.reading_mut().selection = Some((index, pos, pos, body.clone()));
                            cx.notify();
                        });
                    })
                    .on_mouse_move(move |e, _, cx| {
                        if e.dragging() {
                            let _ = view.update(cx, |app, cx| {
                                if style.current(app).is_some()
                                    && let Some((id, _, end, text)) =
                                        &mut app.reading_mut().selection
                                    && *id == index
                                {
                                    *end = text.floor_char_boundary(
                                        drag.index_for_position(e.position).unwrap_or_else(|i| i),
                                    );
                                    cx.notify();
                                }
                            });
                        }
                    })
                    .child(styled),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Block, FileChange, FileList, diff, markdown};

    #[test]
    fn right_click_selection_stays_in_its_message_and_block() {
        let reading = super::Reading {
            selection: Some(((4, 1), 7, 1, "a中文b".into())),
            ..Default::default()
        };
        assert_eq!(reading.selected(4), Some("中文"));
        assert_eq!(reading.selected(3), None);
        assert!(reading.contains((4, 1), Some(4)));
        assert!(!reading.contains((4, 2), Some(4)));
        assert!(!reading.contains((4, 1), Some(0)));
    }

    #[test]
    fn thinking_preview_follows_stream_until_a_line_break() {
        let mut body = String::new();
        for (delta, expected) in [
            ("第一句。", "第一句。"),
            ("第二句！", "第一句。第二句！"),
            ("\r", ""),
            ("\n下一", "下一"),
            ("行", "下一行"),
            ("\n\n第三行\n第四行", "第四行"),
            ("\n", ""),
        ] {
            body.push_str(delta);
            assert_eq!(super::current_line(&body), expected);
        }
        let long = "👩‍💻".repeat(80);
        assert_eq!(super::current_line(&long), long);
    }

    #[test]
    fn finished_turn_closes_only_its_own_details() {
        let mut r = super::Reading::default();
        r.expanded.extend([1, 4, 6]);
        r.end_turn(4);
        assert_eq!(r.expanded.into_iter().collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn expanding_and_collapsing_keeps_later_files_in_order() {
        let mut files = vec![
            FileChange {
                path: "a.rs".into(),

                ..Default::default()
            },
            FileChange {
                path: "b.rs".into(),

                ..Default::default()
            },
        ];
        files[0].append("a", false);
        files[0].append("b", true);
        files[1].append("c", false);
        let mut list = FileList::new(&files);
        assert_eq!(list.state.item_count(), 2);
        list.expanded.insert("b.rs".into());
        list.expanded.insert("a.rs".into());
        list.refresh(&files);
        assert_eq!(list.state.item_count(), 5);
        files[0].append("d", false);
        list.refresh(&files);
        assert_eq!(list.items[3], (0, Some(2)));
        assert_eq!(list.items[4], (1, None));
        list.expanded.remove("a.rs");
        list.refresh(&files);
        assert_eq!(list.state.item_count(), 3);
        assert_eq!(list.items, [(0, None), (1, None), (1, Some(0))]);
    }

    #[test]
    fn selection_preserves_markdown_inside_and_outside_the_range() {
        let t = super::Theme::new(gpui::WindowAppearance::Light);
        let Block::Text(block) = markdown("**中文** 和 `code` *end*", t).remove(0) else {
            panic!("expected text")
        };
        let start = block.text.find('文').unwrap();
        let end = block.text.find("de").unwrap();
        let styles = super::selection_styles(block.styles, start..end, t);
        let spans: Vec<_> = styles.iter().map(|(r, _)| &block.text[r.clone()]).collect();
        assert_eq!(spans, ["中", "文", " 和 ", "co", "de", "end"]);
        for (range, style) in &styles {
            if (start..end).contains(&range.start) {
                assert_eq!(style.background_color, Some(gpui::rgb(t.highlight).into()));
            }
        }
        assert_eq!(styles[1].1.font_weight, Some(gpui::FontWeight::BOLD));
        assert_eq!(styles[3].1.color, Some(gpui::rgb(t.accent).into()));
        assert_eq!(
            styles[4].1.background_color,
            Some(gpui::rgb(t.faint).into())
        );
        assert_eq!(styles[5].1.font_style, Some(gpui::FontStyle::Italic));
    }

    #[test]
    fn formatted_ranges_preserve_unicode() {
        let t = super::Theme::new(gpui::WindowAppearance::Light);
        let blocks = markdown(
            "# 示例\n\n**中文** 和 `code`\n\n```rust\nlet x = 1;\n```",
            t,
        );
        let Block::Text(block) = &blocks[1] else {
            panic!("expected text")
        };
        let text = &block.text;
        let ranges = &block.styles;
        assert!(text.contains("中文 和 code"));
        assert!(ranges.iter().any(|(r, _)| &text[r.clone()] == "中文"));
        let edits = "- 旧\n+ 新";
        let colors = diff(edits, t);
        assert_eq!(colors.len(), 2);
        assert_eq!(&edits[colors[1].0.clone()], "+ 新");
    }
}
