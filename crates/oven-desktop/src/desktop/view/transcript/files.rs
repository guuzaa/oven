use super::*;
use crate::model::FileChange;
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
                (index, 0, 0),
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
            .bg(rgb(t.faint))
            .border_b_1()
            .border_color(rgb(t.line))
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

#[cfg(test)]
mod tests {
    use super::{FileChange, FileList};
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
