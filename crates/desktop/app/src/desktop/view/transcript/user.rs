use super::*;
use crate::desktop::images;

const LINES: usize = 6;
const PAGE_BYTES: usize = 8192;
const BUBBLE_WIDTH: f32 = 0.7;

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

impl Reading {
    // A compacted or replaced history can reuse the same row index.
    pub(in crate::desktop) fn retain_user_slices(
        &mut self,
        old: &crate::model::Frame,
        new: &crate::model::Frame,
    ) {
        self.user_slices.retain(|&index, _| {
            Activity::block(old, index)
                .zip(Activity::block(new, index))
                .is_some_and(|(before, after)| std::ptr::eq(before, after))
        });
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
        }
        slice
    }

    pub(super) fn user_message(
        &self,
        (index, position): (usize, usize),
        row: &Block,
        slice: RenderSlice,
        view: WeakEntity<crate::Desktop>,
        style: TranscriptContext,
        actions: impl IntoElement,
    ) -> Div {
        let TranscriptContext { theme: t, lang, .. } = style;
        let expanded = self.user_slices.get(&index).copied();
        let body = &row.body[slice.start..slice.end];
        let bubble = t
            .user_bubble()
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
            .child(
                column()
                    .flex_shrink(1.)
                    .min_w_0()
                    .max_w(relative(BUBBLE_WIDTH))
                    .items_end()
                    .gap_2()
                    .children(row.images.iter().cloned().enumerate().map(|(i, image)| {
                        images::image_thumbnail(
                            ("history-image", index * 4 + i),
                            images::Thumbnail::History,
                            image,
                            size(px(220.), px(144.)),
                            lang,
                            style.session,
                            view.clone(),
                        )
                    }))
                    .when(!row.body.is_empty(), |b| {
                        let text = self.text(
                            (index, slice.start, 0),
                            body.to_owned(),
                            syntax::user_message(body, t),
                            (style, false),
                            bubble,
                            view.clone(),
                        );
                        if expanded.is_some() && row.body.len() > PAGE_BYTES {
                            b.child(
                                div()
                                    .id(("user-slice", slice.start))
                                    .max_w_full()
                                    .max_h(px(240.))
                                    .overflow_y_scroll()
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
