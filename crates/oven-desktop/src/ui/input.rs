use super::Theme;
use crate::i18n::{Key, Locale};
use gpui::{prelude::*, *};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

pub struct Field {
    pub focus: FocusHandle,
    pub text: String,
    hint: Key,
    secret: bool,
    anchor: usize,
    cursor: usize,
    marked: Option<Range<usize>>,
    layout: Option<TextLayout>,
    dragging: bool,
    scroll: ScrollHandle,
    reveal: bool,
}

fn byte(s: &str, units: usize) -> usize {
    let mut count = 0;
    for (i, c) in s.char_indices() {
        count += c.len_utf16();
        if count > units {
            return i;
        }
    }
    s.len()
}

fn line_range(text: &str, caret: usize) -> Range<usize> {
    let start = text[..caret].rfind('\n').map_or(0, |i| i + 1);
    let end = text[caret..].find('\n').map_or(text.len(), |i| caret + i);
    start..end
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
    pub fn bounds(&self) -> Bounds<Pixels> {
        self.scroll.bounds()
    }

    pub fn new(hint: Key, secret: bool, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| Self {
            focus: cx.focus_handle(),
            text: String::new(),
            hint,
            secret,
            anchor: 0,
            cursor: 0,
            marked: None,
            layout: None,
            dragging: false,
            scroll: ScrollHandle::new(),
            reveal: false,
        })
    }
    pub fn composing(&self) -> bool {
        self.marked.is_some()
    }
    pub fn set(&mut self, text: String, cx: &mut Context<Self>) {
        self.text = text;
        self.cursor = self.text.len();
        self.anchor = self.cursor;
        self.marked = None;
        self.reveal = true;
        cx.notify();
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
    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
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
            self.text.floor_char_boundary(i)
        }
    }
    fn select(&mut self, i: usize, extend: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.cursor = i;
        if !extend {
            self.anchor = i
        }
        self.reveal = true;
        w.notify_text_selection_changed(&self.focus);
        cx.notify()
    }
    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.composing() {
            return;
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
            (true, "a") => {
                self.anchor = 0;
                self.select(self.text.len(), true, w, cx)
            }
            (true, "v") => {
                if let Some(text) = cx.read_from_clipboard().and_then(|v| v.text()) {
                    self.replace_text_in_range(None, &text.replace("\r\n", "\n"), w, cx)
                }
            }
            (true, "c" | "x") if !sel.is_empty() && !self.secret => {
                cx.write_to_clipboard(ClipboardItem::new_string(self.text[sel].to_owned()));
                if k.key == "x" {
                    self.replace_text_in_range(None, "", w, cx)
                }
            }
            (_, "left" | "right") if word => self.select(
                word_boundary(&self.text, self.cursor, k.key == "right"),
                shift,
                w,
                cx,
            ),
            (_, "backspace" | "delete") if word => {
                if sel.is_empty() {
                    self.anchor = word_boundary(&self.text, self.cursor, k.key == "delete");
                }
                self.replace_text_in_range(None, "", w, cx)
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
                if self.hint == Key::Draft
                    || (self.hint == Key::AnswerHint && !self.text.is_empty()) =>
            {
                if let Some(layout) = &self.layout
                    && let Some(mut point) = layout.position_for_index(self.visual(self.cursor))
                {
                    // Hit-test the adjacent visual line, including soft wraps.
                    point.y += layout.line_height() * if k.key == "up" { -0.5 } else { 1.5 };
                    self.select(self.index(point), shift, w, cx)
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
                if sel.is_empty() {
                    self.anchor = if k.key == "backspace" { prev() } else { next() }
                }
                self.replace_text_in_range(None, "", w, cx)
            }
            (false, "enter") if shift && matches!(self.hint, Key::Draft | Key::AnswerHint) => {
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
        let r = r
            .map(|r| self.bytes(r))
            .or(self.marked.take())
            .unwrap_or_else(|| self.selection());
        self.cursor = r.start + s.len();
        self.anchor = self.cursor;
        self.text.replace_range(r, s);
        self.reveal = true;
        w.notify_text_input_changed(&self.focus);
        cx.notify()
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        sel: Option<Range<usize>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text_in_range(r, s, w, cx);
        let start = self.cursor - s.len();
        self.marked = (!s.is_empty()).then_some(start..self.cursor);
        if let Some(sel) = sel {
            self.anchor = start + byte(s, sel.start);
            self.cursor = start + byte(s, sel.end)
        }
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
impl Render for Field {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::new(_w.appearance());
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
        div()
            .id("field")
            .role(if self.secret {
                Role::PasswordInput
            } else {
                Role::TextInput
            })
            .aria_label(cx.global::<Locale>().get(self.hint))
            .relative()
            .w_full()
            .min_h(px(24.))
            .max_h(px(112.))
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .line_height(px(22.))
            .text_size(px(14.))
            .cursor_text()
            .track_focus(&focus)
            .when(empty, |d| d.text_color(rgb(theme.muted)))
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e: &MouseDownEvent, w, cx| {
                    s.focus.focus(w, cx);
                    s.dragging = true;
                    s.select(s.index(e.position), e.modifiers.shift, w, cx)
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
            .child(text)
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
                                let viewport = scroll.bounds();
                                let dy = (viewport.top() - p.y).max(px(0.))
                                    + (viewport.bottom() - p.y - px(22.)).min(px(0.));
                                if dy != px(0.) {
                                    scroll.set_offset(scroll.offset() + point(px(0.), dy));
                                    w.refresh()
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
    use super::{byte, line_range, word_boundary};

    #[test]
    fn line_navigation_includes_empty_and_final_lines() {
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
