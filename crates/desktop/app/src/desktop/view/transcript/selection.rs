use super::*;
pub(super) fn selection_styles(
    styles: Styles,
    selected: std::ops::Range<usize>,
    t: Theme,
) -> Styles {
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

impl Reading {
    pub(super) fn contains(&self, index: BlockId, pos: Option<usize>) -> bool {
        self.selection.as_ref().is_some_and(|(part, a, b, _)| {
            *part == index && pos.is_some_and(|p| (*a.min(b)..=*a.max(b)).contains(&p))
        })
    }
    pub fn clear_selection(&mut self) {
        self.revision += 1;
        self.selection = None;
    }
    pub fn selected(&self, index: usize) -> Option<&str> {
        let ((row, _, _), a, b, s) = self.selection.as_ref()?;
        (*row == index && a != b).then(|| &s[*a.min(b)..*a.max(b)])
    }
    pub fn has_selection(&self) -> bool {
        self.selection.as_ref().is_some_and(|(_, a, b, _)| a != b)
    }
    pub fn copy(&self, cx: &mut App) {
        if let Some((_, a, b, s)) = &self.selection
            && a != b
        {
            cx.write_to_clipboard(ClipboardItem::new_string(
                s[*a.min(b)..*a.max(b)].to_owned(),
            ));
        }
    }
    pub(in crate::desktop::view) fn text(
        &self,
        index: BlockId,
        body: String,
        styles: Styles,
        presentation: (TranscriptContext, bool),
        block: Div,
        view: WeakEntity<crate::Desktop>,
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
        view: WeakEntity<crate::Desktop>,
    ) -> Div {
        let body = SharedString::from(body);
        let (style, tool) = presentation;
        let t = style.theme;
        if let Some((id, a, b, text)) = &self.selection
            && *id == index
            && a != b
            && body == *text
        {
            styles = selection_styles(styles, *a.min(b)..*a.max(b), t);
        }
        let styled = StyledText::new(body.clone()).with_highlights(styles);
        let layout = styled.layout().clone();
        let context_layout = layout.clone();
        let context_view = view.clone();
        let drag = layout.clone();
        let weak = view.clone();
        block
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
                if style.panel != crate::desktop::Panel::Chat {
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
                    app.show_menu(e.position, crate::desktop::menu::Subject::Message(index.0));
                    cx.stop_propagation();
                    cx.notify();
                });
            })
            .on_mouse_down(MouseButton::Left, move |e, w, cx| {
                let pos = body.floor_char_boundary(
                    layout.index_for_position(e.position).unwrap_or_else(|i| i),
                );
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
                    let reading = app.reading_mut();
                    reading.revision += 1;
                    reading.selection = Some((index, pos, pos, body.clone()));
                    cx.notify();
                });
            })
            .on_mouse_move(move |e, _, cx| {
                if !e.dragging() {
                    return;
                }
                let _ = view.update(cx, |app, cx| {
                    if style.current(app).is_none() {
                        return;
                    }
                    if app.chats[&style.chat].dock.selection != style.panel {
                        return;
                    }
                    let reading = app.reading_mut();
                    let Some((id, _, end, text)) = &mut reading.selection else {
                        return;
                    };
                    if *id != index {
                        return;
                    }
                    let next = text.floor_char_boundary(
                        drag.index_for_position(e.position).unwrap_or_else(|i| i),
                    );
                    if next != *end {
                        *end = next;
                        reading.revision += 1;
                        cx.notify();
                    }
                });
            })
            .child(styled)
    }
}
