use crate::runtime::FileChange;
use crate::{ACCENT, INK, MUTED, button, runtime::Row};
use gpui::{prelude::*, *};
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use std::{collections::HashSet, ops::Range};

type Styles = Vec<(Range<usize>, HighlightStyle)>;
fn markdown(source: &str) -> (String, Styles) {
    let mut text = String::new();
    let mut styles = vec![];
    let mut bold = 0;
    let mut italic = false;
    let mut code = false;
    for event in Parser::new(source) {
        match event {
            Event::Start(Tag::Strong | Tag::Heading { .. }) => bold += 1,
            Event::End(TagEnd::Strong) => bold -= 1,
            Event::End(TagEnd::Heading(_)) => {
                bold -= 1;
                text.push('\n')
            }
            Event::Start(Tag::Emphasis) => italic = true,
            Event::End(TagEnd::Emphasis) => italic = false,
            Event::Start(Tag::CodeBlock(_)) => code = true,
            Event::End(TagEnd::CodeBlock) => code = false,
            Event::Start(Tag::Item) => text.push_str("•  "),
            Event::End(TagEnd::Paragraph | TagEnd::Item) | Event::HardBreak | Event::SoftBreak => {
                text.push('\n')
            }
            Event::End(TagEnd::Link) => {}
            Event::Start(Tag::Link { dest_url, .. }) => {
                text.push_str(&dest_url);
                text.push(' ')
            }
            Event::Rule => text.push_str("────────\n"),
            e @ (Event::Text(_) | Event::Code(_) | Event::Html(_) | Event::InlineHtml(_)) => {
                let inline = matches!(e, Event::Code(_));
                let (Event::Text(value)
                | Event::Code(value)
                | Event::Html(value)
                | Event::InlineHtml(value)) = e
                else {
                    unreachable!()
                };
                let start = text.len();
                text.push_str(&value);
                if bold > 0 || italic || code || inline {
                    styles.push((
                        start..text.len(),
                        HighlightStyle {
                            font_weight: (bold > 0).then_some(FontWeight::BOLD),
                            font_style: italic.then_some(FontStyle::Italic),
                            background_color: (code || inline).then(|| rgb(0xeff3f2).into()),
                            color: (code || inline).then(|| rgb(ACCENT).into()),
                            ..Default::default()
                        },
                    ));
                }
            }
            _ => {}
        }
    }
    (text, styles)
}

fn diff(source: &str) -> Styles {
    let mut start = 0;
    source
        .split_inclusive('\n')
        .filter_map(|line| {
            let range = start..start + line.len();
            start += line.len();
            let color = match line.as_bytes().first()? {
                b'+' => 0xe0f6e9,
                b'-' => 0xffe5e1,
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

    pub fn render(
        &self,
        index: usize,
        files: &std::sync::Arc<Vec<FileChange>>,
        reading: &Reading,
        view: WeakEntity<crate::Desktop>,
    ) -> AnyElement {
        let (i, part) = self.items[index];
        let file = &files[i];
        if let Some(j) = part {
            let body = file.chunks[j].clone();
            let highlights = diff(&body);
            return reading.text(index, body, highlights, true, div().px_6(), view);
        }
        let path = file.path.clone();
        let open = self.expanded.contains(&path);
        let copy = files.clone();
        div()
            .px_6()
            .py_2()
            .flex()
            .items_center()
            .gap_2()
            .text_size(px(13.))
            .child(
                button(("file", i), if open { "收起" } else { "展开" }, false).on_click(
                    move |_, _, cx| {
                        let _ = view.update(cx, |app, cx| {
                            let chat = &mut app.chats[app.active.unwrap()];
                            if !chat.files.expanded.remove(&path) {
                                chat.files.expanded.insert(path.clone());
                            }
                            chat.changes.selection = None;
                            chat.files.refresh(&chat.frame.history.files);
                            cx.notify();
                        });
                    },
                ),
            )
            .child(div().flex_1().truncate().child(file.path.clone()))
            .child(
                div()
                    .text_color(rgb(MUTED))
                    .child(format!("{} 次修改", file.edits)),
            )
            .child(
                div()
                    .text_color(rgb(ACCENT))
                    .child(format!("+{}", file.added)),
            )
            .child(
                div()
                    .text_color(rgb(0xb33b2c))
                    .child(format!("−{}", file.removed)),
            )
            .child(
                button(("copy-file", i), "复制", false).on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy[i].chunks.join("\n")));
                }),
            )
            .into_any_element()
    }
}

#[derive(Default)]
pub struct Reading {
    expanded: HashSet<usize>,
    selection: Option<(usize, usize, usize, String)>,
}
impl Reading {
    pub fn copy(&self, cx: &mut App) {
        if let Some((_, a, b, s)) = &self.selection
            && a != b
        {
            cx.write_to_clipboard(ClipboardItem::new_string(
                s[*a.min(b)..*a.max(b)].to_owned(),
            ));
        }
    }
    pub fn row(
        &self,
        index: usize,
        row: &Row,
        list: ListState,
        view: WeakEntity<crate::Desktop>,
    ) -> AnyElement {
        let tool = !matches!(row.label.as_str(), "你" | "Oven" | "Oven · 已停止");
        let expanded = self.expanded.contains(&index);
        let toggle = view.clone();
        let mut header = div()
            .flex()
            .items_center()
            .gap_2()
            .text_size(px(12.))
            .text_color(rgb(if row.failed {
                0xb33b2c
            } else if tool {
                MUTED
            } else {
                ACCENT
            }))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!(
                        "{}{}",
                        if row.failed { "失败 · " } else { "" },
                        row.label
                    )),
            );
        if tool {
            header = header.child(
                button(
                    ("expand", index),
                    if expanded { "收起" } else { "展开" },
                    false,
                )
                .on_click(move |_, _, cx| {
                    let _ = toggle.update(cx, |app, cx| {
                        let read = app.reading_mut();
                        if !read.expanded.remove(&index) {
                            read.expanded.insert(index);
                        }
                        list.remeasure_items(index..index + 1);
                        cx.notify();
                    });
                }),
            );
        }
        let original = row.body.clone();
        header = header.child(
            button(("copy", index), "复制", false).on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(original.clone()))
            }),
        );
        let block = div().px_6().py_2().child(header);
        if tool && !expanded {
            return block
                .child(
                    div()
                        .truncate()
                        .text_color(rgb(MUTED))
                        .child(row.body.lines().next().unwrap_or_default().to_owned()),
                )
                .into_any_element();
        }
        let (body, styles) = if row.label == "Oven" {
            markdown(&row.body)
        } else {
            (row.body.clone(), vec![])
        };
        self.text(index, body, styles, tool, block, view)
    }
    fn text(
        &self,
        index: usize,
        body: String,
        mut styles: Styles,
        tool: bool,
        block: Div,
        view: WeakEntity<crate::Desktop>,
    ) -> AnyElement {
        if let Some((id, a, b, text)) = &self.selection
            && *id == index
            && a != b
            && body == *text
        {
            styles = vec![(
                *a.min(b)..*a.max(b),
                HighlightStyle {
                    background_color: Some(rgb(0xcfe4ff).into()),
                    ..Default::default()
                },
            )]
        }
        let styled = StyledText::new(body.clone()).with_highlights(styles);
        let layout = styled.layout().clone();
        let drag = layout.clone();
        let weak = view.clone();
        block
            .child(
                div()
                    .cursor_text()
                    .text_color(rgb(INK))
                    .line_height(px(23.))
                    .text_size(px(14.))
                    .when(tool, |d| {
                        d.bg(rgb(0xf7f8f8))
                            .rounded_md()
                            .p_3()
                            .font_family(if cfg!(windows) { "Consolas" } else { "Menlo" })
                            .text_size(px(12.))
                    })
                    .on_mouse_down(MouseButton::Left, move |e, w, cx| {
                        let pos = body.floor_char_boundary(
                            layout.index_for_position(e.position).unwrap_or_else(|i| i),
                        );
                        let _ = weak.update(cx, |app, cx| {
                            app.focus.focus(w, cx);
                            app.reading_mut().selection = Some((index, pos, pos, body.clone()));
                            cx.notify();
                        });
                    })
                    .on_mouse_move(move |e, _, cx| {
                        if e.dragging() {
                            let _ = view.update(cx, |app, cx| {
                                if let Some((id, _, end, text)) = &mut app.reading_mut().selection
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
    use super::{FileChange, FileList, diff, markdown};

    #[test]
    fn expanding_and_collapsing_keeps_later_files_in_order() {
        let mut files = vec![
            FileChange {
                path: "a.rs".into(),
                chunks: vec!["a".into(), "b".into()],
                ..Default::default()
            },
            FileChange {
                path: "b.rs".into(),
                chunks: vec!["c".into()],
                ..Default::default()
            },
        ];
        let mut list = FileList::new(&files);
        assert_eq!(list.state.item_count(), 2);
        list.expanded.insert("b.rs".into());
        list.expanded.insert("a.rs".into());
        list.refresh(&files);
        assert_eq!(list.state.item_count(), 5);
        files[0].chunks.push("d".into());
        list.refresh(&files);
        assert_eq!(list.items[3], (0, Some(2)));
        assert_eq!(list.items[4], (1, None));
        list.expanded.remove("a.rs");
        list.refresh(&files);
        assert_eq!(list.state.item_count(), 3);
        assert_eq!(list.items, [(0, None), (1, None), (1, Some(0))]);
    }

    #[test]
    fn formatted_ranges_preserve_unicode() {
        let (text, ranges) = markdown("# 示例\n\n**中文** 和 `code`\n\n```rust\nlet x = 1;\n```");
        assert!(text.contains("中文 和 code"));
        assert!(ranges.iter().any(|(r, _)| &text[r.clone()] == "中文"));
        let edits = "- 旧\n+ 新";
        let colors = diff(edits);
        assert_eq!(colors.len(), 2);
        assert_eq!(&edits[colors[1].0.clone()], "+ 新");
    }
}
