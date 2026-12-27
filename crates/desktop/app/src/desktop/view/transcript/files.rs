use super::*;
use crate::model::{FileChange, diff::Diff};
pub struct FileList {
    pub state: ListState,
    pub split: bool,
    expanded: HashSet<String>,
    attempts: HashMap<(usize, usize), (usize, Diff)>,
    // One header followed by a variable number of virtualized diff chunks.
    items: Vec<(usize, Option<usize>)>,
}

impl FileList {
    pub fn new(files: &[FileChange]) -> Self {
        let mut list = Self {
            state: ListState::new(0, ListAlignment::Top, px(200.)),
            split: false,
            attempts: HashMap::new(),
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

    pub fn reveal(&mut self, path: &str, files: &[FileChange]) {
        let Some(file) = files.iter().position(|f| f.path == path) else {
            return;
        };
        if self.expanded.insert(path.to_owned()) {
            self.refresh(files);
        }
        if let Some(index) = self.items.iter().position(|item| *item == (file, None)) {
            self.state.scroll_to(ListOffset {
                item_ix: index,
                offset_in_item: px(0.),
            });
        }
    }

    pub fn set_split(&mut self, split: bool, files: &[FileChange]) {
        self.split = split;
        self.rebuild(files);
        self.state.remeasure();
    }

    pub fn refresh(&mut self, files: &[FileChange]) {
        self.attempts.clear();
        self.rebuild(files);
    }

    fn rebuild(&mut self, files: &[FileChange]) {
        let mut next = vec![];
        for (i, file) in files.iter().enumerate() {
            next.push((i, None));
            if !self.expanded.contains(&file.path) {
                continue;
            }
            let parse = if file.kind.is_some() {
                Diff::workspace
            } else {
                Diff::edit
            };
            let mut start = 0;
            for chunks in file.chunks.chunk_by(|a, b| a.attempt == b.attempt) {
                let first = &chunks[0];
                let build = || {
                    let text = chunks
                        .iter()
                        .map(|c| c.body.as_ref())
                        .collect::<Vec<_>>()
                        .join("\n");
                    let diff = parse(text, &file.path);
                    (start, diff)
                };
                let count = if first.failed || first.body.is_empty() {
                    chunks.len()
                } else {
                    let (_, diff) = self
                        .attempts
                        .entry((i, first.attempt))
                        .or_insert_with(build);
                    diff.pages(self.split)
                };
                next.extend((start..start + count).map(|j| (i, Some(j))));
                start += chunks.len();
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

    pub(super) fn comparison(&self, index: usize, files: &[FileChange]) -> Option<(&Diff, usize)> {
        let &(file, Some(chunk)) = self.items.get(index)? else {
            return None;
        };
        let attempt = files[file].chunks[chunk].attempt;
        let (start, diff) = self.attempts.get(&(file, attempt))?;
        Some((diff, chunk - start))
    }

    pub(in crate::desktop::view) fn render(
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
            let mut block = column().w_full();
            if file.kind.is_some() && chunk.first && self.split && !chunk.body.is_empty() {
                block = block.child(comparison::headings(style, None));
            } else if file.kind.is_none() && chunk.first && self.split && !chunk.failed {
                block = block.child(comparison::headings(style, Some(chunk.attempt)));
            } else if file.kind.is_none() && chunk.first {
                let label = if chunk.failed { Key::Failed } else { Key::Edit };
                block = block.child(
                    t.muted(format!("#{} · {}", chunk.attempt, lang.get(label)))
                        .text_color(rgb(if chunk.failed { t.bad } else { t.muted }))
                        .px_3()
                        .py_1(),
                );
            }
            if chunk.body.is_empty() {
                return block
                    .child(
                        t.muted(lang.get(if file.kind.is_some() {
                            Key::NoPreview
                        } else {
                            Key::NoDetail
                        }))
                        .px_3(),
                    )
                    .into_any_element();
            }
            if let Some((diff, page)) = self.comparison(index, files) {
                return block
                    .child(reading.comparison(index, (diff, page), self.split, style, view))
                    .into_any_element();
            }
            return reading.text(
                (index, 0, 0),
                chunk.body.to_string(),
                vec![],
                (style, true),
                block.px_3(),
                view,
            );
        }
        let path = file.path.clone();
        let open = self.expanded.contains(&path);
        let copy = files.clone();
        let copy_view = view.clone();
        let open_view = view.clone();
        let open_path = path.clone();
        let label = oven_host::display_path(&path);
        div()
            .w_full()
            .px_3()
            .py_2()
            .bg(rgb(t.faint))
            .border_b_1()
            .border_color(rgb(t.line))
            .flex()
            .items_center()
            .gap_2()
            .text_size(px(13.))
            .child(
                t.icon_button(
                    ("file", i),
                    lang.get(if open { Key::Collapse } else { Key::Expand }),
                    branch_arrow(t.muted, 14., open),
                )
                .aria_expanded(open)
                .size(px(24.))
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, |app, cx| {
                        let Some(session) = style.current(app) else {
                            return;
                        };
                        session.changes.selection = None;
                        let shown = session.shown_files().clone();
                        session.files.toggle(&path, &shown);
                        cx.notify();
                    });
                }),
            )
            .child(
                div()
                    .id(("file-title", i))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .cursor_pointer()
                    .hover(move |b| b.text_color(rgb(t.accent)))
                    .on_click(move |_, w, cx| {
                        let _ = open_view.update(cx, |app, cx| {
                            let Some(c) = style.current(app) else { return };
                            let path = std::path::Path::new(&open_path);
                            let path = oven_host::project_relative(path, &c.root)
                                .unwrap_or(path)
                                .to_owned();
                            app.select_tool(Some(crate::desktop::Tool::Document(path)), w, cx);
                        });
                    })
                    .child(t.marquee(label)),
            )
            .when(file.failures > 0, |d| {
                d.child(div().text_color(rgb(t.bad)).child(format!(
                    "{} {}",
                    lang.get(Key::Failed),
                    file.failures
                )))
            })
            .when_some(file.kind, |d, kind| {
                let status = match kind {
                    oven_app::ChangeKind::Added => Key::FileAdded,
                    oven_app::ChangeKind::Deleted => Key::FileDeleted,
                    oven_app::ChangeKind::Modified => Key::FileModified,
                };
                d.child(t.muted(lang.get(status)))
            })
            .when(file.edits > 0, |d| {
                d.child(div().text_color(rgb(t.muted)).child(lang.edits(file.edits)))
            })
            .when(
                (file.kind.is_some() && !file.uncounted) || file.edits > 0,
                |d| d.child(results::counts(t, file.added, file.removed)),
            )
            .when(
                file.edits > 0
                    || file.kind.is_some()
                        && file.chunks.first().is_some_and(|c| !c.body.is_empty()),
                |d| {
                    d.child(
                        t.icon_button(("copy-file", i), lang.get(Key::Copy), Icon::Copy.draw(14.))
                            .size(px(24.))
                            .on_click(move |_, _, cx| {
                                let _ =
                                    copy_view.update(cx, |s, cx| s.copy_text(copy[i].diff(), cx));
                            }),
                    )
                },
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{FileChange, FileList};

    #[test]
    fn workspace_preview_pages_use_the_saved_hunk_location() {
        use oven_app::{ChangeKind, ChangedFile, TurnChanges};
        use std::sync::Arc;
        let snapshot = crate::model::WorkspaceChanges::new(
            &Arc::new(TurnChanges {
                files: 1,
                added: 150,
                inline: Some(
                    vec![ChangedFile {
                        undo_fingerprint: None,
                        path: "new.rs".into(),
                        kind: ChangeKind::Added,
                        lines: Some((150, 0)),
                        preview: Some(format!(
                            "@@ -100,0 +101,150 @@\n{}",
                            "+let value = 1;\n".repeat(150)
                        )),
                    }]
                    .into(),
                ),
                ..Default::default()
            }),
            None,
        );
        let files = snapshot.files();
        let mut list = FileList::new(&files);
        list.reveal("new.rs", &files);
        for split in [false, true] {
            list.set_split(split, &files);
            assert_eq!(list.state.item_count(), 5);
            let (diff, page) = list.comparison(4, &files).unwrap();
            assert_eq!(diff.page(page, split).last().unwrap().new, 250);
        }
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
}
