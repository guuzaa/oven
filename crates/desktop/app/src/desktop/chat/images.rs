use crate::desktop::{ChatId, Desktop, Key, Locale};
use crate::ui::{self, Icon};
use gpui::{
    App, Asset, ClickEvent, Context, Div, ElementId, Image, ImageCacheError, ImageFormat, Img,
    KeyDownEvent, ObjectFit, Pixels, RenderImage, Role, Size, Stateful, WeakEntity, Window, div,
    img, prelude::*, px, relative, rgb,
};
use oven_llm::ImageRef;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

pub(in crate::desktop) fn original(image: &ImageRef) -> Result<Image, String> {
    let format = if image.media_type == "image/png" {
        ImageFormat::Png
    } else {
        ImageFormat::Jpeg
    };
    Ok(Image::from_bytes(format, image.read()?.to_vec()))
}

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
            let image = if full {
                original(&image).map_err(anyhow::Error::msg)?
            } else {
                let bytes = image.read().map_err(anyhow::Error::msg)?;
                let thumb = oven_app::images::thumbnail(&bytes, 440).map_err(anyhow::Error::msg)?;
                Image::from_bytes(ImageFormat::Png, thumb)
            };
            Ok(image.to_image_data(renderer)?)
        }
    }
}

fn picture(image: ImageRef, full: bool, lang: Locale) -> Img {
    let source = Picture(image, full);
    img(move |w: &mut Window, cx: &mut App| w.use_asset::<Picture>(&source, cx))
        .object_fit(ObjectFit::Contain)
        .with_fallback(move || div().child(lang.get(Key::ImageMissing)).into_any_element())
}

pub(in crate::desktop) fn image_thumbnail(
    id: impl Into<ElementId>,
    image: ImageRef,
    dimensions: Size<Pixels>,
    lang: Locale,
    chat: ChatId,
    view: WeakEntity<Desktop>,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(lang.get(Key::Image))
        .cursor_pointer()
        .child(
            picture(image.clone(), false, lang)
                .w(dimensions.width)
                .h(dimensions.height),
        )
        .on_click(move |_, _, cx| {
            let _ = view.update(cx, |s, cx| {
                if s.active == Some(chat) {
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
                    .child(picture(image, true, self.lang).size_full()),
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
        if self.preview.is_some() {
            if k.key == "escape" {
                self.preview = None;
                cx.notify();
            }
            cx.stop_propagation();
        }
    }
}
