use super::Session;
use crate::desktop::{Desktop, Key, LocalSessionId, Locale};
use crate::ui::{self, Icon};
use gpui::{
    App, Asset, ClickEvent, Context, Div, ElementId, EntityId, Image, ImageCacheError, ImageFormat,
    Img, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, Pixels, Point,
    RenderImage, Role, ScrollEvent, Size, Stateful, WeakEntity, Window, div, img, point,
    prelude::*, px, rgb, size,
};
use oven_llm::ImageRef;
use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};

mod row;
use row::Row;

pub(in crate::desktop) fn remote_url(src: &str) -> Option<url::Url> {
    let url = url::Url::parse(src).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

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
    pub(in crate::desktop) fn sync_pictures(&mut self, cx: &mut Context<Self>) {
        let visible = [self.active, self.side_id()];
        if let Some(Preview {
            images: Items::Table(row),
            ..
        }) = &self.preview
        {
            if !visible.contains(&Some(row.session)) {
                self.preview = None;
            } else if row.waiting_for_history()
                && !self.sessions[&row.session].frame.levels.phase.is_active()
            {
                self.load_row_image(false, cx);
            }
        }
        let entries = self.pictures.entries.get_mut();
        let expired = entries.extract_if(.., |entry| match entry.key.thumbnail {
            None => self.preview.as_ref().and_then(Preview::current) != Some(&entry.key.image),
            Some(kind) => !visible.iter().flatten().any(|id| {
                let session = &self.sessions[id];
                match kind {
                    Thumbnail::History => {
                        !session.frame.history.blocks.is_empty()
                            || !session.frame.live.is_empty()
                            || !session.frame.outbox.waiting.is_empty()
                    }
                    Thumbnail::Draft => session
                        .composer
                        .input()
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

pub(in crate::desktop) enum Gallery {
    Draft(usize),
    Message(Arc<[ImageRef]>, usize),
    Single,
}

impl Gallery {
    fn preview(&self, image: &ImageRef, session: &Session, cx: &App) -> Option<Preview> {
        let (images, index) = match self {
            Self::Message(group, index) => (group.clone(), *index),
            Self::Draft(index) => {
                let field = session.composer.input().read(cx);
                let group: Arc<[_]> = field.images().cloned().collect();
                if group.get(*index) != Some(image) {
                    return None;
                }
                (group, *index)
            }
            Self::Single => (Arc::from([image.clone()]), 0),
        };
        Some(Preview::new(images, index))
    }
}

pub(in crate::desktop) fn image_label(
    tile: Stateful<Div>,
    t: ui::Theme,
    lang: Locale,
    i: usize,
) -> Stateful<Div> {
    let label = format!("{} {}", lang.get(Key::Image), i + 1);
    tile.aria_label(label.clone())
        .flex()
        .items_center()
        .gap_1()
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(rgb(t.ink))
        .child(div().min_w_0().truncate().child(t.marquee(label)))
}

enum Items {
    Attached(Arc<[ImageRef]>),
    Table(Row),
}

pub(in crate::desktop) struct Preview {
    images: Items,
    index: usize,
    zoom: f32,
    pan: Point<Pixels>,
    drag: Option<Point<Pixels>>,
}

impl Preview {
    pub(in crate::desktop) fn new(images: Arc<[ImageRef]>, index: usize) -> Self {
        Self::at(Items::Attached(images), index)
    }

    fn at(images: Items, index: usize) -> Self {
        Self {
            images,
            index,
            zoom: 1.,
            pan: Point::default(),
            drag: None,
        }
    }

    pub(in crate::desktop) fn current(&self) -> Option<&ImageRef> {
        match &self.images {
            Items::Attached(images) => images.get(self.index),
            Items::Table(row) => row.current(),
        }
    }

    fn count(&self) -> usize {
        match &self.images {
            Items::Attached(images) => images.len(),
            Items::Table(row) => row.sources.len(),
        }
    }

    fn fit(&self, viewport: Size<Pixels>) -> Size<Pixels> {
        let Some(image) = self.current() else {
            return Size::default();
        };
        let w = image.width.max(1) as f32;
        let h = image.height.max(1) as f32;
        let scale = (f32::from(viewport.width * 0.75).min(960.) / w)
            .min(f32::from(viewport.height * 0.75).min(720.) / h)
            .min(1.);
        size(px(w * scale), px(h * scale))
    }

    fn limit(&self, viewport: Size<Pixels>) -> Point<Pixels> {
        let fit = self.fit(viewport);
        // Keep part of the picture reachable even after a resize.
        let x = (viewport.width + fit.width * self.zoom) * 0.4;
        let y = (viewport.height + fit.height * self.zoom) * 0.4;
        point(self.pan.x.clamp(-x, x), self.pan.y.clamp(-y, y))
    }

    fn scale(&mut self, factor: f32, anchor: Point<Pixels>, viewport: Size<Pixels>) {
        let next = (self.zoom * factor).clamp(0.25, 16.);
        let ratio = next / self.zoom;
        self.zoom = next;
        self.pan = anchor + (self.pan - anchor) * ratio;
        self.pan = self.limit(viewport);
        self.drag = None;
    }

    fn switch(&mut self, step: isize) {
        self.index = (self.index as isize + step).rem_euclid(self.count() as isize) as usize;
        self.zoom = 1.;
        self.pan = Point::default();
        self.drag = None;
    }
}

pub(in crate::desktop) fn image_thumbnail(
    id: impl Into<ElementId>,
    gallery: Gallery,
    image: ImageRef,
    dimensions: Size<Pixels>,
    lang: Locale,
    session: LocalSessionId,
    view: WeakEntity<Desktop>,
) -> Stateful<Div> {
    let thumbnail = match gallery {
        Gallery::Draft(_) => Thumbnail::Draft,
        _ => Thumbnail::History,
    };
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(lang.get(Key::Image))
        .cursor_pointer()
        .child(
            picture(image.clone(), Some(thumbnail), lang, view.clone())
                .aspect_ratio(dimensions.width / dimensions.height)
                .w(dimensions.width)
                .max_w_full()
                .h(dimensions.height),
        )
        .on_click(move |_, _, cx| {
            let _ = view.update(cx, |s, cx| {
                if (s.active == Some(session) || s.side_id() == Some(session))
                    && let Some(preview) = gallery.preview(&image, &s.sessions[&session], cx)
                {
                    s.preview = Some(preview);
                    cx.notify();
                }
            });
        })
}

impl Desktop {
    pub(in crate::desktop) fn image_preview(
        &self,
        preview: &Preview,
        viewport: Size<Pixels>,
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

        let fit = preview.fit(viewport);
        let width = fit.width * preview.zoom;
        let height = fit.height * preview.zoom;
        let pan = preview.limit(viewport);
        ui::backdrop(0x000000bb)
            .id("full-image")
            .occlude()
            .overflow_hidden()
            .on_scroll(cx.listener(move |s, e: &ScrollEvent, w, cx| {
                let dy = f32::from(e.delta.pixel_delta(px(16.)).y);
                if let Some(p) = &mut s.preview
                    && p.current().is_some()
                {
                    let center = point(
                        viewport.width * 0.5,
                        w.viewport_size().height - viewport.height * 0.5,
                    );
                    p.scale(
                        (dy / 240.).clamp(-0.7, 0.7).exp(),
                        e.position - center,
                        viewport,
                    );
                    cx.notify();
                }
                cx.stop_propagation();
            }))
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                if let Some(p) = &mut s.preview
                    && let Some(origin) = p.drag
                {
                    if e.dragging() {
                        p.pan = e.position - origin;
                        p.pan = p.limit(viewport);
                    } else {
                        p.drag = None;
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    if let Some(p) = &mut s.preview {
                        p.drag = None;
                    }
                    cx.notify();
                }),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .id("image-backdrop")
                    .on_click(cx.listener(Self::dismiss_image)),
            )
            .when_some(preview.current(), |root, image| {
                root.child(
                    div()
                        .absolute()
                        .id("preview-pan")
                        .debug_selector(|| "image-preview-content".into())
                        .left((viewport.width - width) * 0.5 + pan.x)
                        .top((viewport.height - height) * 0.5 + pan.y)
                        .w(width)
                        .h(height)
                        .cursor_grab()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                                if let Some(p) = &mut s.preview {
                                    p.drag = Some(e.position - pan);
                                }
                                cx.stop_propagation();
                            }),
                        )
                        .child(
                            picture(image.clone(), None, self.lang, cx.weak_entity())
                                .aspect_ratio(width / height)
                                .size_full(),
                        ),
                )
            })
            .when_some(preview.placeholder(self, cx), |root, panel| {
                root.child(panel)
            })
            .child(self.image_controls(preview, viewport, cx))
            .child(close)
    }

    fn image_controls(&self, preview: &Preview, viewport: Size<Pixels>, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let button = |id: &'static str, key: Key, label: String, action: &'static str| {
            t.icon_button(
                id,
                self.lang.get(key),
                div().text_size(px(16.)).child(label),
            )
            .debug_selector(move || id.into())
            .h(px(30.))
            .min_w(px(32.))
            .px_1()
            .on_click(cx.listener(move |s, _, _, cx| {
                s.preview_action(action, viewport, cx);
                cx.stop_propagation();
                cx.notify();
            }))
        };
        let count = preview.count();
        div()
            .absolute()
            .bottom(px(20.))
            .w_full()
            .flex()
            .justify_center()
            .child(
                ui::bar()
                    .id("image-controls")
                    .occlude()
                    .rounded_full()
                    .p_1()
                    .bg(rgb(t.page))
                    .text_color(rgb(t.ink))
                    .text_size(px(13.))
                    .border_1()
                    .border_color(rgb(t.line))
                    .shadow_md()
                    .gap_1()
                    .when(count > 1, |b| {
                        b.child(button(
                            "previous-image",
                            Key::PreviousImage,
                            "←".into(),
                            "left",
                        ))
                        .child(format!("{} / {}", preview.index + 1, count))
                        .child(button(
                            "next-image",
                            Key::NextImage,
                            "→".into(),
                            "right",
                        ))
                    })
                    .when(preview.current().is_some(), |b| {
                        b.child(button("zoom-out", Key::ShrinkImage, "−".into(), "-"))
                            .child(
                                button(
                                    "reset-image",
                                    Key::ResetImage,
                                    format!("{:.0}%", preview.zoom * 100.),
                                    "0",
                                )
                                .w(px(68.)),
                            )
                            .child(button("zoom-in", Key::EnlargeImage, "+".into(), "+"))
                    }),
            )
    }

    fn preview_action(&mut self, key: &str, viewport: Size<Pixels>, cx: &mut Context<Self>) {
        let Some(p) = &mut self.preview else { return };
        match key {
            "left" | "right" if p.count() > 1 => {
                p.switch(if key == "left" { -1 } else { 1 });
                self.load_row_image(false, cx);
            }
            _ if p.current().is_none() => {}
            "+" | "=" => p.scale(1.25, Point::default(), viewport),
            "-" => p.scale(0.8, Point::default(), viewport),
            "0" => p.switch(0),
            _ => {}
        }
    }

    fn dismiss_image(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.preview = None;
        cx.stop_propagation();
        cx.notify();
    }

    pub(in crate::desktop) fn image_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let k = &e.keystroke;
        if self.text_preview.is_some() {
            self.text_preview_key(e, cx);
            cx.stop_propagation();
        } else if self.preview.is_some() {
            if k.key == "escape" {
                self.preview = None;
            } else {
                self.preview_action(&k.key, w.viewport_size(), cx);
            }
            cx.notify();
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
