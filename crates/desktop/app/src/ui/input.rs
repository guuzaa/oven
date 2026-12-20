#[cfg(test)]
mod gpui_tests;
mod history;
mod paste;
use super::Theme;
use crate::i18n::{Key, Locale};
use gpui::{prelude::*, *};
use icu_segmenter::WordSegmenter;
use oven_app::images::ClipboardImages;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

impl EventEmitter<ClipboardImages> for Field {}

impl Focusable for Field {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

#[derive(Clone, Copy, PartialEq)]
struct DraftLayout {
    width: Pixels,
    lang: Locale,
    theme: Theme,
    focused: bool,
    offset: Point<Pixels>,
}

pub struct Field {
    draft_layout: std::cell::Cell<Option<DraftLayout>>,
    menu: Option<Point<Pixels>>,
    pub focus: FocusHandle,
    pub text: String,
    hint: Key,
    secret: bool,
    crlf: bool,
    anchor: usize,
    cursor: usize,
    preferred_x: Option<Pixels>,
    marked: Option<Range<usize>>,
    layout: Option<TextLayout>,
    dragging: bool,
    scroll: ScrollHandle,
    reveal: bool,
    history: history::History,
}

fn caret_boundary(text: &str, index: usize) -> usize {
    if text[..index].ends_with('\r') && text[index..].starts_with('\n') {
        index - 1
    } else {
        index
    }
}

fn byte(s: &str, units: usize) -> usize {
    let mut count = 0;
    for (i, c) in s.char_indices() {
        count += c.len_utf16();
        if count > units {
            return caret_boundary(s, i);
        }
    }
    s.len()
}

pub(crate) fn clicked_range(text: &str, index: usize, clicks: usize) -> Range<usize> {
    if clicks >= 3 {
        let mut line = line_range(text, index);
        if line.end < text.len() {
            line.end += if text[line.end..].starts_with("\r\n") {
                2
            } else {
                1
            };
        }
        return line;
    }
    let line = line_range(text, index);
    let mut start = line.start;
    for offset in WordSegmenter::new_dictionary(Default::default()).segment_str(&text[line.clone()])
    {
        let end = line.start + offset;
        if end > index {
            return start..end;
        }
        start = end;
    }
    index..index
}

fn line_range(text: &str, caret: usize) -> Range<usize> {
    let start = text[..caret].rfind('\n').map_or(0, |i| i + 1);
    let end = text[caret..].find('\n').map_or(text.len(), |i| caret + i);
    start..caret_boundary(text, end)
}

fn word_boundary(text: &str, caret: usize, forward: bool) -> usize {
    if forward {
        text[caret..]
            .split_word_bound_indices()
            .find(|(_, part)| !part.trim().is_empty())
            .map_or(text.len(), |(i, part)| caret + i + part.len())
    } else {
        text[..caret]
            .split_word_bound_indices()
            .rev()
            .find(|(_, part)| !part.trim().is_empty())
            .map_or(0, |(i, _)| i)
    }
}

impl Field {
    // GPUI can replay the text, caret and platform input handler between
    // edits. Let the field measure itself again whenever wrapping may change.
    pub fn composer_input(
        field: &Entity<Self>,
        chat_width: Option<Pixels>,
        w: &Window,
        cx: &App,
    ) -> AnyElement {
        let state = field.read(cx);
        let Some(width) = chat_width else {
            // A review panel can reflow the same draft at a different width.
            state.draft_layout.take();
            return field.clone().into_any_element();
        };
        let key = DraftLayout {
            width,
            lang: *cx.global(),
            theme: crate::ui::current_theme(w, cx),
            focused: state.focus.is_focused(w),
            offset: state.scroll.offset(),
        };
        if state.draft_layout.replace(Some(key)) == Some(key)
            && !state.reveal
            && state.menu.is_none()
            && !state.composing()
            && state.layout.is_some()
        {
            let height = state.bounds().size.height;
            if height > px(0.) {
                return field
                    .clone()
                    .cached(div().w_full().h(height).style().clone())
                    .into_any_element();
            }
        }
        field.clone().into_any_element()
    }

    pub fn bounds(&self) -> Bounds<Pixels> {
        self.scroll.bounds()
    }

    pub fn new(hint: Key, secret: bool, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| Self {
            draft_layout: Default::default(),
            menu: None,
            focus: cx.focus_handle(),
            text: String::new(),
            hint,
            secret,
            crlf: false,
            anchor: 0,
            cursor: 0,
            preferred_x: None,
            marked: None,
            layout: None,
            dragging: false,
            scroll: ScrollHandle::new(),
            reveal: false,
            history: Default::default(),
        })
    }
    pub fn composing(&self) -> bool {
        self.marked.is_some()
    }
    pub fn set(&mut self, text: String, cx: &mut Context<Self>) {
        self.menu = None;
        self.history = Default::default();
        self.layout = None;
        self.preferred_x = None;
        self.text = text;
        self.cursor = self.text.len();
        self.anchor = self.cursor;
        self.marked = None;
        self.reveal = true;
        cx.notify();
    }
    pub fn set_file(&mut self, text: String, cx: &mut Context<Self>) {
        self.crlf = text
            .split_once('\n')
            .is_some_and(|(line, _)| line.ends_with('\r'));
        self.set(text, cx);
        self.cursor = 0;
        self.anchor = 0;
    }
    pub(crate) fn snapshot_for_save(&mut self) -> String {
        self.history.boundary();
        self.text.clone()
    }
    pub fn caret(&self) -> Option<usize> {
        (!self.composing() && self.cursor == self.anchor).then_some(self.cursor)
    }
    pub fn replace_bytes(
        &mut self,
        range: Range<usize>,
        text: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text_in_range(Some(self.units(range)), text, w, cx);
    }
    pub(crate) fn paste(&mut self, text: &str, w: &mut Window, cx: &mut Context<Self>) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        self.replace(self.selection(), &text, false, w, cx)
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }
    fn replacement_range(&self, range: Option<Range<usize>>) -> Range<usize> {
        range
            .map(|r| self.bytes(r))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection())
    }
    fn bytes(&self, r: Range<usize>) -> Range<usize> {
        byte(&self.text, r.start.min(r.end))..byte(&self.text, r.end)
    }
    fn units(&self, r: Range<usize>) -> Range<usize> {
        self.text[..r.start].encode_utf16().count()..self.text[..r.end].encode_utf16().count()
    }
    fn visual(&self, i: usize) -> usize {
        if self.secret {
            self.text[..i].chars().count() * '•'.len_utf8()
        } else {
            i
        }
    }
    fn index(&self, p: Point<Pixels>) -> usize {
        let Some(layout) = &self.layout else { return 0 };
        let i = layout.index_for_position(p).unwrap_or_else(|i| i);
        if self.secret {
            self.text
                .char_indices()
                .nth(i / '•'.len_utf8())
                .map_or(self.text.len(), |(n, _)| n)
        } else {
            caret_boundary(&self.text, self.text.floor_char_boundary(i))
        }
    }
    fn select(&mut self, i: usize, extend: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.history.boundary();
        self.preferred_x = None;
        self.cursor = i;
        if !extend {
            self.anchor = i
        }
        self.reveal = true;
        w.notify_text_selection_changed(&self.focus);
        cx.notify()
    }
    fn replace(
        &mut self,
        range: Range<usize>,
        text: &str,
        typing: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let converted;
        let text = if self.hint == Key::Search && text.contains(['\r', '\n']) {
            converted = text.replace("\r\n", " ").replace(['\r', '\n'], " ");
            &converted
        } else if self.crlf && text.contains('\n') {
            converted = text.replace("\r\n", "\n").replace('\n', "\r\n");
            &converted
        } else {
            text
        };
        let composing = self.marked.take().is_some();
        if !self.secret && !composing && self.text[range.clone()] != *text {
            self.history.record(
                &self.text,
                self.anchor,
                self.cursor,
                typing && range.is_empty() && self.cursor == range.start,
            );
        }
        self.cursor = range.start + text.len();
        self.anchor = self.cursor;
        self.text.replace_range(range, text);
        if composing {
            self.history.finish_composition(&self.text);
        }
        self.changed(w, cx);
    }

    fn changed(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.preferred_x = None;
        self.reveal = true;
        w.notify_text_input_changed(&self.focus);
        cx.notify()
    }

    fn delete_to(&mut self, end: usize, w: &mut Window, cx: &mut Context<Self>) {
        let range = if self.anchor == self.cursor {
            self.cursor.min(end)..self.cursor.max(end)
        } else {
            self.selection()
        };
        self.replace(range, "", false, w, cx)
    }

    pub(crate) fn copy_selection(
        &mut self,
        cut: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<ClipboardItem> {
        let sel = self.selection();
        if self.secret || sel.is_empty() {
            return None;
        }
        let item = ClipboardItem::new_string(self.text[sel].to_owned());
        if cut {
            self.replace_text_in_range(None, "", w, cx);
        }
        Some(item)
    }

    fn clipboard(&mut self, action: Key, w: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        cx.notify();
        match action {
            Key::Cut | Key::Copy => {
                if let Some(item) = self.copy_selection(action == Key::Cut, w, cx) {
                    cx.write_to_clipboard(item);
                }
            }
            Key::Paste => {
                let Some(mut item) = cx.read_from_clipboard() else {
                    return;
                };
                if self.hint == Key::Draft
                    && let Some(images) = paste::take(&mut item, cx)
                {
                    cx.emit(images);
                } else if let Some(text) = item.text() {
                    self.paste(&text, w, cx);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn menu_actions(&self) -> &'static [Key] {
        if self.menu.is_none() {
            &[]
        } else if self.secret || self.selection().is_empty() {
            &[Key::Paste]
        } else {
            &[Key::Cut, Key::Copy, Key::Paste]
        }
    }

    fn menu(&self, t: Theme, cx: &Context<Self>) -> Option<AnyElement> {
        let pos = self.menu?;
        let mut menu = super::column().on_mouse_down_out(cx.listener(|s, _, _, cx| {
            s.menu = None;
            cx.notify();
        }));
        for (i, &key) in self.menu_actions().iter().enumerate() {
            let id = ("clipboard", i);
            menu = menu.child(
                t.button(id, cx.global::<Locale>().get(key), false)
                    .justify_start()
                    .on_click(cx.listener(move |s, _, w, cx| s.clipboard(key, w, cx))),
            );
        }
        Some(super::popup(pos, menu, t))
    }

    pub(crate) fn select_all(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.anchor = 0;
        self.select(self.text.len(), true, w, cx)
    }
    fn restore(&mut self, redo: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self
            .history
            .restore(redo, &mut self.text, &mut self.anchor, &mut self.cursor)
        {
            self.changed(w, cx);
        }
    }
    fn edit_actions(&self, field: Stateful<Div>, cx: &Context<Self>) -> Stateful<Div> {
        use crate::desktop::commands;
        let selected = !self.secret && !self.selection().is_empty();
        field.when(!self.composing(), |d| {
            d.on_action(cx.listener(|s, _: &commands::Paste, w, cx| s.clipboard(Key::Paste, w, cx)))
                .on_action(|_: &commands::Emoji, w, _| w.show_character_palette())
                .when(!self.text.is_empty(), |d| {
                    d.on_action(
                        cx.listener(|s, _: &commands::SelectAll, w, cx| s.select_all(w, cx)),
                    )
                })
                .when(selected, |d| {
                    d.on_action(
                        cx.listener(|s, _: &commands::Cut, w, cx| s.clipboard(Key::Cut, w, cx)),
                    )
                    .on_action(
                        cx.listener(|s, _: &commands::CopyText, w, cx| {
                            s.clipboard(Key::Copy, w, cx)
                        }),
                    )
                })
                .when(self.history.can_restore(false), |d| {
                    d.on_action(cx.listener(|s, _: &commands::Undo, w, cx| s.restore(false, w, cx)))
                })
                .when(self.history.can_restore(true), |d| {
                    d.on_action(cx.listener(|s, _: &commands::Redo, w, cx| s.restore(true, w, cx)))
                })
        })
    }
    pub(crate) fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.composing() {
            return;
        }
        if self.menu.take().is_some() {
            cx.notify();
            if e.keystroke.key == "escape" {
                cx.stop_propagation();
                return;
            }
        }
        let k = &e.keystroke;
        let shift = k.modifiers.shift;
        let cmd = if cfg!(target_os = "macos") {
            k.modifiers.platform
        } else {
            k.modifiers.control
        };
        let word = if cfg!(target_os = "macos") {
            k.modifiers.alt && !cmd
        } else {
            k.modifiers.control && !k.modifiers.alt
        };
        let sel = self.selection();
        let prev = || {
            self.text[..self.cursor]
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(i, _)| i)
        };
        let next = || {
            self.cursor
                + self.text[self.cursor..]
                    .graphemes(true)
                    .next()
                    .map_or(0, str::len)
        };
        match (cmd, k.key.as_str()) {
            (true, "z" | "y") if k.key == "z" || !cfg!(target_os = "macos") => {
                self.restore(shift || k.key == "y", w, cx)
            }
            (true, "a") => self.select_all(w, cx),
            (true, "v") => self.clipboard(Key::Paste, w, cx),
            (true, "c" | "x") if !sel.is_empty() && !self.secret => {
                self.clipboard(if k.key == "x" { Key::Cut } else { Key::Copy }, w, cx)
            }
            (_, "left" | "right") if word => self.select(
                word_boundary(&self.text, self.cursor, k.key == "right"),
                shift,
                w,
                cx,
            ),
            (_, "backspace" | "delete") if word => {
                let end = word_boundary(&self.text, self.cursor, k.key == "delete");
                self.delete_to(end, w, cx)
            }
            (true, "backspace" | "delete") if cfg!(target_os = "macos") => {
                let line = line_range(&self.text, self.cursor);
                self.delete_to(
                    if k.key == "backspace" {
                        line.start
                    } else {
                        line.end
                    },
                    w,
                    cx,
                )
            }
            (true, "home") | (true, "up") => self.select(0, shift, w, cx),
            (true, "end") | (true, "down") => self.select(self.text.len(), shift, w, cx),
            (false, "home") | (true, "left") => {
                self.select(line_range(&self.text, self.cursor).start, shift, w, cx)
            }
            (false, "end") | (true, "right") => {
                self.select(line_range(&self.text, self.cursor).end, shift, w, cx)
            }
            (false, "up" | "down")
                if matches!(
                    self.hint,
                    Key::Draft
                        | Key::FileContents
                        | Key::NoteBody
                        | Key::McpArgsExample
                        | Key::McpToml
                ) || (self.hint == Key::AnswerHint && !self.text.is_empty()) =>
            {
                if let Some(layout) = &self.layout
                    && let Some(mut point) = layout.position_for_index(self.visual(self.cursor))
                {
                    // Hit-test the adjacent visual line, including soft wraps.
                    let left = self.bounds().left();
                    let column = self.preferred_x.unwrap_or(point.x - left);
                    point.x = left + column;
                    point.y += layout.line_height() * if k.key == "up" { -0.5 } else { 1.5 };
                    self.select(self.index(point), shift, w, cx);
                    self.preferred_x = Some(column);
                }
            }
            (false, "left") => self.select(
                if !shift && !sel.is_empty() {
                    sel.start
                } else {
                    prev()
                },
                shift,
                w,
                cx,
            ),
            (false, "right") => self.select(
                if !shift && !sel.is_empty() {
                    sel.end
                } else {
                    next()
                },
                shift,
                w,
                cx,
            ),
            (false, "backspace" | "delete") => {
                self.delete_to(if k.key == "backspace" { prev() } else { next() }, w, cx)
            }
            (false, "enter")
                if matches!(
                    self.hint,
                    Key::FileContents | Key::NoteBody | Key::McpArgsExample | Key::McpToml
                ) || shift
                    && matches!(self.hint, Key::Draft | Key::AnswerHint | Key::NoteBody) =>
            {
                self.replace_text_in_range(None, "\n", w, cx)
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}
impl EntityInputHandler for Field {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.bytes(r);
        *actual = Some(self.units(range.clone()));
        Some(self.text[range].to_string())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.units(self.selection()),
            reversed: self.cursor < self.anchor,
        })
    }
    fn set_selected_text_range(&mut self, r: Range<usize>, w: &mut Window, cx: &mut Context<Self>) {
        let r = self.bytes(r);
        self.anchor = r.start;
        self.select(r.end, true, w, cx)
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.clone().map(|r| self.units(r))
    }
    fn unmark_text(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        self.history.finish_composition(&self.text);
        w.notify_text_input_changed(&self.focus);
        cx.notify()
    }
    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.replacement_range(r);
        let typing = s.chars().take(2).count() == 1 && !s.contains(char::is_whitespace);
        self.replace(range, s, typing, w, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        sel: Option<Range<usize>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.replacement_range(r);
        if !self.secret {
            self.history
                .begin_composition(&self.text, self.anchor, self.cursor);
        }
        let start = range.start;
        self.text.replace_range(range, s);
        self.cursor = start + s.len();
        self.anchor = self.cursor;
        self.marked = (!s.is_empty()).then_some(start..self.cursor);
        if let Some(sel) = sel {
            self.anchor = start + byte(s, sel.start);
            self.cursor = start + byte(s, sel.end)
        }
        if self.marked.is_none() {
            self.history.finish_composition(&self.text);
        }
        self.changed(w, cx);
    }
    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let l = self.layout.as_ref()?;
        let r = self.bytes(r);
        let p = l.position_for_index(self.visual(r.start))?;
        let end = l.position_for_index(self.visual(r.end))?;
        Some(Bounds::new(
            p,
            size((end.x - p.x).max(px(1.)), l.line_height()),
        ))
    }
    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.text[..self.index(p)].encode_utf16().count())
    }
}

fn reveal_cursor(scroll: &ScrollHandle, y: Pixels, w: &mut Window) {
    let viewport = scroll.bounds();
    let dy = (viewport.top() - y).max(px(0.)) + (viewport.bottom() - y - px(22.)).min(px(0.));
    if dy != px(0.) {
        scroll.set_offset(scroll.offset() + point(px(0.), dy));
        w.refresh()
    }
}

impl Render for Field {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = crate::ui::current_theme(_w, cx);
        let focus = self.focus.clone();
        let entity = cx.entity();
        let empty = self.text.is_empty();
        let mut value = if empty {
            cx.global::<Locale>().get(self.hint).to_owned()
        } else if self.secret {
            "•".repeat(self.text.chars().count())
        } else {
            self.text.clone()
        };
        // Keep an empty last line measurable after Shift+Enter.
        if value.ends_with('\n') {
            value.push('\u{200b}')
        }
        let r = self.marked.clone().unwrap_or_else(|| self.selection());
        let text = StyledText::new(value).with_highlights((!r.is_empty()).then(|| {
            (
                self.visual(r.start)..self.visual(r.end),
                HighlightStyle {
                    background_color: Some(rgb(theme.highlight).into()),
                    ..Default::default()
                },
            )
        }));
        let layout = text.layout().clone();
        let cursor = self.visual(self.cursor);
        let reveal = std::mem::take(&mut self.reveal);
        let scroll = self.scroll.clone();
        let field = div().id("field");
        let field = self.edit_actions(field, cx);
        field
            .role(if self.secret {
                Role::PasswordInput
            } else {
                Role::TextInput
            })
            .aria_label(cx.global::<Locale>().get(self.hint))
            .relative()
            .w_full()
            .min_h(px(if self.hint == Key::McpToml { 112. } else { 24. }))
            .when(self.hint == Key::FileContents, |b| {
                b.flex_1()
                    .font_family(if cfg!(windows) { "Consolas" } else { "Menlo" })
            })
            .when(self.hint != Key::FileContents, |b| b.max_h(px(112.)))
            .when(self.hint == Key::Search, |b| {
                b.flex()
                    .whitespace_nowrap()
                    .h(px(24.))
                    .overflow_x_scroll()
                    .overflow_y_hidden()
            })
            .when(self.hint != Key::Search, |b| b.overflow_y_scroll())
            .track_scroll(&scroll)
            .line_height(px(22.))
            .text_size(px(14.))
            .cursor_text()
            .track_focus(&focus)
            .when(empty, |d| d.text_color(rgb(theme.muted)))
            .on_key_down(cx.listener(Self::key))
            .children(self.menu(theme, cx))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|s, e: &MouseDownEvent, w, cx| {
                    if s.composing() {
                        return;
                    }
                    s.focus.focus(w, cx);
                    let index = s.index(e.position);
                    let range = s.selection();
                    if range.is_empty() || index < range.start || index > range.end {
                        s.select(index, false, w, cx);
                    }
                    s.menu = Some(e.position);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e: &MouseDownEvent, w, cx| {
                    s.focus.focus(w, cx);
                    s.dragging = true;
                    let index = s.index(e.position);
                    if e.click_count >= 2 && !s.composing() {
                        let range = if s.secret {
                            0..s.text.len()
                        } else {
                            clicked_range(&s.text, index, e.click_count)
                        };
                        s.anchor = range.start;
                        s.select(range.end, true, w, cx)
                    } else {
                        s.select(index, e.modifiers.shift, w, cx)
                    }
                }),
            )
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, w, cx| {
                if s.dragging && e.dragging() {
                    s.select(s.index(e.position), true, w, cx)
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, _| s.dragging = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, _, _, _| s.dragging = false),
            )
            .child(if self.hint == Key::Search {
                div()
                    .flex_shrink_0()
                    .pr(px(2.))
                    .child(text)
                    .into_any_element()
            } else {
                text.into_any_element()
            })
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, cx| {
                        w.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, entity.clone()),
                            cx,
                        );
                        if focus.is_focused(w)
                            && let Some(p) = layout.position_for_index(cursor)
                        {
                            w.paint_quad(fill(
                                Bounds::new(p, size(px(1.5), px(21.))),
                                rgb(theme.accent),
                            ));
                            if reveal {
                                if entity.read(cx).hint == Key::Search {
                                    let viewport = scroll.bounds();
                                    let dx = if cursor == 0 {
                                        -scroll.offset().x
                                    } else {
                                        (viewport.left() - p.x).max(px(0.))
                                            + (viewport.right() - p.x - px(2.)).min(px(0.))
                                    };
                                    if dx != px(0.) {
                                        scroll.set_offset(scroll.offset() + point(dx, px(0.)));
                                        w.refresh();
                                    }
                                } else {
                                    reveal_cursor(&scroll, p.y, w);
                                }
                            }
                        }
                        entity.update(cx, |s, _| s.layout = Some(layout));
                    },
                )
                .absolute()
                .inset_0(),
            )
    }
}
#[cfg(test)]
mod tests {
    use super::{byte, clicked_range, line_range, word_boundary};

    #[test]
    fn multi_click_selects_unicode_words_or_entire_lines() {
        let text = "中文 café 👩‍💻\n下一行";
        assert_eq!(&text[clicked_range(text, 8, 2)], "café");
        assert_eq!(&text[clicked_range(text, 3, 2)], "中文");
        assert_eq!(
            &text[clicked_range(text, text.find('💻').unwrap(), 2)],
            "👩‍💻"
        );
        assert_eq!(&text[clicked_range(text, 3, 3)], "中文 café 👩‍💻\n");
        assert_eq!(&text[clicked_range(text, text.len(), 3)], "下一行");
        assert_eq!(clicked_range("", 0, 2), 0..0);
    }

    #[test]
    fn line_navigation_includes_empty_and_final_lines() {
        let mixed = "ab\r\n\r\ncd\n";
        assert_eq!(line_range(mixed, 0), 0..2);
        assert_eq!(line_range(mixed, 4), 4..4);
        assert_eq!(byte(mixed, 3), 2);
        assert_eq!(&mixed[clicked_range(mixed, 1, 3)], "ab\r\n");
        let text = "中文\n\n🦀a\n";
        assert_eq!(line_range(text, 6), 0..6);
        assert_eq!(line_range(text, 7), 7..7);
        assert_eq!(line_range(text, 12), 8..13);
        assert_eq!(line_range(text, 14), 14..14);
    }

    #[test]
    fn word_navigation_skips_space_and_preserves_graphemes() {
        let text = "café  👩‍💻 测试";
        let emoji = text.find('👩').unwrap();
        let after = emoji + "👩‍💻".len();
        assert_eq!(word_boundary(text, 0, true), "café".len());
        assert_eq!(word_boundary(text, "café".len(), true), after);
        assert_eq!(word_boundary(text, after + 1, false), emoji);
        assert_eq!(word_boundary(text, emoji, false), 0);
        assert_eq!(word_boundary(text, text.len(), true), text.len());
        assert_eq!(word_boundary(text, 0, false), 0);
    }

    #[test]
    fn ime_offsets() {
        assert_eq!(byte("中🦀文", 3), 7);
        assert_eq!(byte("中🦀文", 2), 3);
        assert_eq!(byte("中文", 99), 6);
    }
}
