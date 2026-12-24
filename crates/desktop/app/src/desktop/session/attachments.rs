use crate::desktop::{Caption, Desktop, Key, LocalSessionId, Panel};
use crate::ui::input::inline::{Fragment, Item};
use gpui::{Context, PathPromptOptions};
use oven_app::{Input, images};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

pub(in crate::desktop) fn attachment_error(message: &str) -> Caption {
    match message {
        images::COUNT_LIMIT => Key::ImageCountLimit,
        images::SIZE_LIMIT => Key::ImageSizeLimit,
        images::TOTAL_LIMIT => Key::ImageTotalLimit,
        images::DIMENSION_LIMIT => Key::ImageDimensions,
        images::UNSUPPORTED_FORMAT | images::ANIMATED_PNG => Key::ImageFormat,
        _ => return message.to_owned().into(),
    }
    .into()
}

impl Fragment {
    fn load(paths: Vec<PathBuf>) -> Result<Self, String> {
        let mut batch = Self::default();
        for path in paths {
            let meta = fs::metadata(&path)
                .map_err(|e| format!("{}: {e}", oven_host::display_path(&path)))?;
            if !meta.is_file() {
                return Err(format!(
                    "Expected a regular file: {}",
                    oven_host::display_path(&path)
                ));
            }
            // Keep extensionless screenshots working without loading entire documents.
            let mut header = Vec::with_capacity(8);
            fs::File::open(&path)
                .and_then(|f| f.take(8).read_to_end(&mut header))
                .map_err(|e| format!("{}: {e}", oven_host::display_path(&path)))?;
            if header.starts_with(b"\x89PNG\r\n\x1a\n") || header.starts_with(b"\xff\xd8\xff") {
                if batch.images().count() == images::MAX_IMAGES {
                    return Err(images::COUNT_LIMIT.into());
                }
                batch.push(Item::Image(images::from_file(&path)?));
            } else if path.to_str().is_none() {
                return Err(format!(
                    "Invalid UTF-8 path: {}",
                    oven_host::display_path(&path)
                ));
            } else {
                batch.push(Item::File {
                    path,
                    bytes: Some(meta.len()),
                });
            }
        }
        Ok(batch)
    }

    pub fn input(&self, root: &Path) -> Input {
        let images: Vec<_> = self.images().cloned().collect();
        let mut image = 0;
        let mut text = String::new();
        let mut last = 0;
        for entry in &self.items {
            text.push_str(&self.text[last..entry.at]);
            let adjacent = last != 0 && entry.at == last;
            last = entry.end();
            // Keep the existing caption for one trailing image.
            if matches!(entry.item, Item::Image(_)) && images.len() == 1 && last == self.text.len()
            {
                continue;
            }
            if adjacent
                && !matches!(entry.item, Item::Paste { .. })
                && !text.ends_with('\n')
                && !matches!(entry.item, Item::Quote(_))
            {
                text.push(' ');
            }
            match &entry.item {
                Item::Image(_) => {
                    image += 1;
                    text.push_str(&format!("[Image {image}]"));
                }
                Item::File { path, .. } => {
                    text.push('@');
                    let path = oven_host::project_relative(path, root).unwrap_or(path);
                    text.push_str(&serde_json::json!(oven_host::display_path(path)).to_string());
                }
                Item::Paste { text: body, .. } => text.push_str(body),
                Item::Quote(q) => {
                    if !text.is_empty() && !text.ends_with('\n') {
                        text.push('\n');
                    }
                    for line in q.text.split('\n') {
                        text.push_str("> ");
                        text.push_str(line);
                        text.push('\n');
                    }
                }
            }
        }
        text.push_str(&self.text[last..]);
        if images.is_empty() {
            if !self.items.is_empty() && text.trim_start().starts_with('/') {
                text.insert_str(0, "> ");
            }
            Input::Chat(text)
        } else {
            Input::Images { text, images }
        }
    }
}

impl Desktop {
    pub(in crate::desktop) fn drop_attachments(
        &mut self,
        paths: &gpui::ExternalPaths,
        w: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.active else { return };
        let field = self.sessions[&id].composer.draft.read(cx);
        let pos = w.mouse_position();
        let at = field.bounds().contains(&pos).then(|| field.index(pos));
        let paths = paths.paths().to_vec();
        self.import_attachments(id, at, move || Fragment::load(paths), cx);
    }

    pub(in crate::desktop) fn choose_attachments(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(self.lang.get(Key::AddAttachment).into()),
        });
        cx.spawn(async move |view, cx| {
            let picked = picker.await;
            let _ = view.update(cx, |s, cx| {
                if s.active != Some(id) {
                    return;
                }
                match picked {
                    Ok(Ok(Some(paths))) => s.attach_paths(paths, cx),
                    Ok(Err(e)) => {
                        s.error = Some(e.to_string().into());
                        cx.notify();
                    }
                    _ => {}
                }
            });
        })
        .detach();
    }

    pub(in crate::desktop) fn attach_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        self.import_attachments(id, None, move || Fragment::load(paths), cx);
    }

    pub(in crate::desktop) fn paste_images(
        &mut self,
        id: LocalSessionId,
        paste: images::ClipboardImages,
        cx: &mut Context<Self>,
    ) {
        if self.active != Some(id)
            || self.preferences.open
            || self.sessions[&id].panel() != Panel::Session
            || self.sessions[&id].pending().is_some()
        {
            return;
        }
        self.import_attachments(
            id,
            None,
            move || {
                if let images::ClipboardImages::Files(paths) = paste {
                    return Fragment::load(paths);
                }
                let mut batch = Fragment::default();
                for image in paste.load()? {
                    batch.push(Item::Image(image));
                }
                Ok(batch)
            },
            cx,
        );
    }

    fn import_attachments(
        &mut self,
        id: LocalSessionId,
        at: Option<usize>,
        load: impl FnOnce() -> Result<Fragment, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let field = &self.sessions[&id].composer.draft;
        let token = field.update(cx, |f, _| f.begin_import(at));
        cx.notify();
        let task = cx.background_executor().spawn(async move { load() });
        Self::on_task(task, cx, move |s, result, cx| {
            if let Some(session) = s.sessions.get(&id) {
                session
                    .composer
                    .draft
                    .update(cx, |f, cx| f.finish_import(token, result, cx));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{Caption, Fragment, Item, Key, attachment_error};
    use oven_app::{Input, images};
    use std::{fs, path::PathBuf};

    const SCREENSHOT: &[u8] = include_bytes!("../../../tests/scenarios/button.png");

    #[test]
    fn image_warnings_stay_localizable_and_keep_unknown_diagnostics() {
        for (error, key) in [
            (images::COUNT_LIMIT, Key::ImageCountLimit),
            (images::SIZE_LIMIT, Key::ImageSizeLimit),
            (images::TOTAL_LIMIT, Key::ImageTotalLimit),
            (images::DIMENSION_LIMIT, Key::ImageDimensions),
            (images::UNSUPPORTED_FORMAT, Key::ImageFormat),
            (images::ANIMATED_PNG, Key::ImageFormat),
        ] {
            assert_eq!(attachment_error(error), Caption::Local(key));
        }
        let diagnostic = "file.png: permission denied";
        assert_eq!(
            attachment_error(diagnostic),
            Caption::Original(diagnostic.into())
        );
    }

    #[test]
    fn send_expands_only_real_items_in_order() {
        let first = images::from_bytes(SCREENSHOT).unwrap();
        let second = images::from_rgba(1, 1, vec![255; 4]).unwrap();
        let mut data = Fragment::default();
        data.text.push_str("原图 ");
        data.push(Item::Image(first.clone()));
        data.text.push_str("，对照 ");
        data.push(Item::Image(second.clone()));
        data.push(Item::Quote("第一行\n第二行".into()));
        data.text.push_str("字面量 \u{fffc} [Image 3]");
        let Input::Images { text, images } = data.input(std::path::Path::new("/")) else {
            panic!()
        };
        assert_eq!(images, vec![first, second]);
        assert_eq!(
            text,
            "原图 [Image 1]，对照 [Image 2]\n> 第一行\n> 第二行\n字面量 \u{fffc} [Image 3]"
        );
    }

    #[test]
    fn mixed_batch_keeps_images_and_references_local_and_external_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        fs::create_dir(&root).unwrap();
        let screenshot = root.join("screenshot");
        let pdf = dir.path().join("外部 文档.pdf");
        let text = root.join("input notes.md");
        fs::write(&screenshot, SCREENSHOT).unwrap();
        fs::write(&pdf, b"%PDF-1.7").unwrap();
        fs::write(&text, "original").unwrap();
        let attachments = Fragment::load(vec![screenshot, text.clone(), pdf.clone()]).unwrap();
        fs::write(&text, "changed").unwrap();
        fs::rename(&pdf, root.join("moved.pdf")).unwrap();
        let Input::Images { text, images } = attachments.input(&root) else {
            panic!("missing image");
        };
        assert_eq!(images.len(), 1);
        assert_eq!(images[0], images::from_bytes(SCREENSHOT).unwrap());
        assert_eq!(
            text,
            format!("[Image 1] @\"input notes.md\" @{}", serde_json::json!(pdf))
        );
    }

    #[cfg(windows)]
    #[test]
    fn attachments_use_relative_or_plain_windows_paths() {
        let mut attachments = Fragment::default();
        for path in [r"C:\项目\notes.md", r"\\?\D:\外部 文档.pdf"] {
            attachments.push(Item::File {
                path: path.into(),
                bytes: None,
            });
        }
        let root = PathBuf::from(r"\\?\C:\项目");
        let Input::Chat(text) = attachments.input(&root) else {
            panic!()
        };
        assert_eq!(text, r#"@"notes.md" @"D:\\外部 文档.pdf""#);
    }

    #[test]
    fn quoted_paths_stay_on_one_line_and_attached_commands_stay_in_session() {
        let mut attachments = Fragment::default();
        let root = PathBuf::from("project");
        let name = "a\"b\n/plugins";
        attachments.push(Item::File {
            path: root.join(name),
            bytes: Some(0),
        });
        attachments.text.push_str("\n\n/plugins");
        let Input::Chat(text) = attachments.input(&root) else {
            panic!()
        };
        assert_eq!(text, "@\"a\\\"b\\n/plugins\"\n\n/plugins");
    }

    #[test]
    fn only_images_count_towards_image_limits_and_failed_batches_are_atomic() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data.csv");
        fs::write(&file, "name").unwrap();
        let mut draft = Fragment::load(vec![file.clone(); images::MAX_IMAGES + 1]).unwrap();
        let image = images::from_bytes(SCREENSHOT).unwrap();
        for _ in 0..images::MAX_IMAGES {
            draft.push(Item::Image(image.clone()));
        }
        let mut batch = Fragment::load(vec![file]).unwrap();
        batch.push(Item::Image(image));
        assert!(
            images::validate(
                &draft
                    .images()
                    .chain(batch.images())
                    .cloned()
                    .collect::<Vec<_>>()
            )
            .is_err()
        );
        assert_eq!(draft.items.len(), images::MAX_IMAGES * 2 + 1);
        assert_eq!(draft.images().count(), images::MAX_IMAGES);
        assert!(Fragment::load(vec![dir.path().to_path_buf()]).is_err());
    }
}
