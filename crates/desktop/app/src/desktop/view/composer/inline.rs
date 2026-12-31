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
    pub(in crate::desktop::view) fn edit_paste(
        &mut self,
        at: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(preview) = self.text_preview.take() else {
            return;
        };
        cx.notify();
        let Some(c) = self.active_session_mut().filter(|c| c.pending().is_none()) else {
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
        self.text_preview = Some(TextPreview::file(
            path.clone(),
            Some(Key::FileLoading.into()),
            Arc::from(""),
        ));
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
                        .and_then(TextPreview::file_path)
                        .is_some_and(|current| Arc::ptr_eq(current, &path))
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
                self.text_preview = Some(TextPreview::file(path, None, content.into()));
            }
            Err(error) => {
                let message = crate::i18n::error::describe(Key::FileOpenFailed, error);
                self.text_preview = Some(TextPreview::file(path, Some(message), Arc::from("")));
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
}
