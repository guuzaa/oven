use super::*;
use oven_llm::ImageRef;
use std::hash::{Hash, Hasher};

#[derive(Clone)]
struct Picture(ImageRef, bool);
impl Hash for Picture {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.id.hash(state);
        self.1.hash(state);
        if let Some(reader) = &self.0.reader {
            std::ptr::hash(Arc::as_ptr(reader), state);
        }
    }
}
impl Asset for Picture {
    type Source = Self;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;
    fn load(
        Self(image, full): Self,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        let renderer = cx.svg_renderer();
        async move {
            let bytes = image.read().map_err(anyhow::Error::msg)?;
            let format = if image.media_type == "image/png" {
                ImageFormat::Png
            } else {
                ImageFormat::Jpeg
            };
            let image = if full {
                Image::from_bytes(format, bytes.to_vec())
            } else {
                let thumb = oven_app::images::thumbnail(&bytes, 440).map_err(anyhow::Error::msg)?;
                Image::from_bytes(ImageFormat::Png, thumb)
            };
            Ok(image.to_image_data(renderer)?)
        }
    }
}

pub(super) fn picture(image: ImageRef, full: bool, lang: Locale) -> Img {
    let source = Picture(image, full);
    img(move |w: &mut Window, cx: &mut App| w.use_asset::<Picture>(&source, cx))
        .object_fit(ObjectFit::Contain)
        .with_fallback(move || div().child(lang.get(Key::ImageMissing)).into_any_element())
}

impl Desktop {
    pub(super) fn image_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        if self.preview.is_some() {
            if k.key == "escape" {
                self.preview = None;
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        let cmd = if cfg!(target_os = "macos") {
            k.modifiers.platform
        } else {
            k.modifiers.control
        };
        if !cmd || k.key != "v" || self.preferences.open {
            return;
        }
        let Some(id) = self.active else { return };
        let chat = &self.chats[&id];
        if chat.panel != Panel::Chat
            || chat.pending().is_some()
            || chat.composer.draft.read(cx).composing()
            || !chat.composer.draft.read(cx).focus.is_focused(w)
        {
            return;
        }
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        if let Some(image) = item.entries().iter().find_map(|entry| match entry {
            ClipboardEntry::Image(image) => Some(image),
            _ => None,
        }) {
            cx.stop_propagation();
            let bytes = image.bytes.clone();
            self.import_images(
                id,
                move || oven_app::images::from_bytes(&bytes).map(|i| vec![i]),
                cx,
            );
        }
    }

    pub(super) fn choose_images(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(self.lang.get(Key::Image).into()),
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

    pub(super) fn attach_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        self.import_images(
            id,
            move || {
                if paths.len() > oven_app::images::MAX_IMAGES {
                    return Err("Choose up to four images".into());
                }
                paths
                    .iter()
                    .map(|p| oven_app::images::from_file(p))
                    .collect()
            },
            cx,
        );
    }

    fn import_images(
        &mut self,
        id: ChatId,
        load: impl FnOnce() -> Result<Vec<ImageRef>, String> + Send + 'static,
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
                let mut images = chat.composer.images.clone();
                match result.and_then(|new| {
                    images.extend(new);
                    oven_app::images::validate(&images)
                }) {
                    Ok(()) => chat.composer.images = images,
                    Err(e) => chat.image_error(e),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
