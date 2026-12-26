use super::*;
use crate::ui::input::inline::{Inline, Item};

#[derive(Clone)]
pub(in crate::desktop) struct TextPreview {
    pub(in crate::desktop) text: Arc<str>,
    slices: Arc<[std::ops::Range<usize>]>,
    paste_at: Option<usize>,
    scroll: ListState,
}

impl TextPreview {
    pub(in crate::desktop::view) fn new(text: Arc<str>, paste_at: Option<usize>) -> Self {
        // Bound shaping for pasted logs, including a single very long line.
        let mut slices = Vec::new();
        let mut start = 0;
        while start < text.len() {
            let mut end = text.floor_char_boundary((start + 4096).min(text.len()));
            if end < text.len()
                && let Some(i) = text[start..end].rfind('\n')
            {
                end = start + i + 1;
            }
            slices.push(start..end);
            start = end;
        }
        let scroll = ListState::new(slices.len(), ListAlignment::Top, px(120.));
        Self {
            text,
            slices: slices.into(),
            paste_at,
            scroll,
        }
    }
    fn content(self) -> AnyElement {
        if self.slices.len() <= 1 {
            return div()
                .id("text-content")
                .overflow_y_scroll()
                .child(self.text.to_string())
                .into_any_element();
        }
        list(self.scroll, move |i, _, _| {
            let part = &self.text[self.slices[i].clone()];
            div()
                .child(part.strip_suffix('\n').unwrap_or(part).to_owned())
                .into_any_element()
        })
        .w_full()
        .h_full()
        .into_any_element()
    }
}

impl Desktop {
    pub(in crate::desktop::view) fn show_text_preview(
        &mut self,
        id: LocalSessionId,
        q: Arc<str>,
        paste_at: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if self.active == Some(id) || self.side_id() == Some(id) {
            self.text_preview = Some(TextPreview::new(q, paste_at));
            cx.notify();
        }
    }
    fn edit_paste(&mut self, at: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(preview) = self.text_preview.take() else {
            return;
        };
        cx.notify();
        let Some(c) = self.active_session_mut().filter(|c| c.showing_draft()) else {
            return;
        };
        let draft = &c.composer.draft;
        let field = draft.read(cx);
        // An async attachment may have shifted the draft while the preview was open.
        let Some(item) = field.items.iter().find(|i| i.at == at) else {
            return;
        };
        if field.composing()
            || !matches!(&item.item, Item::Paste { text, .. } if Arc::ptr_eq(text, &preview.text))
        {
            return;
        }
        let range = at..item.end();
        draft.update(cx, |f, cx| f.replace_bytes(range, &preview.text, w, cx));
        c.switch_panel(Panel::Session);
        c.composer.expanded = true;
        self.refocus = true;
    }

    fn open_inline_file(
        &mut self,
        id: LocalSessionId,
        path: &std::path::Path,
        relative: Option<&std::path::Path>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active != Some(id) && self.side_id() != Some(id) {
            return;
        }
        if let Some(p) = relative
            && !matches!(
                p.extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase()
                    .as_str(),
                "pdf"
                    | "zip"
                    | "gif"
                    | "webp"
                    | "png"
                    | "jpg"
                    | "jpeg"
                    | "docx"
                    | "xlsx"
                    | "pptx"
                    | "mp3"
                    | "mp4"
            )
        {
            self.select_tool(Some(Tool::Document(p.to_owned())), w, cx);
        } else {
            cx.open_with_system(path);
        }
    }

    fn text_chip(
        &self,
        item: Item,
        at: usize,
        i: usize,
        id: LocalSessionId,
        owner: WeakEntity<Self>,
    ) -> (&'static str, Stateful<Div>) {
        let t = self.theme;
        let quote = match &item {
            Item::Quote(q) => Some(q.clone()),
            _ => None,
        };
        let paste_at = matches!(item, Item::Paste { .. }).then_some(at);
        let (key, remove, icon, q) = match item {
            Item::Quote(q) => ("quote", "remove-quote", div().child("❝"), q.text),
            Item::Paste { text, lines } => (
                "paste",
                "remove-paste",
                bar().gap(px(2.)).child(Icon::Copy.draw(12.)).child(
                    self.t(if lines == 1 {
                        Key::PasteLine
                    } else {
                        Key::PasteLines
                    })
                    .replace("{n}", &lines.to_string()),
                ),
                text,
            ),
            _ => unreachable!(),
        };
        let label = q
            .trim_start()
            .chars()
            .take(60)
            .collect::<String>()
            .replace(['\n', '\r'], " ");
        let hint = q
            .chars()
            .take(480)
            .collect::<String>()
            .lines()
            .take(6)
            .collect::<Vec<_>>()
            .join("\n");
        let tile = bar()
            .id((key, i))
            .debug_selector(move || format!("{key}-{i}"))
            .gap_1()
            .cursor_pointer()
            .child(
                div()
                    .id("preview")
                    .flex_shrink_0()
                    .tooltip(ui::hint(t, hint))
                    .child(icon),
            )
            .child(div().min_w_0().flex_1().truncate().child(t.marquee(label)))
            .on_click(move |_, _, cx| {
                let _ = owner.update(cx, |s, cx| {
                    if (s.active == Some(id) || s.side_id() == Some(id))
                        && let Some(quote) = &quote
                        && s.reveal_quote(quote)
                    {
                        cx.notify();
                        return;
                    }
                    s.show_text_preview(
                        id,
                        q.clone(),
                        paste_at.filter(|_| s.active == Some(id)),
                        cx,
                    );
                });
            });
        (remove, tile)
    }

    pub(crate) fn inline_chip(
        &self,
        entry: Inline,
        i: usize,
        selected: bool,
        width: Pixels,
        field: Entity<Field>,
        owner: WeakEntity<Self>,
    ) -> Option<AnyElement> {
        let id = self
            .side_id()
            .filter(|id| self.sessions[id].composer.draft == field)
            .or(self.active)?;
        let t = self.theme;
        let at = entry.at;
        let end = entry.end();
        let (key, main) = match entry.item {
            Item::Image(image) => {
                let tile = images::image_thumbnail(
                    ("preview", i),
                    images::Thumbnail::Draft,
                    image,
                    size(px(16.), px(16.)),
                    self.lang,
                    id,
                    owner,
                )
                .debug_selector(move || format!("preview-image-{i}"))
                .flex()
                .items_center()
                .gap_1()
                .child(div().min_w_0().truncate().child(t.marquee(format!(
                    "{} {}",
                    self.t(Key::Image),
                    i + 1
                ))));
                ("remove-image", tile)
            }
            Item::File { path, bytes } => {
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let mut hint = oven_host::display_path(&path);
                if let Some(n) = bytes {
                    hint.push_str(&format!(" · {n} B"));
                }
                let relative = oven_host::project_relative(&path, &self.active_session()?.root)
                    .map(|p| p.to_path_buf());
                let tile = bar()
                    .id(("attachment-file", i))
                    .debug_selector(move || format!("attachment-file-{i}"))
                    .gap_1()
                    .cursor_pointer()
                    .child(
                        div()
                            .id("file-info")
                            .flex_shrink_0()
                            .tooltip(ui::hint(t, hint))
                            .child(Icon::Files.draw(13.)),
                    )
                    .child(div().min_w_0().flex_1().truncate().child(t.marquee(name)))
                    .on_click(move |_, w, cx| {
                        let _ = owner.update(cx, |s, cx| {
                            s.open_inline_file(id, &path, relative.as_deref(), w, cx)
                        });
                    });
                ("remove-file", tile)
            }
            Item::Quote(_) | Item::Paste { .. } => self.text_chip(entry.item, at, i, id, owner),
        };
        let remove = t
            .icon_button(
                (key, i),
                self.t(Key::RemoveAttachment),
                Icon::Close.draw(11.),
            )
            .debug_selector(move || format!("{key}-{i}"))
            .size(px(16.))
            .flex_shrink_0()
            .on_click(move |_, w, cx| {
                field.update(cx, |f, cx| {
                    if !f.composing() && f.items.iter().any(|a| a.at == at) {
                        f.replace_bytes(at..end, "", w, cx);
                    }
                });
                cx.stop_propagation();
            });
        Some(
            bar()
                .id(("inline", at))
                .occlude()
                .rounded_md()
                .bg(rgb(if selected { t.highlight } else { t.selected }))
                .w(width)
                .h(px(20.))
                .overflow_hidden()
                .gap(px(4.))
                .pl_1()
                .pr(px(2.))
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(rgb(t.ink))
                .child(main.flex_1().min_w_0().overflow_hidden())
                .child(remove.occlude())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .into_any_element(),
        )
    }

    pub(in crate::desktop) fn text_overlay(
        &self,
        preview: TextPreview,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = self.theme;
        let text = preview.text.clone();
        let close = cx.listener(|s: &mut Desktop, _: &ClickEvent, _, cx| {
            s.text_preview = None;
            cx.notify();
        });
        let actions = bar()
            .justify_end()
            .when_some(preview.paste_at, |bar, at| {
                bar.child(
                    t.button("edit-paste", self.t(Key::EditPaste), false)
                        .debug_selector(|| "edit-paste".into())
                        .on_click(cx.listener(move |s, _, w, cx| s.edit_paste(at, w, cx))),
                )
            })
            .child(
                t.icon_button("copy-preview", self.t(Key::Copy), Icon::Copy.draw(15.))
                    .debug_selector(|| "copy-preview".into())
                    .on_click(cx.listener(move |s, _, _, cx| s.copy_text(text.to_string(), cx))),
            )
            .child(
                t.icon_button("close-preview", self.t(Key::Dismiss), Icon::Close.draw(15.))
                    .on_click(close),
            );
        ui::backdrop(0x00000066)
            .id("text-preview")
            .debug_selector(|| "text-preview".into())
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|s, _, _, cx| {
                s.text_preview = None;
                cx.notify();
            }))
            .child(
                column()
                    .id("preview-body")
                    .debug_selector(|| "preview-body".into())
                    .shadow_lg()
                    .occlude()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .max_w(px(640.))
                    .w(relative(0.8))
                    .max_h(relative(0.7))
                    .when(preview.slices.len() > 1, |body| body.h(relative(0.7)))
                    .bg(rgb(t.page))
                    .rounded_lg()
                    .p_4()
                    .gap_2()
                    .child(actions)
                    .child(preview.content()),
            )
    }
}
