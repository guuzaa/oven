use super::{
    Activity, BlockId, Reading, RowKind, Styles, Theme, TranscriptContext, passage::Passage,
};
use crate::{
    desktop::{Desktop, Panel, menu::Subject},
    ui::input::clicked_range,
};
use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, HighlightStyle, MouseButton, Pixels, Point,
    SharedString, StyledText, TextLayout, WeakEntity, Window, combine_highlights, div, prelude::*,
    px, rgb,
};
use std::ops::Range;
use unicode_segmentation::GraphemeCursor;

pub(super) fn selection_styles(styles: Styles, selected: Range<usize>, t: Theme) -> Styles {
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

pub(super) struct Selection {
    origin: BlockId,
    text: SharedString,
    parts: Vec<(BlockId, Range<usize>)>,
    anchor: Range<usize>,
    head: Range<usize>,
    clicks: usize,
}

impl Selection {
    fn range(&self) -> Range<usize> {
        self.anchor.start.min(self.head.start)..self.anchor.end.max(self.head.end)
    }

    fn block(&self, id: BlockId) -> Option<Range<usize>> {
        if self.parts.is_empty() {
            return (id == self.origin).then_some(0..self.text.len());
        }
        let i = self.parts.binary_search_by_key(&id, |(key, _)| *key).ok()?;
        Some(self.parts[i].1.clone())
    }

    fn highlight(&self, id: BlockId, body: &str) -> Option<Range<usize>> {
        let block = self.block(id)?;
        let range = self.range();
        let start = range.start.max(block.start);
        let end = range.end.min(block.end);
        (start < end && body.starts_with(&self.text[block.start..end]))
            .then(|| start - block.start..end - block.start)
    }

    fn expand(&mut self, passage: Passage) {
        let Some((_, new)) = passage.parts.iter().find(|(id, _)| *id == self.origin) else {
            return;
        };
        let Some(old) = self.block(self.origin) else {
            return;
        };
        if !passage.text[new.clone()].starts_with(&self.text[old.start..self.anchor.end]) {
            return;
        }
        let remap = |pos| new.start + (pos - old.start);
        self.anchor = remap(self.anchor.start)..remap(self.anchor.end);
        self.head = self.anchor.clone();
        self.parts = passage.parts;
        self.text = passage.text.into();
    }
}

impl Desktop {
    pub(in crate::desktop) fn reading_focused(&self, w: &Window) -> bool {
        !self.in_settings()
            && self
                .active_chat()
                .is_some_and(|c| self.focus.is_focused(w) || c.dock.focus.is_focused(w))
    }

    pub(in crate::desktop) fn dismiss_selection(&mut self, w: &Window) -> bool {
        if !self.reading_focused(w) || !self.reading_mut().has_selection() {
            return false;
        }
        self.reading_mut().clear_selection();
        true
    }

    fn extend_reading(
        &mut self,
        panel: Panel,
        id: BlockId,
        body: &str,
        range: Range<usize>,
        shift: bool,
    ) -> bool {
        let Some(sel) = &self.reading_mut().selection else {
            return false;
        };
        if sel.origin.0 != id.0 {
            return false;
        }
        if panel == Panel::Chat
            && sel
                .block(id)
                .is_none_or(|block| !sel.parts.is_empty() && block.len() < range.end)
        {
            self.expand_selection(Some(id.1));
        }
        self.reading_mut().extend(id, body, range, shift)
    }

    fn expand_selection(&mut self, through: Option<usize>) {
        let theme = self.theme;
        let Some(chat) = self.active_chat_mut() else {
            return;
        };
        let Some(sel) = &mut chat.reading.selection else {
            return;
        };
        let (index, offset, _) = sel.origin;
        let Some(row) = Activity::row(&chat.frame, index) else {
            return;
        };
        if !matches!(
            row.kind,
            RowKind::Assistant | RowKind::Stopped | RowKind::Question(_)
        ) {
            return;
        }
        let mut passage = Passage::default();
        for page in chat.activity.message_pages(index, row) {
            if through.is_none_or(|end| (offset.min(end)..=offset.max(end)).contains(&page.start)) {
                passage.append(index, page, &row.body, theme);
            }
        }
        sel.expand(passage);
    }

    pub(in crate::desktop) fn select_reading(&mut self, cx: &mut Context<Self>) {
        if self
            .active_chat()
            .is_some_and(|c| c.panel() == Panel::Chat && c.dock.selection == Panel::Chat)
        {
            self.expand_selection(None);
        }
        let reading = self.reading_mut();
        if let Some(sel) = &mut reading.selection {
            if let Some((first, _)) = sel.parts.first() {
                sel.origin = *first;
            }
            sel.anchor = 0..0;
            sel.head = sel.text.len()..sel.text.len();
            sel.clicks = 0;
            reading.revision += 1;
            cx.notify();
        }
    }
}

fn hit(layout: &TextLayout, body: &str, point: Point<Pixels>, clicks: usize) -> Range<usize> {
    let hit = layout.index_for_position(point);
    let index = body.floor_char_boundary(hit.unwrap_or_else(|i| i));
    if clicks >= 3 || (clicks == 2 && hit.is_ok()) {
        return clicked_range(body, index, clicks);
    }
    if hit.is_err() || index == body.len() {
        return index..index;
    }
    // GPUI returns the glyph under the pointer. Place the caret on its nearest edge.
    let mut cursor = GraphemeCursor::new(index, body.len(), true);
    let start = if cursor.is_boundary(body, 0).unwrap_or(true) {
        index
    } else {
        cursor
            .prev_boundary(body, 0)
            .ok()
            .flatten()
            .unwrap_or(index)
    };
    let end = cursor
        .next_boundary(body, 0)
        .ok()
        .flatten()
        .unwrap_or(body.len());
    if let (Some(a), Some(b)) = (
        layout.position_for_index(start),
        layout.position_for_index(end),
    ) && a.y == b.y
        && point.x - a.x >= (b.x - a.x) * 0.5
    {
        return end..end;
    }
    start..start
}

impl Reading {
    pub(super) fn begin(
        &mut self,
        origin: BlockId,
        text: SharedString,
        anchor: Range<usize>,
        clicks: usize,
    ) {
        self.selection = Some(Selection {
            origin,
            text,
            parts: Vec::new(),
            head: anchor.clone(),
            anchor,
            clicks,
        });
        self.revision += 1;
    }

    pub(super) fn extend(
        &mut self,
        id: BlockId,
        body: &str,
        range: Range<usize>,
        shift: bool,
    ) -> bool {
        let Some(sel) = &mut self.selection else {
            return false;
        };
        if sel.parts.is_empty()
            && id == sel.origin
            && body.len() > sel.text.len()
            && body.starts_with(sel.text.as_ref())
        {
            sel.text = body.to_owned().into();
        }
        let Some(block) = sel.block(id) else {
            return false;
        };
        let head = block.start + range.start..block.start + range.end;
        if (!shift && head == sel.head) || !sel.text[block].starts_with(&body[..range.end]) {
            return false;
        }
        if shift {
            sel.clicks = 1;
            sel.anchor.end = sel.anchor.start;
        }
        sel.head = head;
        self.revision += 1;
        true
    }

    pub fn end_drag(&mut self) {
        if let Some(sel) = &mut self.selection {
            sel.clicks = 0;
        }
    }

    pub fn has_anchor(&self) -> bool {
        self.selection.is_some()
    }

    pub(super) fn contains(&self, index: BlockId, pos: Option<usize>) -> bool {
        let (Some(sel), Some(pos)) = (&self.selection, pos) else {
            return false;
        };
        sel.block(index)
            .is_some_and(|block| pos < block.len() && sel.range().contains(&(block.start + pos)))
    }
    pub fn clear_selection(&mut self) {
        if self.selection.take().is_some() {
            self.revision += 1;
        }
    }
    pub fn selected(&self, index: usize) -> Option<&str> {
        let sel = self.selection.as_ref()?;
        (sel.origin.0 == index && !sel.range().is_empty()).then(|| &sel.text[sel.range()])
    }
    pub fn has_selection(&self) -> bool {
        self.selection
            .as_ref()
            .is_some_and(|s| !s.range().is_empty())
    }
    pub fn copy(&self, cx: &mut App) {
        if let Some(sel) = &self.selection
            && !sel.range().is_empty()
        {
            cx.write_to_clipboard(ClipboardItem::new_string(sel.text[sel.range()].to_owned()));
        }
    }
    pub(in crate::desktop::view) fn text(
        &self,
        index: BlockId,
        body: String,
        styles: Styles,
        presentation: (TranscriptContext, bool),
        block: Div,
        view: WeakEntity<Desktop>,
    ) -> AnyElement {
        block
            .child(self.selectable(index, body, styles, presentation, div(), view))
            .into_any_element()
    }

    pub(super) fn selectable(
        &self,
        index: BlockId,
        body: String,
        mut styles: Styles,
        presentation: (TranscriptContext, bool),
        block: Div,
        view: WeakEntity<Desktop>,
    ) -> Div {
        let body = SharedString::from(body);
        let (style, tool) = presentation;
        let t = style.theme;
        if let Some(range) = self
            .selection
            .as_ref()
            .and_then(|s| s.highlight(index, &body))
        {
            styles = selection_styles(styles, range, t);
        }
        let styled = StyledText::new(body.clone()).with_highlights(styles);
        let layout = styled.layout().clone();
        let context_layout = layout.clone();
        let context_view = view.clone();
        let drag = layout.clone();
        let drag_body = body.clone();
        let weak = view.clone();
        block
            .debug_selector(move || format!("text-{}-{}-{}", index.0, index.1, index.2))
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
                if style.panel != Panel::Chat {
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
                    app.show_menu(e.position, Subject::Message(index.0));
                    cx.stop_propagation();
                    cx.notify();
                });
            })
            .on_mouse_down(MouseButton::Left, move |e, w, cx| {
                let clicks = if e.modifiers.shift {
                    1
                } else {
                    e.click_count.max(1)
                };
                let range = hit(&layout, &body, e.position, clicks);
                let _ = weak.update(cx, |app, cx| {
                    let Some(chat) = style.current(app) else {
                        return;
                    };
                    chat.dock.selection = style.panel;
                    if chat.panel() != style.panel {
                        chat.dock.focus.focus(w, cx);
                    } else {
                        app.focus.focus(w, cx);
                    }
                    if !e.modifiers.shift
                        || !app.extend_reading(style.panel, index, &body, range.clone(), true)
                    {
                        app.reading_mut().begin(index, body.clone(), range, clicks);
                    }
                    cx.stop_propagation();
                    cx.notify();
                });
            })
            .on_mouse_move(move |e, _, cx| {
                if !e.dragging() {
                    return;
                }
                let _ = view.update(cx, |app, cx| {
                    let Some(chat) = style.current(app) else {
                        return;
                    };
                    if chat.dock.selection != style.panel {
                        return;
                    }
                    let Some(sel) = &app.reading_mut().selection else {
                        return;
                    };
                    if sel.clicks == 0 || sel.origin.0 != index.0 {
                        return;
                    }
                    let range = hit(&drag, &drag_body, e.position, sel.clicks);
                    if app.extend_reading(style.panel, index, &drag_body, range, false) {
                        cx.notify();
                    }
                });
            })
            .child(if style.panel == Panel::Chat {
                super::glass::Text(styled, self.glass.clone()).into_any_element()
            } else {
                styled.into_any_element()
            })
    }
}
