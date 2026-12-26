use crate::desktop::{Desktop, Key, LocalSessionId, Locale};
use crate::ui::{self, Icon};
use gpui::{
    App, Asset, ClickEvent, Context, Div, ElementId, EntityId, Image, ImageCacheError, ImageFormat,
    Img, KeyDownEvent, ObjectFit, Pixels, RenderImage, Role, Size, Stateful, WeakEntity, Window,
    div, img, prelude::*, px, relative, rgb,
};
use oven_llm::ImageRef;
use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(in crate::desktop) fn original(image: &ImageRef) -> Result<Image, String> {
    let format = if image.media_type == "image/png" {
        ImageFormat::Png
    } else {
        ImageFormat::Jpeg
    };
    Ok(Image::from_bytes(format, image.read()?.to_vec()))
}

const THUMB_EDGE: u32 = 440;
const THUMB_BUDGET: usize = 32 * 1024 * 1024;
// Reserve the largest possible RGBA thumbnail even for pending decodes.
const MAX_THUMBS: usize = THUMB_BUDGET / (THUMB_EDGE as usize * THUMB_EDGE as usize * 4);
const RETRY_DELAY: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::desktop) enum Thumbnail {
    Draft,
    History,
}

#[derive(Clone, PartialEq, Eq)]
struct Picture {
    owner: EntityId,
    thumbnail: Option<Thumbnail>,
    image: ImageRef,
}

impl Hash for Picture {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.owner.hash(state);
        self.thumbnail.hash(state);
        self.image.id.hash(state);
        self.image.media_type.hash(state);
        self.image.width.hash(state);
        self.image.height.hash(state);
        self.image.bytes.hash(state);
    }
}

struct Entry {
    key: Picture,
    retry: Option<Instant>,
}

impl Entry {
    fn remove(self, cx: &mut App) {
        if let Some(Ok(decoded)) = cx.fetch_asset::<Picture>(&self.key) {
            cx.drop_image(decoded, None);
        }
        cx.remove_asset::<Picture>(&self.key);
    }
}

#[derive(Default)]
pub(in crate::desktop) struct Pictures {
    entries: RefCell<Vec<Entry>>,
}

impl Pictures {
    fn touch(&self, source: &Picture, now: Instant) -> Option<Entry> {
        let mut entries = self.entries.borrow_mut();
        let mut evicted = None;
        if let Some(i) = entries.iter().position(|e| &e.key == source) {
            let entry = entries.remove(i);
            if entry.retry.is_none_or(|deadline| now < deadline) {
                entries.push(entry);
                return None;
            }
            evicted = Some(entry);
        } else if source.thumbnail.is_some()
            && entries.len() >= MAX_THUMBS
            && entries.iter().filter(|e| e.key.thumbnail.is_some()).count() >= MAX_THUMBS
        {
            evicted = entries
                .iter()
                .position(|e| e.key.thumbnail.is_some())
                .map(|i| entries.remove(i));
        }
        // GPUI only needs the hash for removal. Do not pin draft bytes in the LRU.
        let mut key = source.clone();
        key.image.reader = None;
        entries.push(Entry { key, retry: None });
        evicted
    }

    pub(in crate::desktop) fn clear(&mut self, cx: &mut App) {
        for entry in self.entries.get_mut().drain(..) {
            entry.remove(cx);
        }
    }
}

impl Desktop {
    pub(in crate::desktop) fn sync_pictures(&mut self, cx: &mut App) {
        let visible = [self.active, self.side_id()];
        let entries = self.pictures.entries.get_mut();
        let expired = entries.extract_if(.., |entry| match entry.key.thumbnail {
            None => self.preview.as_ref() != Some(&entry.key.image),
            Some(kind) => !visible.iter().flatten().any(|id| {
                let session = &self.sessions[id];
                match kind {
                    Thumbnail::History => {
                        !session.frame.history.blocks.is_empty() || !session.frame.live.is_empty()
                    }
                    Thumbnail::Draft => session
                        .composer
                        .draft
                        .read(cx)
                        .images()
                        .any(|i| i == &entry.key.image),
                }
            }),
        });
        for entry in expired.collect::<Vec<_>>() {
            entry.remove(cx);
        }
    }
}

impl Asset for Picture {
    type Source = Self;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;
    fn load(
        Self {
            image, thumbnail, ..
        }: Self,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        let renderer = cx.svg_renderer();
        async move {
            let image = if thumbnail.is_none() {
                original(&image).map_err(anyhow::Error::msg)?
            } else {
                let bytes = image.read().map_err(anyhow::Error::msg)?;
                let thumb =
                    oven_app::images::thumbnail(&bytes, THUMB_EDGE).map_err(anyhow::Error::msg)?;
                Image::from_bytes(ImageFormat::Png, thumb)
            };
            Ok(image.to_image_data(renderer)?)
        }
    }
}

fn picture(
    image: ImageRef,
    thumbnail: Option<Thumbnail>,
    lang: Locale,
    view: WeakEntity<Desktop>,
) -> Img {
    let source = Picture {
        owner: view.entity_id(),
        image,
        thumbnail,
    };
    img(move |w: &mut Window, cx: &mut App| {
        let entity = view.upgrade()?;
        if source.image.reader.is_none() {
            return Some(Err(anyhow::anyhow!("image attachment unavailable").into()));
        }
        let now = Instant::now();
        if let Some(entry) = entity.read(cx).pictures.touch(&source, now) {
            entry.remove(cx);
        }
        let result = w.use_asset::<Picture>(&source, cx);
        if matches!(result, Some(Err(_)))
            && let Some(entry) = entity.read(cx).pictures.entries.borrow_mut().last_mut()
        {
            entry.retry.get_or_insert(now + RETRY_DELAY);
        }
        result
    })
    .object_fit(ObjectFit::Contain)
    .with_fallback(move || div().child(lang.get(Key::ImageMissing)).into_any_element())
}

pub(in crate::desktop) fn image_thumbnail(
    id: impl Into<ElementId>,
    thumbnail: Thumbnail,
    image: ImageRef,
    dimensions: Size<Pixels>,
    lang: Locale,
    session: LocalSessionId,
    view: WeakEntity<Desktop>,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(lang.get(Key::Image))
        .cursor_pointer()
        .child(
            picture(image.clone(), Some(thumbnail), lang, view.clone())
                .w(dimensions.width)
                .max_w_full()
                .h(dimensions.height),
        )
        .on_click(move |_, _, cx| {
            let _ = view.update(cx, |s, cx| {
                if s.active == Some(session) || s.side_id() == Some(session) {
                    s.preview = Some(image.clone());
                    cx.notify();
                }
            });
        })
}

impl Desktop {
    pub(in crate::desktop) fn image_preview(
        &self,
        image: ImageRef,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        let close = t
            .icon_button(
                "close-image-preview",
                self.lang.get(Key::ClosePreview),
                Icon::Close.draw(22.).text_color(rgb(t.ink)),
            )
            .debug_selector(|| "close-image-preview".into())
            .absolute()
            .top(px(20.))
            .right(px(20.))
            .size(px(40.))
            .rounded_full()
            .bg(rgb(t.page))
            .border_1()
            .border_color(rgb(t.muted))
            .shadow_md()
            .on_click(cx.listener(Self::dismiss_image));

        ui::backdrop(0x000000bb)
            .id("full-image")
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(Self::dismiss_image))
            .child(
                div()
                    .debug_selector(|| "image-preview-content".into())
                    .w(relative(0.75))
                    .h(relative(0.75))
                    .max_w(px((image.width as f32).min(960.)))
                    .max_h(px((image.height as f32).min(720.)))
                    .child(picture(image, None, self.lang, cx.weak_entity()).size_full()),
            )
            .child(close)
    }

    fn dismiss_image(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.preview = None;
        cx.stop_propagation();
        cx.notify();
    }

    pub(in crate::desktop) fn image_key(
        &mut self,
        e: &KeyDownEvent,
        _w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let k = &e.keystroke;
        if self.preview.is_some() || self.text_preview.is_some() {
            if k.key == "escape" {
                self.preview = None;
                self.text_preview = None;
                cx.notify();
            }
            cx.stop_propagation();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_THUMBS, Picture, Pictures, RETRY_DELAY, Thumbnail};
    use std::time::Instant;

    fn history() -> Picture {
        Picture {
            owner: 1.into(),
            thumbnail: Some(Thumbnail::History),
            image: oven_app::images::from_rgba(1, 1, vec![0; 4]).unwrap(),
        }
    }

    #[test]
    fn rebound_readers_share_a_thumbnail_and_the_lru_does_not_hold_draft_bytes() {
        let pictures = Pictures::default();
        let now = Instant::now();
        let first = history();
        let mut other = first.clone();
        for i in 0..MAX_THUMBS {
            other.image.id = format!("{i}");
            assert!(pictures.touch(&other, now).is_none());
        }
        let oldest = pictures.touch(&first, now).unwrap();
        assert_eq!(oldest.key.image.id, "0");
        other.image.id = "1".into();
        assert!(pictures.touch(&other, now).is_none());
        assert!(pictures.touch(&history(), now).is_none());
        other.thumbnail = Some(Thumbnail::Draft);
        assert_eq!(pictures.touch(&other, now).unwrap().key.image.id, "2");
        other.thumbnail = None;
        assert!(pictures.touch(&other, now).is_none());
        let entries = pictures.entries.borrow();
        assert_eq!(entries.len(), MAX_THUMBS + 1);
        assert!(entries.iter().all(|e| e.key.image.reader.is_none()));
    }

    #[test]
    fn retries_failed_images_on_a_later_draw() {
        let pictures = Pictures::default();
        let now = Instant::now();
        let source = history();
        pictures.touch(&source, now);
        pictures.entries.borrow_mut()[0].retry = Some(now + RETRY_DELAY);
        assert!(pictures.touch(&source, now).is_none());
        assert!(pictures.touch(&source, now + RETRY_DELAY).is_some());
        assert!(pictures.entries.borrow()[0].retry.is_none());
    }
}
