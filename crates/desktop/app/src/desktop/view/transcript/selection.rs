use super::markdown::RichText;
use super::{
    Activity, BlockId, BlockKind, Reading, Styles, Theme, TranscriptContext, passage::Passage,
};
use crate::desktop::session::links::{locate, message_key};
use crate::ui::input::inline::{Item, Quote, QuotePart};
use crate::{
    desktop::{Desktop, LocalSessionId, Panel, menu::Subject},
    ui::{Icon, input::clicked_range},
};
use gpui::{
    AnyElement, Context, Div, HighlightStyle, MouseButton, Pixels, Point, SharedString, StyledText,
    TextLayout, WeakEntity, Window, combine_highlights, div, prelude::*, px, rgb,
};
use oven_store::chat::Anchor;
use std::{ops::Range, sync::Arc};
use unicode_segmentation::GraphemeCursor;

const DENSE_MARKS: usize = 32;

pub(super) fn selection_styles(styles: Styles, selected: Range<usize>, t: Theme) -> Styles {
    background(styles, selected, t.highlight)
}

fn background(styles: Styles, selected: Range<usize>, color: u32) -> Styles {
    backgrounds(styles, std::slice::from_ref(&selected), color)
}

// Split all boundaries of one color together. GPUI doesn't guarantee
// precedence when two highlights set the same background.
fn backgrounds(styles: Styles, ranges: &[Range<usize>], color: u32) -> Styles {
    if ranges.is_empty() {
        return styles;
    }
    let boundaries = ranges
        .iter()
        .cloned()
        .map(|range| (range, HighlightStyle::default()));
    let mut remaining = ranges;
    combine_highlights(styles, boundaries)
        .map(|(range, mut style)| {
            while remaining.first().is_some_and(|r| r.end <= range.start) {
                remaining = &remaining[1..];
            }
            if remaining.first().is_some_and(|r| r.start <= range.start) {
                style.background_color = Some(rgb(color).into());
            }
            (range, style)
        })
        .collect()
}

fn markers_background(styles: Styles, mut ranges: Vec<Range<usize>>, color: u32) -> Styles {
    ranges.sort_unstable_by_key(|r| r.start);
    ranges.dedup_by(|next, previous| {
        if next.start > previous.end {
            return false;
        }
        previous.end = previous.end.max(next.end);
        true
    });
    backgrounds(styles, &ranges, color)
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
        // Select All anchors at byte zero, before the first list marker.
        // Only anchors inside the selectable text need block-relative offsets.
        if self.anchor.start >= old.start {
            if !passage.text[new.clone()].starts_with(&self.text[old.start..self.anchor.end]) {
                return;
            }
            let remap = |pos| new.start + (pos - old.start);
            self.anchor = remap(self.anchor.start)..remap(self.anchor.end);
        }
        self.head = self.anchor.clone();
        self.parts = passage.parts;
        self.text = passage.text.into();
    }
}

impl Desktop {
    pub(in crate::desktop) fn sync_side_drafts(&mut self) {
        let Some(main) = self.active_session() else {
            return;
        };
        if main.reading.side_drafts.is_empty() {
            return;
        }
        let keep = |(id, q): &(LocalSessionId, Quote)| {
            self.sessions
                .get(id)
                .is_some_and(|c| c.chat.origin == q.anchor)
        };
        if main.reading.side_drafts.iter().all(keep) {
            return;
        }
        let drafts = main
            .reading
            .side_drafts
            .iter()
            .filter(|entry| keep(entry))
            .cloned()
            .collect();
        let main = self.active_session_mut().unwrap();
        main.reading.side_drafts = drafts;
        main.reading.revision += 1;
    }

    fn open_marker(&mut self, block: BlockId, offset: usize, cx: &mut Context<Self>) {
        let Some(c) = self.active_session() else {
            return;
        };
        let Some(sel) = &c.reading.selection else {
            return;
        };
        if sel.origin != block || !sel.range().is_empty() {
            return;
        }
        let matches = |q: &Quote| {
            q.parts
                .iter()
                .any(|p| p.block == block && (p.start..p.start + p.excerpt.len()).contains(&offset))
        };
        if c.reading
            .marks
            .saved
            .iter()
            .chain(&c.reading.quotes)
            .any(matches)
        {
            return;
        }
        let Some(at) = sel.popup else { return };
        if let Some((child, _)) = c.reading.side_drafts.iter().find(|(_, q)| matches(q))
            && let Some(child) = self.sessions.get(child)
            && let Some(anchor) = child.chat.origin.clone()
        {
            // A reply can already be saved while the parent's link markers
            // are still updating. Recheck access for that same live session.
            self.open_side_chat(child.frame.levels.session.id.clone(), anchor, at, cx);
            return;
        }
        if let Some(anchor) = c
            .reading
            .recovered_sides
            .iter()
            .find(|q| matches(q))
            .and_then(|q| q.anchor.clone())
        {
            self.open_side_chat(None, anchor, at, cx);
            return;
        }
        let Some(anchor) = c
            .reading
            .marks
            .side
            .iter()
            .find(|q| matches(q))
            .and_then(|q| q.anchor.as_ref())
        else {
            return;
        };
        let Some(link) = c
            .chat
            .links
            .iter()
            .find(|l| l.side() && l.anchor == *anchor)
        else {
            return;
        };
        self.open_side_chat(Some(link.target.clone()), anchor.clone(), at, cx);
    }

    pub(in crate::desktop) fn reading_focused(&self, w: &Window) -> bool {
        self.showing_workspace()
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
        let Some(session) = self.reading_id().and_then(|id| self.sessions.get_mut(&id)) else {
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
            .reading_id()
            .and_then(|id| self.sessions[&id].diff_passage(panel, index));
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
        let Some(session) = self.reading_id().and_then(|id| self.sessions.get_mut(&id)) else {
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
        if self.reading_id().is_some_and(|id| {
            let c = &self.sessions[&id];
            c.panel() == Panel::Session && c.dock.selection == Panel::Session
        }) {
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
        if let Some(ranges) = self.marks.received.get(&id.0) {
            return ranges
                .iter()
                .filter_map(|r| {
                    let start = r.start.saturating_sub(id.1);
                    let end = r.end.saturating_sub(id.1).min(body.len());
                    (start < end && body.get(start..end).is_some()).then_some(start..end)
                })
                .collect();
        }
        Self::quote_ranges(self.quotes.iter().chain(&self.marks.saved), id, body)
    }

    pub(in crate::desktop) fn selection_point(&self) -> Option<Point<Pixels>> {
        self.selection.as_ref()?.popup
    }

    pub(in crate::desktop) fn keep_side_draft(
        &mut self,
        child: LocalSessionId,
        anchor: Arc<Anchor>,
        owner: gpui::EntityId,
    ) {
        if self.side_drafts.iter().any(|(id, _)| *id == child) {
            return;
        }
        if let Some(index) = self
            .recovered_sides
            .iter()
            .position(|q| q.anchor.as_ref() == Some(&anchor))
        {
            self.side_drafts
                .push((child, self.recovered_sides.remove(index)));
            self.revision += 1;
        } else if self.has_selection() {
            let mut quote = self.quote(owner);
            if quote.text == anchor.text {
                quote.anchor = Some(anchor);
                self.side_drafts.push((child, quote));
                self.revision += 1;
            }
        }
    }

    pub(in crate::desktop) fn side_markers(&self, id: BlockId, body: &str) -> Vec<Range<usize>> {
        Self::quote_ranges(
            self.marks
                .side
                .iter()
                .chain(&self.recovered_sides)
                .chain(self.side_drafts.iter().map(|(_, q)| q)),
            id,
            body,
        )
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

    pub(in crate::desktop) fn resolve_anchor(
        &self,
        anchor: &Arc<Anchor>,
        theme: Theme,
    ) -> Option<Quote> {
        if let Some(quote) = self
            .reading
            .marks
            .side
            .iter()
            .find(|q| q.anchor.as_ref() == Some(anchor))
        {
            let mut quote = quote.clone();
            quote.owner = Some(self.composer.draft.entity_id());
            return Some(quote);
        }
        let raw = locate(&self.frame.history.blocks, &anchor.message)?;
        let row = &self.frame.history.blocks[raw];
        let mut passage = Passage::default();
        for slice in self.activity.render_slices(raw, row) {
            passage.append(raw, slice, &row.body, theme);
            if passage.text.len() >= anchor.start.saturating_add(anchor.text.len()) {
                break;
            }
        }
        let mut quote = passage.resolve(anchor)?;
        quote.owner = Some(self.composer.draft.entity_id());
        Some(quote)
    }

    pub(in crate::desktop) fn sync_quotes(&mut self, cx: &gpui::App) {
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
        let Some(id) = self
            .active
            .into_iter()
            .chain(self.side_id())
            .find(|id| quote.owner == Some(self.sessions[id].composer.draft.entity_id()))
        else {
            return false;
        };
        let session = self.sessions.get_mut(&id).unwrap();
        let Some(first) = quote.parts.first() else {
            return false;
        };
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
            offset_in_item: if item_ix == 0 || self.active != Some(id) {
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
                let side = s.active != Some(style.session);
                let Some(session) = style.current(s) else {
                    return;
                };
                if session.reading.reveal != Some((index, start)) {
                    return;
                }
                session.reading.reveal = None;
                let viewport = session.list.viewport_bounds();
                let inset = if side {
                    px(24.).min(viewport.size.height * 0.5)
                } else {
                    px(crate::ui::HEADER + 24.)
                };
                session.scroll_transcript_by(point.y - viewport.top() - inset);
                cx.notify();
            });
        });
    })
}

// Draw behind the text so selections, links and quote marks stay visible.
pub(super) fn inline_code(
    styled: StyledText,
    block: Div,
    inline: Vec<Range<usize>>,
    t: Theme,
) -> (StyledText, Div) {
    if inline.is_empty() {
        return (styled, block);
    }
    let layout = styled.layout().clone();
    let family = if cfg!(windows) {
        "Consolas"
    } else if cfg!(target_os = "macos") {
        "Menlo"
    } else {
        "monospace"
    };
    let styled =
        styled.with_font_family_overrides(inline.iter().map(|r| (r.clone(), family.into())));
    let bg = gpui::canvas(
        |_, _, _| (),
        move |_, _, w, _| {
            let color = rgb(t.faint).into();
            let ranges = inline.iter().map(|range| (range, color));
            super::marker_layer::paint_ranges(&layout, ranges, w, |bounds, color| {
                let inset = gpui::point(px(2.), -px(2.));
                let rect = gpui::Bounds::from_corners(
                    bounds.origin - inset,
                    bounds.bottom_right() + inset,
                );
                gpui::fill(rect, color).corner_radii(px(5.))
            });
        },
    )
    .absolute()
    .inset_0();
    (styled, block.relative().child(bg))
}

fn file_styles(styles: Styles, files: &[(Range<usize>, std::path::PathBuf)]) -> Styles {
    if files.is_empty() {
        return styles;
    }
    let style = HighlightStyle {
        underline: Some(gpui::UnderlineStyle {
            thickness: px(1.),
            ..Default::default()
        }),
        ..Default::default()
    };
    combine_highlights(styles, files.iter().map(|(r, _)| (r.clone(), style))).collect()
}

impl TranscriptContext {
    pub(super) fn open_file(
        self,
        path: &std::path::Path,
        preview: bool,
        app: &mut Desktop,
        w: &mut Window,
        cx: &mut Context<Desktop>,
    ) {
        let Some(session) = self.current(app) else {
            return;
        };
        let path = oven_host::project_relative(path, &session.root).unwrap_or(path);
        if path.is_absolute() || path.as_os_str().is_empty() {
            return;
        }
        let path = path.to_owned();
        session.reading.clear_selection();
        if app.side_id() == Some(self.session) {
            app.activate(self.session, cx);
        }
        if preview {
            app.preview_report(path, w, cx);
        } else {
            app.select_tool(Some(crate::desktop::Tool::Document(path)), w, cx);
        }
        cx.stop_propagation();
    }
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
                style.open_file(path, false, app, w, cx);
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
    pub(super) fn retain_waiting_selection(
        &mut self,
        old: &crate::model::Frame,
        new: &crate::model::Frame,
    ) {
        if let Some(selection) = &mut self.selection
            && old.waiting_at(selection.origin.0).is_some()
        {
            if let Some(index) = old.moved_waiting_message(selection.origin.0, new) {
                selection.origin.0 = index;
            } else {
                self.clear_selection();
            }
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
            styles =
                markers_background(styles, self.side_markers(index, body), t.selection_marker());
            styles = markers_background(styles, self.markers(index, body), t.quote_marker());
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
            styles,
            files,
            inline,
            prefix: _,
            streaming,
        } = text;
        let body = SharedString::from(text);
        let styles = file_styles(styles, &files);
        let (style, tool) = presentation;
        let t = style.theme;
        let plain = !streaming && styles.is_empty() && inline.is_empty();
        let mut styles = self.mark_text(styles, index, &body, style);
        let styled = StyledText::new(body.clone());
        let layout = styled.layout().clone();
        let (styled, block) = inline_code(styled, block, inline, t);
        let block = block.when(
            plain && styles.len() >= DENSE_MARKS && !body.contains('\n'),
            |b| {
                b.child(super::marker_layer::behind_text(
                    layout.clone(),
                    std::mem::take(&mut styles),
                ))
            },
        );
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
                text: super::glass::Text::new(styled, self.glass.clone()),
                styles,
            }
            .into_any_element()
        } else {
            super::glass::Text::new(styled, self.glass.clone())
                .highlighted(styles, &body)
                .into_any_element()
        };
        let click_layout = layout.clone();
        let click_view = view.clone();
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
                    let dock = session.panel() != style.panel;
                    if dock {
                        app.active_session().unwrap().dock.focus.focus(w, cx);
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
            .on_mouse_up(MouseButton::Left, move |e, _, cx| {
                if e.click_count != 1 || e.modifiers.shift || style.panel != Panel::Session {
                    return;
                }
                let Ok(offset) = click_layout.index_for_position(e.position) else {
                    return;
                };
                let _ = click_view.update(cx, |app, cx| {
                    if app.active == Some(style.session) && app.reading_id() == app.active {
                        app.open_marker(index, offset, cx);
                    }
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
                    if session.dock.selection != style.panel
                        || app.reading_id() != Some(style.session)
                    {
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
            && self.chat.ready()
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
        let id = self.reading_id()?;
        let session = &self.sessions[&id];
        let focus = &self.focus;
        let sel = session.reading.selection.as_ref()?;
        let index = sel.origin.0;
        let mut pos = sel.popup?;
        if self.menu.is_some()
            || self.text_preview.is_some()
            || self.preview.is_some()
            || !focus.is_focused(w)
            || !session.quotable(index)
            || session.composer.draft.read(cx).composing()
        {
            return None;
        }
        pos.y -= px(44.);
        let mut toolbar = gpui::anchored().position(pos);
        if let Some(popup) = &self.navigation.popup {
            use crate::desktop::view::side_chat;
            if pos.x > side_chat::left(w, popup.at.x) + side_chat::width(w) * 0.5 {
                toolbar = toolbar.anchor(gpui::Anchor::TopRight);
            }
        }
        let t = self.theme;
        let mut row = t
            .menu_surface(crate::ui::bar().gap_1())
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation());
        for (name, key, icon) in [
            ("side-chat", Key::SideChat, Icon::Chat),
            ("quote", Key::Quote, Icon::Quote),
            ("copy", Key::Copy, Icon::Copy),
        ] {
            if key == Key::SideChat && (self.active != Some(id) || !session.can_ask_side(index)) {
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
            gpui::deferred(toolbar.snap_to_window_with_margin(px(8.)).child(row))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{HighlightStyle, Styles, background, markers_background, rgb};

    #[gpui::test]
    fn inline_code_background_follows_wrapped_glyphs(cx: &mut gpui::TestAppContext) {
        use super::super::{RenderBlock, markdown};
        use super::{StyledText, Theme, inline_code};
        use gpui::{Background, VisualTestContext, WindowAppearance, div, prelude::*, px, size};

        struct Sample {
            text: &'static str,
            theme: Theme,
        }
        impl Render for Sample {
            fn render(&mut self, _: &mut gpui::Window, _: &mut Context<Self>) -> impl IntoElement {
                let Some(RenderBlock::Text(body)) = markdown(self.text, self.theme).pop() else {
                    panic!("expected a paragraph")
                };
                let (text, block) = inline_code(
                    StyledText::new(body.text),
                    div().w_full().text_size(px(16.)).line_height(px(24.)),
                    body.inline,
                    self.theme,
                );
                block.child(text.with_highlights(body.styles))
            }
        }

        for (text, appearance, fragments) in [
            (
                "串 `[:0]`、裸指针重建切片、`std.mem.splitSequence`",
                WindowAppearance::Light,
                1,
            ),
            (
                "切片 `[:0]`<br>裸指针重建切片、`std.mem.splitSequence`",
                WindowAppearance::Dark,
                1,
            ),
            (
                "切片 `[:0]`<br>`splitSequence splitSequence`",
                WindowAppearance::Dark,
                2,
            ),
        ] {
            let theme = Theme::new(appearance);
            let wide = size(px(780.), px(120.));
            let window = cx.open_window(wide, |_, _| Sample { text, theme });
            let mut ui = VisualTestContext::from_window(window.into(), cx);
            let backgrounds = |ui: &mut VisualTestContext| {
                ui.update(|w, _| {
                    let mut rects = w
                        .painted_quads()
                        .into_iter()
                        .filter(|q| q.background == Background::from(rgb(theme.faint)))
                        .map(|q| q.bounds.map(|v| px(v.as_f32() / w.scale_factor())))
                        .collect::<Vec<_>>();
                    rects.sort_by_key(|rect| (rect.top(), rect.left()));
                    rects.dedup();
                    rects
                })
            };
            let before = backgrounds(&mut ui);
            assert_eq!(before.len(), 2, "{before:?}");
            // Force a break before the last word independently of platform font metrics.
            ui.simulate_resize(size(before[1].right() - px(16.), wide.height));
            let wrapped = backgrounds(&mut ui);
            assert_eq!(wrapped.len(), 1 + fragments, "{wrapped:?}");
            assert_eq!(wrapped[0], before[0]);
            assert!(wrapped[fragments].top() > before[1].bottom());
            // Each fragment includes 2 px of padding at both ends.
            let width: f32 = wrapped[1..]
                .iter()
                .map(|b| f32::from(b.size.width) - 4.)
                .sum();
            assert!(
                (width - (f32::from(before[1].size.width) - 4.)).abs() <= 2.,
                "{wrapped:?}"
            );
            ui.simulate_resize(wide);
            assert_eq!(backgrounds(&mut ui), before);
        }
    }

    #[test]
    fn batched_markers_preserve_overlap_precedence_and_inline_styles() {
        let syntax = HighlightStyle {
            color: Some(rgb(0x123456).into()),
            background_color: Some(rgb(0x444444).into()),
            ..Default::default()
        };
        let mut sequential = vec![(1..7, syntax)];
        let mut batched = sequential.clone();
        for (color, ranges) in [
            (0xffff00, vec![8..12, 0..4, 2..5, 8..12, 12..14]),
            (0x0000ff, vec![9..10, 3..6, 4..5]),
            (0xffff00, vec![4..5, 10..11]),
        ] {
            for range in &ranges {
                sequential = background(sequential, range.clone(), color);
            }
            batched = markers_background(batched, ranges, color);
        }
        for i in 0..16 {
            let at = |runs: &Styles| {
                runs.iter()
                    .find(|(r, _)| r.contains(&i))
                    .map(|(_, s)| (s.color, s.background_color))
            };
            assert_eq!(at(&batched), at(&sequential), "offset {i}");
        }
    }

    #[test]
    fn duplicate_and_touching_markers_share_one_run() {
        let ranges = (0..512).rev().map(|start| start..start + 2).collect();
        let styles = markers_background(Vec::new(), ranges, 0xffee00);
        assert_eq!(styles.len(), 1);
        assert_eq!(styles[0].0, 0..513);
        assert_eq!(styles[0].1.background_color, Some(rgb(0xffee00).into()));
    }
}
