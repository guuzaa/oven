use super::*;
use crate::ui::input::inline::{Inline, Item};

enum FileTarget {
    Editor(std::path::PathBuf),
    Preview(String),
    System,
}

fn file_target(root: &std::path::Path, source: &std::path::Path) -> anyhow::Result<FileTarget> {
    use crate::i18n::error::Localized;
    let relative = oven_host::project_relative(source, root).map(std::path::Path::to_owned);
    let resolved = if let Some(rel) = &relative {
        crate::desktop::workbench::resolve(root, rel)?
    } else {
        anyhow::ensure!(source.is_absolute(), Localized(Key::WorkspacePathOnly));
        source.to_path_buf()
    };
    let meta = resolved.symlink_metadata()?;
    anyhow::ensure!(meta.is_file(), Localized(Key::RegularFileOnly));
    if system_document(&resolved) {
        return Ok(FileTarget::System);
    }
    let text = crate::runtime::files::read(&resolved)?;
    Ok(match relative {
        Some(p) => FileTarget::Editor(p),
        None => FileTarget::Preview(text),
    })
}

fn system_document(path: &std::path::Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str(),
        "pdf"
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
            | "zip"
    )
}

#[derive(Clone)]
pub(in crate::desktop) struct TextPreview {
    pub(in crate::desktop) text: Arc<str>,
    slices: Arc<[std::ops::Range<usize>]>,
    paste_at: Option<usize>,
    file: Option<(Arc<std::path::PathBuf>, Option<Caption>)>,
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
            file: None,
            scroll,
        }
    }
    fn content(self) -> AnyElement {
        if self.slices.len() <= 1 {
            return div()
                .id("text-content")
                .scrollable()
                .child(self.text.to_string())
                .into_any_element();
        }
        let list = list(self.scroll.clone(), move |i, _, _| {
            let part = &self.text[self.slices[i].clone()];
            div()
                .child(part.strip_suffix('\n').unwrap_or(part).to_owned())
                .into_any_element()
        })
        .w_full()
        .h_full();
        ui::list_with_scrollbar("text-preview", list, self.scroll).into_any_element()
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
        let Some(c) = self
            .active_session_mut()
            .filter(|c| c.child.is_none() && c.pending().is_none())
        else {
            return;
        };
        let draft = c.composer.input();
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

    pub(in crate::desktop::view) fn open_inline_file(
        &mut self,
        id: LocalSessionId,
        path: &std::path::Path,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active != Some(id) && self.side_id() != Some(id) {
            return;
        }
        let root = self.sessions[&id].root.clone();
        let path = Arc::new(root.join(path));
        let mut pending = TextPreview::new(Arc::from(""), None);
        pending.file = Some((path.clone(), Some(Key::FileLoading.into())));
        self.text_preview = Some(pending);
        cx.notify();
        let source = path.clone();
        let restricted = self.sessions[&id]
            .frame
            .levels
            .permissions
            .settings
            .guard_context();
        let job = cx.background_spawn(async move {
            if restricted {
                let relative = oven_host::project_relative(&source, &root)
                    .ok_or(crate::i18n::error::Localized(Key::WorkspacePathOnly))?;
                let file = oven_host::GuardedRoot::new(&root)?.open(relative)?;
                if system_document(&source) {
                    return Ok(FileTarget::System);
                }
                crate::runtime::files::read_handle(file)?;
                return Ok(FileTarget::Editor(relative.to_owned()));
            }
            file_target(&root, &source)
        });
        cx.spawn_in(w, async move |view, cx| {
            let result = job.await;
            let _ = view.update_in(cx, |s, w, cx| {
                if (s.active != Some(id) && s.side_id() != Some(id))
                    || !s
                        .text_preview
                        .as_ref()
                        .and_then(|p| p.file.as_ref())
                        .is_some_and(|(current, _)| Arc::ptr_eq(current, &path))
                {
                    return;
                }
                s.finish_inline_file(id, path, result, w, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn finish_inline_file(
        &mut self,
        id: LocalSessionId,
        path: Arc<std::path::PathBuf>,
        result: anyhow::Result<FileTarget>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(FileTarget::Editor(relative)) => {
                self.text_preview = None;
                if self.side_id() == Some(id) {
                    self.activate(id, cx);
                }
                let already_open = self.sessions[&id].dock.docs.contains_key(&relative);
                self.select_tool(Some(Tool::Document(relative.clone())), w, cx);
                if already_open {
                    self.read_document(relative, w, cx);
                }
            }
            Ok(FileTarget::System) => {
                self.text_preview = None;
                cx.open_with_system(&path);
            }
            Ok(FileTarget::Preview(content)) => {
                let mut preview = TextPreview::new(content.into(), None);
                preview.file = Some((path, None));
                self.text_preview = Some(preview);
            }
            Err(error) => {
                let message = crate::i18n::error::describe(Key::FileOpenFailed, error);
                self.text_preview.as_mut().unwrap().file = Some((path, Some(message)));
            }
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
                    images::Gallery::Draft(i),
                    image,
                    size(px(16.), px(16.)),
                    self.lang,
                    id,
                    owner,
                )
                .debug_selector(move || format!("preview-image-{i}"));
                ("remove-image", images::image_label(tile, t, self.lang, i))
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
                let tile = bar()
                    .id(("attachment-file", i))
                    .debug_selector(move || format!("attachment-file-{i}"))
                    .gap_1()
                    .cursor_pointer()
                    .tooltip(ui::hint(t, hint))
                    .child(Icon::Files.draw(13.))
                    .child(div().min_w_0().flex_1().truncate().child(t.marquee(name)))
                    .on_click(move |_, w, cx| {
                        let _ = owner.update(cx, |s, cx| s.open_inline_file(id, &path, w, cx));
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
            .when_some(preview.file.clone(), |bar, (path, status)| {
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let reveal = path.clone();
                let retry = self
                    .reading_id()
                    .filter(|_| status.is_some() && status != Some(Key::FileLoading.into()));
                bar.child(Icon::Files.draw(16.))
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .when(status.is_none(), |bar| {
                        bar.child(
                            t.button("reveal-attachment", self.t(Key::Reveal), false)
                                .on_click(move |_, _, cx| cx.reveal_path(&reveal)),
                        )
                    })
                    .when_some(retry, |bar, id| {
                        bar.child(
                            t.button("retry-attachment", self.t(Key::Retry), false)
                                .debug_selector(|| "retry-attachment".into())
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    s.open_inline_file(id, &path, w, cx)
                                })),
                        )
                    })
            })
            .when_some(preview.paste_at, |bar, at| {
                bar.child(
                    t.button("edit-paste", self.t(Key::EditPaste), false)
                        .debug_selector(|| "edit-paste".into())
                        .on_click(cx.listener(move |s, _, w, cx| s.edit_paste(at, w, cx))),
                )
            })
            .when(preview.file.is_none() || !text.is_empty(), |bar| {
                bar.child(
                    t.icon_button("copy-preview", self.t(Key::Copy), Icon::Copy.draw(15.))
                        .debug_selector(|| "copy-preview".into())
                        .on_click(
                            cx.listener(move |s, _, _, cx| s.copy_text(text.to_string(), cx)),
                        ),
                )
            })
            .child(
                t.icon_button("close-preview", self.t(Key::Dismiss), Icon::Close.draw(15.))
                    .on_click(close),
            );
        ui::modal_backdrop()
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
                t.modal_surface()
                    .id("preview-body")
                    .debug_selector(|| "preview-body".into())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .max_w(px(640.))
                    .w(relative(0.8))
                    .max_h(relative(0.7))
                    .when(preview.slices.len() > 1, |body| body.h(relative(0.7)))
                    .p_4()
                    .gap_2()
                    .child(actions)
                    .when_some(preview.file.clone(), |body, (path, status)| {
                        let location = oven_host::display_path(&*path);
                        body.child(t.muted(location).max_w_full())
                            .when_some(status.clone(), |b, message| {
                                b.child(
                                    div()
                                        .debug_selector(|| "attachment-status".into())
                                        .child(message.render(self.lang)),
                                )
                            })
                            .when(status.is_none() && preview.text.is_empty(), |b| {
                                b.child(t.muted(self.t(Key::EmptyAttachment)))
                            })
                    })
                    .when(!preview.text.is_empty() || preview.file.is_none(), |b| {
                        b.child(preview.content())
                    }),
            )
    }
}
