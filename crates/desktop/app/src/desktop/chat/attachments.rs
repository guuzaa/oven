use crate::desktop::{ChatId, Desktop, Key, Panel};
use gpui::{Context, PathPromptOptions};
use oven_app::{Input, images};
use oven_llm::ImageRef;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub(in crate::desktop) struct Attachments {
    pub images: Vec<ImageRef>,
    pub files: Vec<FileAttachment>,
}

pub(in crate::desktop) struct FileAttachment {
    pub path: PathBuf,
    pub bytes: u64,
}

impl FileAttachment {
    pub fn reference(&self, root: &Path) -> &Path {
        self.path.strip_prefix(root).unwrap_or(&self.path)
    }
}

impl Attachments {
    pub fn is_empty(&self) -> bool {
        self.images.is_empty() && self.files.is_empty()
    }

    fn load(paths: Vec<PathBuf>) -> Result<Self, String> {
        let mut batch = Self::default();
        for path in paths {
            let meta = fs::metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            if !meta.is_file() {
                return Err(format!("Expected a regular file: {}", path.display()));
            }
            // Keep extensionless screenshots working without loading entire documents.
            let mut header = Vec::with_capacity(8);
            fs::File::open(&path)
                .and_then(|f| f.take(8).read_to_end(&mut header))
                .map_err(|e| format!("{}: {e}", path.display()))?;
            if header.starts_with(b"\x89PNG\r\n\x1a\n") || header.starts_with(b"\xff\xd8\xff") {
                if batch.images.len() == images::MAX_IMAGES {
                    return Err("Choose up to four images".into());
                }
                batch.images.push(images::from_file(&path)?);
            } else if path.to_str().is_none() {
                return Err(format!("Invalid UTF-8 path: {}", path.display()));
            } else {
                batch.files.push(FileAttachment {
                    path,
                    bytes: meta.len(),
                });
            }
        }
        Ok(batch)
    }

    fn append(&mut self, batch: Self) -> Result<(), String> {
        if !batch.images.is_empty() {
            let mut images = self.images.clone();
            images.extend(batch.images);
            images::validate(&images)?;
            self.images = images;
        }
        self.files.extend(batch.files);
        Ok(())
    }

    pub fn input(&self, root: &Path, text: &str) -> Input {
        let mut message = text.to_owned();
        if !self.files.is_empty() {
            let references = self
                .files
                .iter()
                .map(|file| format!("@{}", serde_json::json!(file.reference(root))))
                .collect::<Vec<_>>()
                .join("\n");
            // A file-bearing message must not be classified as a slash command.
            message = if text.is_empty() {
                references
            } else if text.trim_start().starts_with('/') {
                format!("{references}\n\n{text}")
            } else {
                format!("{text}\n\n{references}")
            };
        }
        if self.images.is_empty() {
            Input::Chat(message)
        } else {
            Input::Images {
                text: message,
                images: self.images.clone(),
            }
        }
    }
}

impl Desktop {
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
        self.import_attachments(id, move || Attachments::load(paths), cx);
    }

    pub(in crate::desktop) fn paste_images(
        &mut self,
        id: ChatId,
        paste: images::ClipboardImages,
        cx: &mut Context<Self>,
    ) {
        if self.active != Some(id)
            || self.preferences.open
            || self.chats[&id].panel() != Panel::Chat
            || self.chats[&id].pending().is_some()
        {
            return;
        }
        self.import_attachments(
            id,
            move || {
                Ok(Attachments {
                    images: paste.load()?,
                    files: Vec::new(),
                })
            },
            cx,
        );
    }

    fn import_attachments(
        &mut self,
        id: ChatId,
        load: impl FnOnce() -> Result<Attachments, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let composer = &mut self.chats.get_mut(&id).unwrap().composer;
        if composer.importing {
            return;
        }
        composer.importing = true;
        cx.notify();
        let task = cx.background_executor().spawn(async move { load() });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |s, cx| {
                let Some(chat) = s.chats.get_mut(&id) else {
                    return;
                };
                chat.composer.importing = false;
                if let Err(e) = result.and_then(|batch| chat.composer.attachments.append(batch)) {
                    chat.local_error(e);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Attachments, FileAttachment};
    use oven_app::{Input, images};
    use std::{fs, path::PathBuf};

    const SCREENSHOT: &[u8] = include_bytes!("../../../tests/scenarios/button.png");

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
        let attachments = Attachments::load(vec![screenshot, text.clone(), pdf.clone()]).unwrap();
        fs::write(&text, "changed").unwrap();
        fs::rename(&pdf, root.join("moved.pdf")).unwrap();
        let Input::Images { text, images } = attachments.input(&root, "Review") else {
            panic!("missing image");
        };
        assert_eq!(images.len(), 1);
        assert_eq!(images[0], images::from_bytes(SCREENSHOT).unwrap());
        assert_eq!(
            text,
            format!("Review\n\n@\"input notes.md\"\n@{}", serde_json::json!(pdf))
        );
    }

    #[test]
    fn quoted_paths_stay_on_one_line_and_attached_commands_stay_in_chat() {
        let mut attachments = Attachments::default();
        let root = PathBuf::from("project");
        let name = "a\"b\n/plugins";
        attachments.files.push(FileAttachment {
            path: root.join(name),
            bytes: 0,
        });
        let Input::Chat(text) = attachments.input(&root, "/plugins") else {
            panic!()
        };
        assert_eq!(text, "@\"a\\\"b\\n/plugins\"\n\n/plugins");
    }

    #[test]
    fn only_images_count_towards_image_limits_and_failed_batches_are_atomic() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data.csv");
        fs::write(&file, "name").unwrap();
        let mut draft = Attachments::load(vec![file.clone(); images::MAX_IMAGES + 1]).unwrap();
        let image = images::from_bytes(SCREENSHOT).unwrap();
        draft.images = vec![image.clone(); images::MAX_IMAGES];
        let mut batch = Attachments::load(vec![file]).unwrap();
        batch.images.push(image);
        assert!(draft.append(batch).is_err());
        assert_eq!(draft.files.len(), images::MAX_IMAGES + 1);
        assert_eq!(draft.images.len(), images::MAX_IMAGES);
        assert!(Attachments::load(vec![dir.path().to_path_buf()]).is_err());
    }
}
