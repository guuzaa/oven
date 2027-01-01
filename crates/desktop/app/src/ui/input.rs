#[cfg(test)]
mod gpui_tests;
mod history;
pub(crate) mod inline;
mod layout;
mod markdown;
mod paste;
use super::{Scrollable, Theme, syntax::FileSyntax};
use crate::i18n::{Key, Locale};
use gpui::{prelude::*, *};
use icu_segmenter::WordSegmenter;
use oven_app::images::ClipboardImages;
use std::{ops::Range, path::Path};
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
    pub(crate) items: Vec<inline::Inline>,
    imports: std::collections::VecDeque<inline::Pending>,
    owner: Option<WeakEntity<crate::Desktop>>,
    expanded: std::cell::Cell<bool>,
    fill_height: std::cell::Cell<bool>,
    placeholder: std::cell::Cell<Option<Key>>,
    draft_layout: std::cell::Cell<Option<DraftLayout>>,
    menu: Option<Point<Pixels>>,
    pub focus: FocusHandle,
    pub text: String,
    hint: Key,
    secret: bool,
    crlf: bool,
    file_syntax: Option<FileSyntax>,
    anchor: usize,
    cursor: usize,
    preferred_x: Option<Pixels>,
    marked: Option<Range<usize>>,
    layout: Option<layout::InputLayout>,
    markdown: oven_editor::Mapping,
    source_mode: bool,
    heading_menu: Option<usize>,
    drag_start: Option<(Point<Pixels>, Option<usize>)>,
    scroll: ScrollHandle,
    reveal: std::cell::Cell<bool>,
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
        placeholder: Option<Key>,
        session_width: Option<Pixels>,
        expanded: bool,
        progress: f32,
        w: &Window,
        cx: &App,
    ) -> AnyElement {
        let state = field.read(cx);
        if state.placeholder.replace(placeholder) != placeholder {
            state.draft_layout.take();
        }
        // Editing switches immediately, but the field keeps filling the card
        // until the closing animation has finished.
        state.expanded.set(expanded);
        let fill = progress > 0.;
        if state.fill_height.replace(fill) != fill {
            state.reveal.set(true);
        }
        let Some(width) = session_width.filter(|_| !w.is_a11y_active()) else {
            // Cached paint doesn't replay the input's accessibility node.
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
            && !state.reveal.get()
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

    pub(crate) fn compact_height(&self) -> Pixels {
        self.layout
            .as_ref()
            .map_or(px(24.), |layout| layout.height().clamp(px(24.), px(112.)))
    }

    fn placeholder(&self) -> Key {
        self.placeholder.get().unwrap_or(self.hint)
    }

    pub(crate) fn set_hint(&mut self, hint: Key, cx: &mut Context<Self>) {
        self.hint = hint;
        cx.notify();
    }

    fn enter_inserts_newline(&self) -> bool {
        matches!(
            self.hint,
            Key::FileContents
                | Key::SchedulePrompt
                | Key::NoteBody
                | Key::SkillBody
                | Key::McpArgsExample
                | Key::McpToml
        )
    }

    fn single_line(&self) -> bool {
        !self.enter_inserts_newline()
            && !matches!(self.hint, Key::Draft | Key::AnswerHint | Key::SubagentHint)
    }

    fn flatten_lines(&self, text: &str) -> Option<String> {
        (self.single_line() && text.contains(['\r', '\n']))
            .then(|| text.replace("\r\n", " ").replace(['\r', '\n'], " "))
    }

    pub fn bounds(&self) -> Bounds<Pixels> {
        self.scroll.bounds()
    }

    pub fn draft(cx: &mut Context<crate::Desktop>) -> Entity<Self> {
        let field = Self::new(Key::Draft, false, cx);
        let owner = cx.weak_entity();
        field.update(cx, |f, _| f.owner = Some(owner));
        field
    }
    pub fn new(hint: Key, secret: bool, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| Self {
            expanded: Default::default(),
            fill_height: Default::default(),
            placeholder: Default::default(),
            items: vec![],
            owner: None,
            imports: Default::default(),
            draft_layout: Default::default(),
            menu: None,
            focus: cx.focus_handle(),
            text: String::new(),
            hint,
            secret,
            crlf: false,
            file_syntax: None,
            anchor: 0,
            cursor: 0,
            preferred_x: None,
            marked: None,
            layout: None,
            markdown: Default::default(),
            source_mode: false,
            heading_menu: None,
            drag_start: None,
            scroll: ScrollHandle::new(),
            reveal: Default::default(),
            history: Default::default(),
        })
    }
    pub fn edited(&self) -> bool {
        self.composing() || self.history.can_restore(false)
    }

    pub fn composing(&self) -> bool {
        self.marked.is_some()
    }
    // Windows IMEs can end a cancelled composition through either text callback.
    // Restore the selection without treating the discarded candidate as an edit.
    fn cancel_marked(
        &mut self,
        range: &Range<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.marked.as_ref() != Some(range) {
            return false;
        }
        let Some((text, anchor, cursor, items)) = self.history.cancel_composition() else {
            return false;
        };
        self.rebase(
            range.clone(),
            text.len().saturating_sub(self.text.len() - range.len()),
        );
        self.text = text;
        self.anchor = anchor;
        self.cursor = cursor;
        self.items = items;
        self.marked = None;
        self.changed(w, cx);
        true
    }
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.set(String::new(), cx);
    }

    pub fn set(&mut self, text: String, cx: &mut Context<Self>) {
        self.menu = None;
        self.drag_start = None;
        self.history = Default::default();
        self.imports.clear();
        self.items.clear();
        self.layout = None;
        self.file_syntax = None;
        self.markdown = Default::default();
        self.source_mode = false;
        self.heading_menu = None;
        self.preferred_x = None;
        self.text = self.flatten_lines(&text).unwrap_or(text);
        self.cursor = self.text.len();
        self.anchor = self.cursor;
        self.marked = None;
        self.reveal.set(true);
        cx.notify();
    }
    pub fn set_file(&mut self, path: &Path, text: String, cx: &mut Context<Self>) {
        self.crlf = text
            .split_once('\n')
            .is_some_and(|(line, _)| line.ends_with('\r'));
        self.set(text, cx);
        self.file_syntax = FileSyntax::for_path(path);
        self.cursor = 0;
        self.anchor = 0;
    }
    pub(crate) fn reveal_line(&mut self, line: usize, cx: &mut Context<Self>) {
        self.cursor = self
            .text
            .split_inclusive('\n')
            .take(line.saturating_sub(1))
            .map(str::len)
            .sum();
        self.anchor = self.cursor;
        self.preferred_x = None;
        self.reveal.set(true);
        cx.notify();
    }
    pub(crate) fn snapshot_for_save(&mut self) -> String {
        self.history.boundary();
        self.text.clone()
    }
    pub(crate) fn caret_bounds(&self) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let index = self.visual(self.cursor);
        let origin = layout.position_for_index(index)?;
        Some(Bounds::new(
            origin,
            size(px(1.5), layout.line_height(index)),
        ))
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
        if self.owner.is_some()
            && !self.expanded.get()
            && !self.composing()
            && let Some(item) = inline::Item::long_paste(&text)
        {
            self.insert_item(item, cx);
            w.notify_text_input_changed(&self.focus);
            return;
        }
        self.replace(self.selection(), &text, false, w, cx)
    }

    pub(crate) fn selection(&self) -> Range<usize> {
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
            self.markdown.visible(i)
        }
    }
    pub(crate) fn index(&self, p: Point<Pixels>) -> usize {
        let Some(layout) = &self.layout else { return 0 };
        let i = layout.index_for_position(p);
        if self.secret {
            self.text
                .char_indices()
                .nth(i / '•'.len_utf8())
                .map_or(self.text.len(), |(n, _)| n)
        } else {
            let start = caret_boundary(
                &self.text,
                self.text
                    .floor_char_boundary(self.markdown.source(i).min(self.text.len())),
            );
            // GPUI hit testing returns the glyph's leading edge. Use the nearest
            // caret for clicks and drags, without crossing wraps or folded markup.
            let Some(cluster) = self.text[start..].graphemes(true).next() else {
                return start;
            };
            let end = start + cluster.len();
            if self.visual(start) == i
                && self.visual(end) == i + cluster.len()
                && let Some(left) = layout.position_for_index(i)
                && let Some(right) = layout.position_for_index(i + cluster.len())
                && left.y == right.y
                && right.x > left.x
                && p.x - left.x > right.x - p.x
            {
                return end;
            }
            start
        }
    }
    fn select(&mut self, i: usize, extend: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.history.boundary();
        self.preferred_x = None;
        self.cursor = i;
        if !extend {
            self.anchor = i
        }
        self.reveal.set(true);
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
        let converted = self.flatten_lines(text).or_else(|| {
            (self.crlf && text.contains('\n'))
                .then(|| text.replace("\r\n", "\n").replace('\n', "\r\n"))
        });
        self.replace_exact(range, converted.as_deref().unwrap_or(text), typing, w, cx);
    }

    pub(crate) fn replace_file_contents(
        &mut self,
        text: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_exact(0..self.text.len(), text, false, w, cx);
    }

    fn replace_exact(
        &mut self,
        range: Range<usize>,
        text: &str,
        typing: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let composing = self.marked.take().is_some();
        let range = if text.is_empty() && !composing && !range.is_empty() && self.hint == Key::Draft
        {
            self.markdown.deletion(range)
        } else {
            range
        };
        if !self.secret
            && !composing
            && (self.text[range.clone()] != *text
                || self.items.iter().any(|x| range.contains(&x.at)))
        {
            self.history.record(
                &self.text,
                self.anchor,
                self.cursor,
                typing && range.is_empty() && self.cursor == range.start,
                &self.items,
            );
        }
        self.cursor = range.start + text.len();
        self.anchor = self.cursor;
        self.rebase(range.clone(), text.len());
        self.text.replace_range(range, text);
        if composing {
            self.history.finish_composition(&self.text, &self.items);
        }
        self.changed(w, cx);
    }

    // A Div stops receiving moves outside its hitbox. Track an active
    // selection at window level until the button is released.
    fn track_drag(field: &Entity<Self>, w: &mut Window, cx: &App) {
        if field.read(cx).drag_start.is_none() {
            return;
        }
        let field = field.clone();
        w.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
            if phase == DispatchPhase::Capture
                && e.dragging()
                && field.read(cx).drag_start.is_some()
            {
                field.update(cx, |s, cx| s.drag_to(e.position, w, cx));
            }
        });
    }

    fn drag_to(&mut self, position: Point<Pixels>, w: &mut Window, cx: &mut Context<Self>) {
        let index = self.index(position);
        if index != self.cursor {
            self.select(index, true, w, cx);
        }
    }

    fn end_drag(&mut self, event: &MouseUpEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some((start, task)) = self.drag_start.take() else {
            return;
        };
        if start != event.position {
            self.drag_to(event.position, w, cx);
        } else if event.click_count == 1
            && event.modifiers == Modifiers::default()
            && self.caret().is_some()
            && let Some(at) = task
            && self.markdown.task_at(self.visual(self.cursor)) == Some(at)
        {
            self.toggle_task(at, w, cx);
        }
        cx.notify();
    }

    fn changed(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(syntax) = &mut self.file_syntax {
            syntax.invalidate();
        }
        // A second input event can arrive before the next layout. Never use
        // the previous document's delimiter offsets for a new edit.
        self.markdown = Default::default();
        self.heading_menu = None;
        self.apply_imports(cx);
        self.preferred_x = None;
        self.reveal.set(true);
        w.notify_text_input_changed(&self.focus);
        cx.notify()
    }

    // Cross invisible punctuation before looking for the next visible
    // grapheme. Deleting that grapheme leaves its surrounding style intact.
    fn adjacent(&self, forward: bool, word: bool) -> (usize, usize) {
        let boundary = self.markdown.boundary(self.cursor);
        let at = if forward {
            boundary.end
        } else {
            boundary.start
        };
        let at = self.text.floor_char_boundary(at.min(self.text.len()));
        if let Some(marker) = self.markdown.marker(at, forward) {
            return (marker.start, marker.end);
        }
        let to = if word {
            word_boundary(&self.text, at, forward)
        } else if forward {
            at + self.text[at..].graphemes(true).next().map_or(0, str::len)
        } else {
            self.text[..at]
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(i, _)| i)
        };
        (at.min(to), at.max(to))
    }

    fn delete_adjacent(
        &mut self,
        forward: bool,
        word: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut r = self.selection();
        if r.is_empty() {
            if !forward && !word && self.rich_draft() {
                let at = self.markdown.boundary(self.cursor).start;
                if let Some(edit) = oven_editor::backspace(&self.text, at) {
                    self.replace(edit.range, &edit.insert, false, w, cx);
                    return;
                }
            }
            let (start, end) = self.adjacent(forward, word);
            r = start..end;
            // Removing the separator at the start of the body exits the list.
            if !forward
                && matches!(&self.text[r.clone()], " " | "\t")
                && let Some(marker) = self.markdown.prefix(start, false)
            {
                r.start = marker.start;
            } else if forward
                && self.markdown.prefix(start, true).is_some()
                && self.text[end..].starts_with([' ', '\t'])
            {
                r.end += 1;
            }
        }
        if !r.is_empty() {
            self.replace(r, "", false, w, cx);
        }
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
        let item = self.copy_fragment(sel, cx);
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
                if self.owner.is_some() && self.paste_fragment(&item, w, cx) {
                    return;
                }
                if self.hint == Key::Draft
                    && let Some(images) = paste::take(&mut item, self.owner.is_some(), cx)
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
            let label = cx.global::<Locale>().get(key);
            menu = menu.child(
                t.menu_item(id, false, false)
                    .aria_label(label)
                    .child(label)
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
        if self.history.restore(
            redo,
            &mut self.text,
            &mut self.anchor,
            &mut self.cursor,
            &mut self.items,
        ) {
            self.imports.clear();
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
        if self.heading_key(&e.keystroke, w, cx) {
            cx.stop_propagation();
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
        if self.draft_key(k, w, cx) {
            cx.stop_propagation();
            return;
        }
        let edit = cmd && !k.modifiers.alt && !(k.modifiers.platform && k.modifiers.control);
        match (cmd, k.key.as_str()) {
            (true, "z" | "y") if edit && (k.key == "z" || !shift && !cfg!(target_os = "macos")) => {
                self.restore(shift || k.key == "y", w, cx)
            }
            (true, "a") if edit && !shift => self.select_all(w, cx),
            (true, "v") if edit && !shift => self.clipboard(Key::Paste, w, cx),
            (true, "c" | "x") if edit && !shift && !sel.is_empty() && !self.secret => {
                self.clipboard(if k.key == "x" { Key::Cut } else { Key::Copy }, w, cx)
            }
            (_, "left" | "right") if word => {
                let (start, end) = self.adjacent(k.key == "right", true);
                self.select(if k.key == "right" { end } else { start }, shift, w, cx)
            }
            (_, "backspace" | "delete") if word => {
                self.delete_adjacent(k.key == "delete", true, w, cx)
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
                if !self.single_line()
                    && (!matches!(self.hint, Key::AnswerHint | Key::SubagentHint)
                        || !self.text.is_empty()) =>
            {
                if let Some(layout) = &self.layout
                    && let Some(mut point) = layout.position_for_index(self.visual(self.cursor))
                {
                    // Hit-test the adjacent visual line, including soft wraps.
                    let left = self.bounds().left();
                    let column = self.preferred_x.unwrap_or(point.x - left);
                    point.x = left + column;
                    point.y += if k.key == "up" {
                        -px(1.)
                    } else {
                        layout.line_height(self.visual(self.cursor)) + px(1.)
                    };
                    self.select(self.index(point), shift, w, cx);
                    self.preferred_x = Some(column);
                }
            }
            (false, "left") => self.select(
                if !shift && !sel.is_empty() {
                    sel.start
                } else {
                    self.adjacent(false, false).0
                },
                shift,
                w,
                cx,
            ),
            (false, "right") => self.select(
                if !shift && !sel.is_empty() {
                    sel.end
                } else {
                    self.adjacent(true, false).1
                },
                shift,
                w,
                cx,
            ),
            (false, "backspace" | "delete") => {
                self.delete_adjacent(k.key == "delete", false, w, cx)
            }
            (false, "enter")
                if self.enter_inserts_newline() || shift && self.hint == Key::AnswerHint =>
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
        self.history.finish_composition(&self.text, &self.items);
        self.apply_imports(cx);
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
        if s.is_empty() && self.cancel_marked(&range, w, cx) {
            return;
        }
        if s == " "
            && range.is_empty()
            && self.rich_draft()
            && let Some(edit) = oven_editor::space_shortcut(&self.text, range.start)
        {
            self.replace(edit.range, &edit.insert, false, w, cx);
            return;
        }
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
        if s.is_empty() && (self.marked.is_none() || self.cancel_marked(&range, w, cx)) {
            return;
        }
        if !self.secret {
            self.history
                .begin_composition(&self.text, self.anchor, self.cursor, &self.items);
        }
        let flattened = self.flatten_lines(s);
        let s = flattened.as_deref().unwrap_or(s);
        let start = range.start;
        self.rebase(range.clone(), s.len());
        self.text.replace_range(range, s);
        self.cursor = start + s.len();
        self.anchor = self.cursor;
        self.marked = (!s.is_empty()).then_some(start..self.cursor);
        if let Some(sel) = sel {
            self.anchor = start + byte(s, sel.start);
            self.cursor = start + byte(s, sel.end)
        }
        if self.marked.is_none() {
            self.history.finish_composition(&self.text, &self.items);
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
            size(
                (end.x - p.x).max(px(1.)),
                l.line_height(self.visual(r.start)),
            ),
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

impl Field {
    fn reveal_cursor(&self, p: Point<Pixels>, cursor: usize, height: Pixels, w: &mut Window) {
        let scroll = &self.scroll;
        let viewport = scroll.bounds();
        let delta = if self.single_line() {
            let dx = if cursor == 0 {
                -scroll.offset().x
            } else {
                (viewport.left() - p.x).max(px(0.)) + (viewport.right() - p.x - px(2.)).min(px(0.))
            };
            point(dx, px(0.))
        } else {
            let dy =
                (viewport.top() - p.y).max(px(0.)) + (viewport.bottom() - p.y - height).min(px(0.));
            point(px(0.), dy)
        };
        if delta != Point::default() {
            scroll.set_offset(scroll.offset() + delta);
            w.refresh()
        }
    }
}

impl Render for Field {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = crate::ui::current_theme(_w, cx);
        let focus = self.focus.clone();
        let entity = cx.entity();
        let empty = self.text.is_empty();
        let (text, layout) = self.styled_input(theme, *cx.global::<Locale>());
        let cursor = self.visual(self.cursor);
        let reveal = self.reveal.take();
        let field = div().id("field");
        let field = self.edit_actions(field, cx);
        let field = self.format_actions(field, cx);
        let field = field
            .role(if self.secret {
                Role::PasswordInput
            } else {
                Role::TextInput
            })
            .aria_label(cx.global::<Locale>().get(self.placeholder()))
            .relative()
            .w_full()
            .min_h(px(match self.hint {
                Key::McpToml | Key::SkillBody => 112.,
                _ => 24.,
            }))
            .when(self.hint == Key::FileContents, |b| {
                b.flex_1()
                    .font_family(if cfg!(windows) { "Consolas" } else { "Menlo" })
            })
            .when(self.hint == Key::Draft, |b| b.px_4())
            .when(self.fill_height.get(), |b| b.h_full())
            .when(
                !self.fill_height.get() && self.hint != Key::FileContents,
                |b| b.max_h(px(112.)),
            )
            .when(self.single_line(), |b| {
                b.flex()
                    .whitespace_nowrap()
                    .h(px(24.))
                    .overflow_x_scroll()
                    .overflow_y_hidden()
                    .track_scroll(&self.scroll)
            })
            .line_height(px(22.))
            .text_size(px(14.))
            .cursor_text()
            .track_focus(&focus)
            .when(empty, |d| d.text_color(rgb(theme.muted)))
            .on_key_down(cx.listener(Self::key))
            .children(self.menu(theme, cx))
            .children(self.format_popup(theme, _w, cx))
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
                    s.drag_start = Some((e.position, s.task_at(e.position)));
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
            .on_mouse_up(MouseButton::Left, cx.listener(Self::end_drag))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::end_drag))
            .child(if self.single_line() {
                div()
                    .flex_shrink_0()
                    .pr(px(2.))
                    .child(text)
                    .into_any_element()
            } else {
                text
            })
            .children(self.inline_overlay(&layout, cx))
            .child(
                canvas(
                    move |_, _, cx| {
                        // Later siblings position suggestions from this frame's text layout.
                        entity.update(cx, |s, _| s.layout = Some(layout));
                        entity
                    },
                    move |bounds, entity, w, cx| {
                        Self::track_drag(&entity, w, cx);
                        w.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, entity.clone()),
                            cx,
                        );
                        if focus.is_focused(w)
                            && let Some(mut caret) = entity.read(cx).caret_bounds()
                        {
                            let height = caret.size.height;
                            caret.size.height -= px(1.);
                            w.paint_quad(fill(caret, rgb(theme.accent)));
                            if reveal {
                                entity
                                    .read(cx)
                                    .reveal_cursor(caret.origin, cursor, height, w);
                            }
                        }
                    },
                )
                .absolute()
                .inset_0(),
            );
        if !self.single_line() {
            field.scrollable_with(&self.scroll).into_any_element()
        } else if empty {
            field.into_any_element()
        } else {
            super::horizontal_scrollbar(field, &self.scroll).into_any_element()
        }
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
