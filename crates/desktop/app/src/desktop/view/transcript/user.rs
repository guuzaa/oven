use super::*;
use crate::desktop::images;
use crate::ui::Scrollable;
use std::time::{Duration, Instant};

const LINES: usize = 6;
const PAGE_BYTES: usize = 8192;

#[derive(IntoElement)]
struct SendingBubble {
    index: usize,
    start: Instant,
    content: Div,
}

impl RenderOnce for SendingBubble {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        const DURATION: Duration = Duration::from_millis(140);
        let elapsed = cx
            .background_executor()
            .now()
            .saturating_duration_since(self.start);
        if cx.reduce_motion() || elapsed >= DURATION {
            return self.content;
        }
        w.request_animation_frame();
        let progress = ease_in_out(elapsed.as_secs_f32() / DURATION.as_secs_f32());
        self.content
            .debug_selector(move || format!("sending-bubble-{}", self.index))
            .relative()
            .top(px(4.) * (1. - progress))
            .opacity(progress)
    }
}

// Bound shaping before copying, highlighting or laying out a multi-megabyte paste.
fn preview_end(body: &str, size: Pixels, width: Pixels, w: &Window) -> usize {
    let prefix = &body[..body.floor_char_boundary(4096)];
    let end = prefix
        .match_indices('\n')
        .nth(LINES - 1)
        .map_or(prefix.len(), |(i, _)| i);
    let Ok(lines) = w.text_system().shape_text(
        prefix[..end].to_owned().into(),
        size,
        &[w.text_style().to_run(end)],
        Some(width.max(px(1.))),
        Some(LINES + 1),
    ) else {
        return end;
    };

    let mut remaining = LINES;
    let mut start = 0;
    for line in lines {
        if let Some(boundary) = line.wrap_boundaries().get(remaining - 1) {
            let glyph = &line.runs()[boundary.run_ix].glyphs[boundary.glyph_ix];
            return start + glyph.index;
        }
        remaining -= line.wrap_boundaries().len() + 1;
        if remaining == 0 {
            return start + line.len();
        }
        start += line.len() + 1;
    }
    end
}

enum Part {
    Image(usize),
    File(std::path::PathBuf),
}

impl Block {
    pub(in crate::desktop) fn message_fragment(
        &self,
        root: &std::path::Path,
    ) -> crate::ui::input::inline::Fragment {
        use crate::ui::input::inline::{Fragment, Item};
        let mut data = Fragment::default();
        let mut end = 0;
        let mut shown = 0;
        for (range, part) in attachments(&self.body, self.images.len()) {
            data.text.push_str(&self.body[end..range.start]);
            match part {
                Part::Image(i) => {
                    data.push(Item::Image(self.images[i].clone()));
                    shown += 1;
                }
                Part::File(path) => data.push(Item::File {
                    path: root.join(path),
                    bytes: None,
                }),
            }
            end = range.end;
        }
        data.text.push_str(&self.body[end..]);
        for image in &self.images[shown..] {
            data.push(Item::Image(image.clone()));
        }
        data
    }
}

// Older messages store the model-facing attachment syntax in the user text.
fn attachments(body: &str, count: usize) -> Vec<(std::ops::Range<usize>, Part)> {
    if count == 0 && !body.contains("@\"") {
        return Vec::new();
    }
    let mut code = Vec::new();
    if body.contains('`') || body.contains("~~~") {
        use pulldown_cmark::{Event, Parser, Tag};
        for (event, range) in Parser::new(body).into_offset_iter() {
            if matches!(event, Event::Code(_) | Event::Start(Tag::CodeBlock(_))) {
                code.push(range);
            }
        }
    }
    let mut parts = Vec::new();
    let mut next = 0;
    let mut end = 0;
    for (start, ch) in body.match_indices(['[', '@']) {
        if start < end || code.iter().any(|range| range.contains(&start)) {
            continue;
        }
        let rest = &body[start..];
        if ch == "[" && next < count {
            let marker = format!("[Image {}]", next + 1);
            if rest.starts_with(&marker) {
                end = start + marker.len();
                parts.push((start..end, Part::Image(next)));
                next += 1;
            }
        } else if rest.starts_with("@\"") {
            let mut stream = serde_json::Deserializer::from_str(&rest[1..]).into_iter::<String>();
            if let Some(Ok(path)) = stream.next() {
                let path = std::path::PathBuf::from(path);
                if path.file_name().is_some() {
                    end = start + 1 + stream.byte_offset();
                    parts.push((start..end, Part::File(path)));
                }
            }
        }
    }
    parts
}

fn file_chip(
    id: (usize, usize),
    path: std::path::PathBuf,
    style: TranscriptContext,
    view: WeakEntity<crate::Desktop>,
) -> Stateful<Div> {
    let t = style.theme;
    let label = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    bar()
        .id(("user-file", id.1))
        .debug_selector(move || format!("user-file-{}-{}", id.0, id.1))
        .rounded_md()
        .bg(rgb(t.selected))
        .px_1()
        .gap_1()
        .h(px(20.))
        .max_w_full()
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(rgb(t.ink))
        .cursor_pointer()
        .hover(move |b| b.bg(rgb(t.highlight)))
        .tooltip(ui::hint(t, oven_host::display_path(&path)))
        .child(Icon::Files.draw(13.))
        .child(div().max_w(px(160.)).truncate().child(label))
        .on_click(move |_, w, cx| {
            let _ = view.update(cx, |app, cx| {
                if style.current(app).is_some() {
                    app.open_inline_file(style.session, &path, w, cx);
                }
            });
            cx.stop_propagation();
        })
}

impl Reading {
    // A compacted or replaced history can reuse the same row index.
    pub(in crate::desktop) fn retain_block_state(
        &mut self,
        old: &crate::model::Frame,
        new: &crate::model::Frame,
    ) {
        let unchanged = |index| {
            Activity::block(old, index)
                .zip(Activity::block(new, index))
                .is_some_and(|(before, after)| std::ptr::eq(before, after))
        };
        let mut moved = Vec::new();
        self.user_slices.retain(|&index, &mut page| {
            if unchanged(index) {
                return true;
            }
            if let Some(next) = old.moved_waiting_message(index, new) {
                moved.push((next, page));
            }
            false
        });
        self.user_slices.extend(moved);
        self.retain_waiting_selection(old, new);
        self.file_lists.retain(|&index, _| unchanged(index));
    }

    pub(in crate::desktop::view) fn user_slice(
        &self,
        index: usize,
        row: &Block,
        t: Theme,
        w: &Window,
        width: Pixels,
    ) -> RenderSlice {
        let body = &row.body;
        let mut slice = RenderSlice::whole(row);
        if let Some(&number) = self.user_slices.get(&index) {
            // Both neighbours round the same boundary down so no character is lost.
            slice.start = body.floor_char_boundary(number * PAGE_BYTES);
            slice.end = body.floor_char_boundary((number + 1) * PAGE_BYTES);
        } else if !body.is_empty() {
            // The row has px_6 on each side and the bubble has px_4.
            let inner = (width - w.rem_size() * 3.) * BUBBLE_WIDTH - w.rem_size() * 2.;
            slice.end = preview_end(body, px(t.session_size), inner, w);
            // Folding in the middle of a quoted path would expose its raw prefix.
            if slice.end < body.len() && body[..slice.end].contains("@\"") {
                let prefix = &body[..body.floor_char_boundary(PAGE_BYTES)];
                if let Some((range, _)) = attachments(prefix, row.images.len())
                    .into_iter()
                    .find(|(range, _)| range.contains(&slice.end))
                {
                    slice.end = range.end;
                }
            }
        }
        slice
    }

    fn user_content(
        &self,
        index: usize,
        row: &Block,
        slice: RenderSlice,
        bubble: Div,
        view: &WeakEntity<crate::Desktop>,
        style: TranscriptContext,
    ) -> AnyElement {
        let TranscriptContext { theme: t, lang, .. } = style;
        let offset = slice.start;
        let body = &row.body[offset..slice.end];
        let parts = attachments(body, row.images.len());
        if parts.is_empty() && (row.images.is_empty() || offset != 0) {
            self.text(
                (index, offset, 0),
                body.to_owned(),
                syntax::user_message(body, t),
                (style, false),
                bubble,
                view.clone(),
            )
        } else {
            let gallery: std::sync::Arc<[_]> = row.images.clone().into();
            let image_chip = |i: usize| {
                let tile = images::image_thumbnail(
                    ("history-image", index * 4 + i),
                    images::Gallery::Message(gallery.clone(), i),
                    gallery[i].clone(),
                    size(px(16.), px(16.)),
                    lang,
                    style.session,
                    view.clone(),
                )
                .debug_selector(move || format!("history-image-{index}-{i}"));
                images::image_label(tile, t, lang, i)
                    .flex_shrink_0()
                    .rounded_md()
                    .bg(rgb(t.selected))
                    .h(px(20.))
                    .w(px(86.))
                    .px_1()
                    .overflow_hidden()
                    .hover(move |b| b.bg(rgb(t.highlight)))
            };
            let mut content = bubble.flex().flex_wrap().items_center().gap_1();
            let mut last = 0;
            let mut shown = 0;
            let add_text = |mut el: Div, start: usize, end: usize| {
                let value = &body[start..end];
                if !value.trim().is_empty() {
                    el = el.child(self.text(
                        (index, offset + start, 0),
                        value.to_owned(),
                        syntax::user_message(value, t),
                        (style, false),
                        div().min_w_0().max_w_full(),
                        view.clone(),
                    ));
                }
                el
            };
            for (range, part) in parts {
                content = add_text(content, last, range.start);
                content = match part {
                    Part::Image(i) => {
                        shown += 1;
                        content.child(image_chip(i))
                    }
                    Part::File(path) => content.child(file_chip(
                        (index, offset + range.start),
                        path,
                        style,
                        view.clone(),
                    )),
                };
                last = range.end;
            }
            content = add_text(content, last, body.len());
            // A single trailing attachment has no marker in the stored caption.
            if offset == 0 {
                content = content.children((shown..gallery.len()).map(image_chip));
            }
            content.into_any_element()
        }
    }
}

impl Session {
    pub(super) fn user_message(
        &self,
        (index, position): (usize, usize),
        row: &Block,
        slice: RenderSlice,
        view: WeakEntity<crate::Desktop>,
        style: TranscriptContext,
        actions: impl IntoElement,
    ) -> Div {
        let t = style.theme;
        let expanded = self.reading.user_slices.get(&index).copied();
        let editing = self.composer.edit.as_ref().is_some_and(|edit| {
            edit.index == index && edit.history.same_generation(&self.frame.history)
        });
        let bubble = t
            .user_bubble()
            .when(editing, |b| {
                b.bg(rgb(t.bubble).blend(rgb(t.brand).opacity(0.09)))
            })
            .when(expanded.is_none() && slice.end < row.body.len(), |b| {
                b.max_h(px((t.session_size + 9.) * LINES as f32 + 18.))
                    .overflow_hidden()
            })
            .debug_selector(move || format!("user-bubble-{index}"));
        bar()
            .w_full()
            .justify_end()
            .items_end()
            .px_6()
            .py_3()
            .gap_1()
            .child(actions)
            .when_some(self.frame.waiting_at(index), |b, message| {
                let number = position - self.activity.response_len();
                b.debug_selector(move || format!("waiting-message-{number}"))
                    .child(self.waiting_status(number, message, view.clone(), style))
            })
            .child(
                column()
                    .flex_shrink(1.)
                    .min_w_0()
                    .max_w(relative(BUBBLE_WIDTH))
                    .items_end()
                    .gap_2()
                    .when(!row.body.is_empty() || !row.images.is_empty(), |b| {
                        let text = self
                            .reading
                            .user_content(index, row, slice, bubble, &view, style);
                        if expanded.is_some() && row.body.len() > PAGE_BYTES {
                            b.child(
                                div()
                                    .id(("user-slice", slice.start))
                                    .max_w_full()
                                    .max_h(px(240.))
                                    .scrollable()
                                    .child(text),
                            )
                        } else {
                            b.child(text)
                        }
                    })
                    .when(expanded.is_some() || slice.end < row.body.len(), |b| {
                        b.child(user_controls(
                            index,
                            position,
                            expanded,
                            row.body.len().div_ceil(PAGE_BYTES),
                            view,
                            style,
                        ))
                    })
                    .map(|content| match self.bubble_start(row) {
                        Some(start) => SendingBubble {
                            index,
                            start,
                            content,
                        }
                        .into_any_element(),
                        None => content.into_any_element(),
                    }),
            )
    }
}

fn user_controls(
    index: usize,
    position: usize,
    expanded: Option<usize>,
    count: usize,
    view: WeakEntity<crate::Desktop>,
    style: TranscriptContext,
) -> Div {
    let TranscriptContext { theme: t, lang, .. } = style;
    let change = |next: Option<usize>| {
        let target = view.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            let _ = target.update(cx, |app, cx| {
                let Some(session) = style.current(app) else {
                    return;
                };
                session.reading.clear_selection();
                if session.frame.waiting_at(index).is_some() {
                    session.pause_reply_follow();
                    session.list.pause_following_tail();
                }
                if let Some(next) = next {
                    session.reading.user_slices.insert(index, next);
                } else {
                    session.reading.user_slices.remove(&index);
                }
                session.reading.revision += 1;
                session.list.remeasure_items(position..position + 1);
                cx.notify();
            });
        }
    };
    let (key, next) = if expanded.is_some() {
        (Key::Collapse, None)
    } else {
        (Key::Expand, Some(0))
    };
    bar()
        .gap_1()
        .text_color(rgb(t.muted))
        .when_some(expanded.filter(|_| count > 1), |b, n| {
            b.when(n > 0, |b| {
                b.child(
                    t.icon_button(
                        ("user-prev", index),
                        lang.get(Key::PreviousPage),
                        Icon::Back.draw(14.),
                    )
                    .w(px(28.))
                    .debug_selector(move || format!("user-prev-{index}"))
                    .on_click(change(Some(n - 1))),
                )
            })
            .child(t.muted(format!("{} / {count}", n + 1)))
            .when(n + 1 < count, |b| {
                b.child(
                    t.icon_button(
                        ("user-next", index),
                        lang.get(Key::NextPage),
                        Icon::Forward.draw(14.),
                    )
                    .w(px(28.))
                    .debug_selector(move || format!("user-next-{index}"))
                    .on_click(change(Some(n + 1))),
                )
            })
        })
        .child(
            t.control(("user-toggle", index))
                .debug_selector(move || format!("user-toggle-{index}"))
                .aria_expanded(expanded.is_some())
                .aria_label(lang.get(key))
                .px_2()
                .gap_1()
                .child(lang.get(key))
                .child(menu_arrow(t.muted, 13., expanded.is_some()))
                .on_click(change(next)),
        )
}

#[cfg(test)]
mod attachment_tests {
    use super::{Part, attachments};
    #[test]
    fn user_attachments_preserve_code_and_unmatched_references() {
        let text = r#"`[Image 1] @"literal.txt"`
```
@"example.rs"
```
[Image 1] @"E:\\示例 项目\\03 文档.txt" [Image 2] @"unfinished"#;
        let parts = attachments(text, 1);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].0.start, text.rfind("[Image 1]").unwrap());
        assert!(
            matches!(&parts[1].1, Part::File(path) if path.to_string_lossy() == r"E:\示例 项目\03 文档.txt")
        );
    }
}
