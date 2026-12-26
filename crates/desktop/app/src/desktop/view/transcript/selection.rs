use super::markdown::RichText;
use super::{
    Activity, BlockId, BlockKind, Reading, Styles, Theme, TranscriptContext, passage::Passage,
};
use crate::desktop::session::links::{locate, message_key};
use crate::ui::input::inline::{Item, Quote, QuotePart};
use crate::{
    desktop::{Desktop, Panel, menu::Subject},
    ui::{Icon, input::clicked_range},
};
use gpui::{
    AnyElement, Context, Div, HighlightStyle, MouseButton, Pixels, Point, SharedString, StyledText,
    TextLayout, WeakEntity, Window, combine_highlights, div, prelude::*, px, rgb,
};
use oven_store::chat::Anchor;
use std::{ops::Range, sync::Arc};
use unicode_segmentation::GraphemeCursor;

pub(super) fn selection_styles(styles: Styles, selected: Range<usize>, t: Theme) -> Styles {
    background(styles, selected, t.highlight)
}

fn background(styles: Styles, selected: Range<usize>, color: u32) -> Styles {
    // Split at selection boundaries before assigning the background. GPUI
    // doesn't guarantee precedence when two highlights set the same color.
    combine_highlights(styles, [(selected.clone(), HighlightStyle::default())])
        .map(|(range, mut style)| {
            if selected.contains(&range.start) {
                style.background_color = Some(rgb(color).into());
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
    popup: Option<Point<Pixels>>,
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
                .active_session()
                .is_some_and(|c| self.focus.is_focused(w) || c.dock.focus.is_focused(w))
    }

    // A context menu belongs to one message. Keyboard copy follows the focused panel.
    pub(in crate::desktop) fn copy_reading(
        &mut self,
        index: Option<usize>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session) = self.active_session_mut() else {
            return false;
        };
        let reading = if index.is_some() {
            &mut session.reading
        } else {
            self.reading_mut()
        };
        let Some(sel) = &reading.selection else {
            return false;
        };
        let range = sel.range();
        if range.is_empty() || index.is_some_and(|i| i != sel.origin.0) {
            return false;
        }
        let text = sel.text[range].to_owned();
        reading.clear_selection();
        self.copy_text(text, cx);
        true
    }

    pub(in crate::desktop) fn dismiss_selection(&mut self, w: &Window) -> bool {
        if !self.reading_focused(w) || !self.reading_mut().has_selection() {
            return false;
        }
        self.reading_mut().clear_selection();
        true
    }

    fn begin_reading(
        &mut self,
        panel: Panel,
        index: BlockId,
        body: SharedString,
        range: Range<usize>,
        clicks: usize,
    ) {
        let passage = self
            .active_session()
            .and_then(|c| c.diff_passage(panel, index));
        let reading = self.reading_mut();
        reading.begin(index, body, range, clicks);
        if let Some(passage) = passage
            && let Some(selection) = &mut reading.selection
        {
            selection.expand(passage);
        }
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
        if panel == Panel::Session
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
        let Some(session) = self.active_session_mut() else {
            return;
        };
        let Some(sel) = &mut session.reading.selection else {
            return;
        };
        let (index, offset, _) = sel.origin;
        let Some(row) = Activity::block(&session.frame, index) else {
            return;
        };
        if !matches!(
            row.kind,
            BlockKind::Assistant | BlockKind::Stopped | BlockKind::Question(_)
        ) {
            return;
        }
        let mut passage = Passage::default();
        for slice in session.activity.render_slices(index, row) {
            if through.is_none_or(|end| (offset.min(end)..=offset.max(end)).contains(&slice.start))
            {
                passage.append(index, slice, &row.body, theme);
            }
        }
        sel.expand(passage);
    }

    pub(in crate::desktop) fn select_reading(&mut self, cx: &mut Context<Self>) {
        if self
            .active_session()
            .is_some_and(|c| c.panel() == Panel::Session && c.dock.selection == Panel::Session)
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

impl Reading {
    pub(in crate::desktop) fn quote(&self, owner: gpui::EntityId) -> Quote {
        let sel = self.selection.as_ref().unwrap();
        let range = sel.range();
        let mut parts = Vec::new();
        let mut append = |block, span: Range<usize>| {
            let start = range.start.max(span.start);
            let end = range.end.min(span.end);
            if start < end {
                parts.push(QuotePart {
                    block,
                    start: start - span.start,
                    excerpt: start - range.start..end - range.start,
                });
            }
        };
        if sel.parts.is_empty() {
            append(sel.origin, 0..sel.text.len());
        } else {
            for (block, span) in &sel.parts {
                append(*block, span.clone());
            }
        }
        Quote {
            owner: Some(owner),
            anchor: None,
            text: sel.text[range].into(),
            parts: parts.into(),
        }
    }

    pub(in crate::desktop) fn markers(&self, id: BlockId, body: &str) -> Vec<Range<usize>> {
        if let Some(ranges) = self.received.get(&id.0) {
            return ranges
                .iter()
                .filter_map(|r| {
                    let start = r.start.saturating_sub(id.1);
                    let end = r.end.saturating_sub(id.1).min(body.len());
                    (start < end && body.get(start..end).is_some()).then_some(start..end)
                })
                .collect();
        }
        Self::quote_ranges(self.quotes.iter().chain(&self.saved_quotes), id, body)
    }

    pub(in crate::desktop) fn side_markers(&self, id: BlockId, body: &str) -> Vec<Range<usize>> {
        Self::quote_ranges(self.side_quotes.iter(), id, body)
    }

    fn quote_ranges<'a>(
        quotes: impl Iterator<Item = &'a Quote>,
        id: BlockId,
        body: &str,
    ) -> Vec<Range<usize>> {
        quotes
            .filter_map(|q| {
                let i = q.parts.binary_search_by_key(&id, |p| p.block).ok()?;
                let part = &q.parts[i];
                let range = part.start..part.start + part.excerpt.len();
                (body.get(range.clone())? == &q.text[part.excerpt.clone()]).then_some(range)
            })
            .collect()
    }
}

impl super::Session {
    fn passage(&self, raw: usize, theme: Theme) -> Option<Passage> {
        let row = self.frame.history.blocks.get(raw)?;
        let mut passage = Passage::default();
        for slice in self.activity.render_slices(raw, row) {
            passage.append(raw, slice, &row.body, theme);
        }
        Some(passage)
    }

    pub(in crate::desktop) fn selection_quote(&self, theme: Theme) -> Quote {
        let mut quote = self.reading.quote(self.composer.draft.entity_id());
        quote.anchor = self.anchor(&quote, theme).map(Arc::new);
        quote
    }

    fn anchor(&self, quote: &Quote, theme: Theme) -> Option<Anchor> {
        let session = self.saved_id()?.to_owned();
        let first = quote.parts.first()?;
        let raw = first.block.0;
        let message = message_key(&self.frame.history.blocks, raw)?;
        let passage = self.passage(raw, theme)?;
        let (_, span) = passage
            .parts
            .iter()
            .find(|(block, _)| *block == first.block)?;
        let start = (span.start + first.start).checked_sub(first.excerpt.start)?;
        passage
            .text
            .get(start..)?
            .starts_with(quote.text.as_ref())
            .then(|| Anchor {
                session,
                message,
                start,
                text: quote.text.clone(),
            })
    }

    pub(in crate::desktop) fn side_context(
        &self,
        anchor: &Anchor,
        theme: Theme,
    ) -> Option<(SharedString, Range<usize>)> {
        let raw = locate(&self.frame.history.blocks, &anchor.message)?;
        let passage = self.passage(raw, theme)?;
        let text = passage.text;
        if !text.get(anchor.start..)?.starts_with(anchor.text.as_ref()) {
            return None;
        }
        let start = text.ceil_char_boundary(anchor.start.saturating_sub(240));
        let end =
            text.floor_char_boundary((anchor.start + anchor.text.len() + 2400).min(text.len()));
        let from = anchor.start - start;
        Some((
            text[start..end].to_owned().into(),
            from..from + anchor.text.len(),
        ))
    }

    fn resolve_anchor(&self, anchor: &Arc<Anchor>, theme: Theme) -> Option<Quote> {
        let raw = locate(&self.frame.history.blocks, &anchor.message)?;
        let passage = self.passage(raw, theme)?;
        if !passage
            .text
            .get(anchor.start..)?
            .starts_with(anchor.text.as_ref())
        {
            return None;
        }
        let end = anchor.start + anchor.text.len();
        let parts: Vec<_> = passage
            .parts
            .into_iter()
            .filter_map(|(block, span)| {
                let a = span.start.max(anchor.start);
                let b = span.end.min(end);
                (a < b).then(|| QuotePart {
                    block,
                    start: a - span.start,
                    excerpt: a - anchor.start..b - anchor.start,
                })
            })
            .collect();
        Some(Quote {
            text: anchor.text.clone(),
            parts: parts.into(),
            owner: Some(self.composer.draft.entity_id()),
            anchor: Some(anchor.clone()),
        })
    }

    fn project_links(&mut self, theme: Theme) {
        self.chat.projected = Arc::downgrade(&self.frame.history);
        let mut saved = Vec::new();
        let mut side = Vec::new();
        let mut received = std::collections::HashMap::<usize, Vec<Range<usize>>>::new();
        for link in &self.chat.links {
            if self.saved_id() == Some(&link.target) {
                if let Some(raw) = locate(&self.frame.history.blocks, &link.message) {
                    received.entry(raw).or_default().push(link.span.clone());
                } else if self.frame.levels.session.archive.is_none() {
                    continue;
                }
            }
            if self.saved_id() != Some(&link.anchor.session) {
                continue;
            }
            if let Some(quote) = self.resolve_anchor(&link.anchor, theme) {
                if link.side() {
                    side.push(quote)
                } else {
                    saved.push(quote)
                }
            }
        }
        if self.reading.saved_quotes != saved
            || self.reading.side_quotes != side
            || self.reading.received != received
        {
            self.reading.received = received;
            self.reading.saved_quotes = saved;
            self.reading.side_quotes = side;
            self.reading.revision += 1;
        }
    }

    pub(in crate::desktop) fn sync_quotes(&mut self, theme: Theme, cx: &gpui::App) {
        if self.chat.projected.as_ptr() != Arc::as_ptr(&self.frame.history) {
            self.project_links(theme);
        }
        let draft = &self.composer.draft;
        let quotes = draft.read(cx).items.iter().filter_map(|i| match &i.item {
            Item::Quote(q) if q.owner == Some(draft.entity_id()) => Some(q),
            _ => None,
        });
        if !quotes.clone().eq(&self.reading.quotes) {
            self.reading.quotes = quotes.cloned().collect();
            self.reading.revision += 1;
        }
    }
}

impl Desktop {
    pub(in crate::desktop) fn reveal_anchor(&mut self, anchor: &Arc<Anchor>) {
        if let Some(c) = self.active_session()
            && c.saved_id() == Some(&anchor.session)
            && let Some(quote) = c.resolve_anchor(anchor, self.theme)
        {
            self.reveal_quote(&quote);
        }
    }

    pub(in crate::desktop::view) fn reveal_quote(&mut self, quote: &Quote) -> bool {
        let theme = self.theme;
        let Some(session) = self.active_session_mut() else {
            return false;
        };
        let Some(first) = quote.parts.first() else {
            return false;
        };
        if quote.owner != Some(session.composer.draft.entity_id()) {
            return false;
        }
        let (raw, offset, _) = first.block;
        let Some(row) = Activity::block(&session.frame, raw) else {
            return false;
        };
        if !matches!(row.kind, BlockKind::Assistant | BlockKind::Stopped) {
            return false;
        }
        let Some(slice) = session
            .activity
            .render_slices(raw, row)
            .find(|p| p.start == offset)
        else {
            return false;
        };
        let mut passage = Passage::default();
        passage.append(raw, slice, &row.body, theme);
        let Some((_, span)) = passage.parts.iter().find(|(id, _)| *id == first.block) else {
            return false;
        };
        let end = first.start + first.excerpt.len();
        if passage.text[span.clone()].get(first.start..end)
            != Some(&quote.text[first.excerpt.clone()])
        {
            return false;
        }
        let Some(item_ix) = session.activity.reveal_slice(
            raw,
            offset,
            &session.frame.history.blocks,
            &session.list,
        ) else {
            return false;
        };
        session.switch_panel(Panel::Session);
        session.composer.expanded = false;
        session.reading.clear_selection();
        session.reading.reveal = Some((first.block, first.start));
        session.reading.revision += 1;
        session.list.scroll_to(gpui::ListOffset {
            item_ix,
            offset_in_item: if item_ix == 0 {
                px(0.)
            } else {
                -px(crate::ui::HEADER)
            },
        });
        true
    }
}

// First reveal the virtual slice, then position the selected line after wrapping.
fn reveal_after_layout(
    block: Div,
    index: BlockId,
    start: usize,
    style: TranscriptContext,
    layout: TextLayout,
    view: WeakEntity<Desktop>,
) -> Div {
    block.on_children_prepainted(move |_, _, cx| {
        let Some(point) = layout.position_for_index(start) else {
            return;
        };
        let view = view.clone();
        cx.defer(move |cx| {
            let _ = view.update(cx, |s, cx| {
                let Some(session) = style.current(s) else {
                    return;
                };
                if session.reading.reveal == Some((index, start)) {
                    session.reading.reveal = None;
                    let top = session.list.viewport_bounds().top() + px(crate::ui::HEADER + 24.);
                    session.list.scroll_by(point.y - top);
                    cx.notify();
                }
            });
        });
    })
}

fn file_links(
    block: Div,
    files: Vec<(Range<usize>, std::path::PathBuf)>,
    index: BlockId,
    len: usize,
    style: TranscriptContext,
    layout: &TextLayout,
    view: &WeakEntity<Desktop>,
) -> Div {
    if files.is_empty() || style.panel != Panel::Session {
        return block.cursor_text();
    }
    let whole = files[0].0 == (0..len);
    let layout = layout.clone();
    let view = view.clone();
    block
        .cursor_text()
        .when(whole, |b| b.cursor_pointer())
        .on_mouse_up(MouseButton::Left, move |e, w, cx| {
            if e.click_count != 1 || e.modifiers.shift {
                return;
            }
            let Ok(pos) = layout.index_for_position(e.position) else {
                return;
            };
            let Some((range, path)) = files.iter().find(|(r, _)| r.contains(&pos)) else {
                return;
            };
            let _ = view.update(cx, |app, cx| {
                let Some(session) = style.current(app) else {
                    return;
                };
                let Some(sel) = &session.reading.selection else {
                    return;
                };
                if sel.origin != index
                    || !sel.range().is_empty()
                    || !(range.start..=range.end).contains(&sel.anchor.start)
                {
                    return;
                }
                let path = oven_host::project_relative(path, &session.root).unwrap_or(path);
                if path.is_absolute() || path.as_os_str().is_empty() {
                    return;
                }
                let path = path.to_owned();
                session.reading.clear_selection();
                app.select_tool(Some(crate::desktop::Tool::Document(path)), w, cx);
                cx.stop_propagation();
            });
        })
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
            popup: None,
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

    pub fn end_drag(&mut self, p: Point<Pixels>) -> bool {
        if let Some(sel) = &mut self.selection
            && sel.clicks > 0
        {
            sel.clicks = 0;
            sel.popup = Some(p);
            return !sel.range().is_empty();
        }
        false
    }

    pub(in crate::desktop) fn hide_popup(&mut self) -> bool {
        self.selection
            .as_mut()
            .and_then(|sel| sel.popup.take())
            .is_some()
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
            .child(self.selectable(
                index,
                RichText {
                    text: body,
                    styles,
                    ..Default::default()
                },
                presentation,
                div(),
                view,
            ))
            .into_any_element()
    }

    fn mark_text(
        &self,
        mut styles: Styles,
        index: BlockId,
        body: &str,
        style: TranscriptContext,
    ) -> Styles {
        let t = style.theme;
        if style.panel == Panel::Session {
            for range in self.side_markers(index, body) {
                styles = background(styles, range, t.selection_marker());
            }
            for range in self.markers(index, body) {
                styles = background(styles, range, t.quote_marker());
            }
        }
        if let Some(range) = self
            .selection
            .as_ref()
            .and_then(|s| s.highlight(index, body))
        {
            styles = if style.panel == Panel::Session {
                background(styles, range, t.selection_marker())
            } else {
                selection_styles(styles, range, t)
            };
        }
        styles
    }

    pub(super) fn selectable(
        &self,
        index: BlockId,
        text: RichText,
        presentation: (TranscriptContext, bool),
        block: Div,
        view: WeakEntity<Desktop>,
    ) -> Div {
        let RichText {
            text,
            mut styles,
            files,
            streaming,
        } = text;
        let body = SharedString::from(text);
        if !files.is_empty() {
            styles = combine_highlights(
                styles,
                files.iter().map(|(r, _)| {
                    (
                        r.clone(),
                        HighlightStyle {
                            underline: Some(gpui::UnderlineStyle {
                                thickness: px(1.),
                                ..Default::default()
                            }),
                            ..Default::default()
                        },
                    )
                }),
            )
            .collect();
        }
        let (style, tool) = presentation;
        let t = style.theme;
        let styles = self.mark_text(styles, index, &body, style);
        let styled = StyledText::new(body.clone());
        let layout = styled.layout().clone();
        let block = file_links(block, files, index, body.len(), style, &layout, &view);
        let block = if let Some((_, start)) = self.reveal.filter(|(id, _)| *id == index) {
            reveal_after_layout(block, index, start, style, layout.clone(), view.clone())
        } else {
            block
        };
        let content = if style.panel != Panel::Session {
            styled.with_highlights(styles).into_any_element()
        } else if streaming {
            super::stream::LiveText {
                part: index.2,
                body: body.clone(),
                text: super::glass::Text(styled, self.glass.clone()),
                styles,
            }
            .into_any_element()
        } else {
            super::glass::Text(styled.with_highlights(styles), self.glass.clone())
                .into_any_element()
        };
        let context_layout = layout.clone();
        let context_view = view.clone();
        let drag = layout.clone();
        let drag_body = body.clone();
        let weak = view.clone();
        block
            .debug_selector(move || format!("text-{}-{}-{}", index.0, index.1, index.2))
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
                if style.panel != Panel::Session {
                    return;
                }
                let _ = context_view.update(cx, |app, cx| {
                    let Some(session) = style.current(app) else {
                        return;
                    };
                    let pos = context_layout.index_for_position(e.position).ok();
                    if !session.reading.contains(index, pos) {
                        session.reading.clear_selection();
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
                    let Some(session) = style.current(app) else {
                        return;
                    };
                    session.dock.selection = style.panel;
                    if session.panel() != style.panel {
                        session.dock.focus.focus(w, cx);
                    } else {
                        app.focus.focus(w, cx);
                    }
                    if !e.modifiers.shift
                        || !app.extend_reading(style.panel, index, &body, range.clone(), true)
                    {
                        app.begin_reading(style.panel, index, body.clone(), range, clicks);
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
                    let Some(session) = style.current(app) else {
                        return;
                    };
                    if session.dock.selection != style.panel {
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
            .child(content)
    }
}

impl super::Session {
    pub(in crate::desktop) fn can_ask_side(&self, index: usize) -> bool {
        self.chat.origin.is_none()
            && !self.chat.loading
            && self.saved_id().is_some()
            && self.quotable(index)
            && self.frame.history.blocks.get(index).is_some_and(|b| {
                b.timestamp_ms.is_some() && (b.message_index.is_some() || b.archive_index.is_some())
            })
    }

    pub(in crate::desktop) fn quotable(&self, index: usize) -> bool {
        self.panel() == Panel::Session
            && self.showing_draft()
            && !self.read_only()
            && self
                .reading
                .selected(index)
                .is_some_and(|v| !v.trim().is_empty())
            && Activity::block(&self.frame, index)
                .is_some_and(|r| matches!(r.kind, BlockKind::Assistant | BlockKind::Stopped))
    }
}

impl Desktop {
    pub(in crate::desktop) fn selection_popup(
        &self,
        w: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        use super::Key;
        let session = self.active_session()?;
        let sel = session.reading.selection.as_ref()?;
        let index = sel.origin.0;
        let mut pos = sel.popup?;
        if self.menu.is_some()
            || self.text_preview.is_some()
            || self.preview.is_some()
            || !self.focus.is_focused(w)
            || !session.quotable(index)
            || session.composer.draft.read(cx).composing()
        {
            return None;
        }
        pos.y -= px(44.);
        let t = self.theme;
        let mut row = crate::ui::bar()
            .gap_1()
            .p_1()
            .bg(rgb(t.page))
            .border_1()
            .border_color(rgb(t.line))
            .rounded_lg()
            .shadow_md()
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation());
        for (name, key, icon) in [
            ("side-chat", Key::SideChat, Icon::Chat),
            ("quote", Key::Quote, Icon::Quote),
            ("copy", Key::Copy, Icon::Copy),
        ] {
            if key == Key::SideChat && !session.can_ask_side(index) {
                continue;
            }
            row = row.child(
                t.control(name)
                    .debug_selector(move || format!("selection-{name}"))
                    .aria_label(self.t(key))
                    .px_2()
                    .h(px(26.))
                    .gap_1()
                    .child(icon.draw(14.).text_color(rgb(t.ink)))
                    .child(self.t(key))
                    .on_click(
                        cx.listener(move |app, _, w, cx| app.message_action(index, key, w, cx)),
                    ),
            );
        }
        Some(
            gpui::deferred(
                gpui::anchored()
                    .position(pos)
                    .snap_to_window_with_margin(px(8.))
                    .child(row),
            )
            .into_any_element(),
        )
    }
}
