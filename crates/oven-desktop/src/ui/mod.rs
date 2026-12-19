//! Stateless visual primitives shared by all desktop screens.
mod button;
mod form;
pub mod input;
mod list;
mod overlay;
mod theme;
pub use form::labeled_field;
use gpui::{prelude::*, *};
pub use list::panel_error;
pub use oven_icons::{Icon, Icons};
pub use overlay::{backdrop, overlay, popup};
pub use theme::Theme;

pub const HEADER: f32 = 56.;
pub const CONTENT: f32 = 880.;
pub const CONTROL: f32 = 34.;
pub const LABEL: f32 = 13.;
pub const BODY: f32 = 15.;
pub const RADIUS: f32 = 8.;
pub const PANEL_RADIUS: f32 = 12.;
// Critically damped, settles within 0.1% in about 230 ms.
pub const PANEL_SPRING: SpringConfig = SpringConfig::new(1600., 80., 1.);

// Run alongside native window creation. Resolving the default family
// doesn't populate the platform's shaping and fallback caches for CJK.
pub fn prewarm_text(text: &TextSystem, lang: crate::i18n::Locale) {
    use crate::i18n::Key;
    let normal = TextStyle::default().font();
    let fonts = [FontWeight::NORMAL, FontWeight::MEDIUM, FontWeight::SEMIBOLD].map(|weight| Font {
        weight,
        ..normal.clone()
    });
    text.prewarm_fonts(&fonts);
    let samples = [
        (Key::StartHint, 12.),
        (Key::Preferences, 14.),
        (Key::Start, 20.),
    ];
    for (font, (label, size)) in fonts.iter().zip(samples) {
        if let Some(ch) = lang.get(label).chars().next() {
            text.layout_width(text.resolve_font(font), px(size), ch);
        }
    }
}

fn entrance() -> Animation {
    Animation::new(std::time::Duration::from_millis(150)).with_easing(|t| 1. - (1. - t).powi(3))
}

pub fn reveal<E: Styled + IntoElement + 'static>(element: E, id: &'static str) -> impl IntoElement {
    element.with_animation(id, entrance(), |el, delta| {
        el.relative()
            .top(px(5. * (1. - delta)))
            .opacity(0.65 + 0.35 * delta)
    })
}

// Keep the content at constant opacity so GPUI can replay its layout
// and paint commands throughout the transition.
pub fn fade_overlay(id: &'static str, color: u32, radius: f32) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .with_animation(id, entrance(), move |el, delta| {
            el.bg(rgb(color).opacity(0.35 * (1. - delta)))
        })
}

struct Hint(Theme, SharedString);
impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded(px(RADIUS))
            .px_3()
            .py_1()
            .shadow_sm()
            .max_w(px(440.))
            .bg(rgb(self.0.ink))
            .text_color(rgb(self.0.page))
            .text_size(px(12.))
            .child(self.1.clone())
    }
}
pub fn hint(t: Theme, text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |_, cx| cx.new(|_| Hint(t, text.clone())).into()
}

pub fn drag_titlebar(event: &MouseDownEvent, w: &mut Window, _: &mut App) {
    if cfg!(target_os = "macos") {
        if event.click_count == 2 {
            w.zoom_window();
        } else {
            w.start_window_move();
        }
    }
}

pub fn column() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}
pub fn bar() -> Div {
    div().flex().items_center().gap_2().flex_shrink_0()
}
pub fn heading(label: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(20.))
        .line_height(px(28.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(label.into())
}
impl Theme {
    pub fn muted(self, label: impl Into<SharedString>) -> Div {
        div()
            .text_size(px(12.))
            .text_color(rgb(self.muted))
            .child(label.into())
    }
    pub fn shortcut(self, label: &'static str) -> Div {
        self.muted(label)
            .flex_shrink_0()
            .px_1()
            .line_height(px(18.))
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(self.line))
            .bg(rgb(self.faint))
    }
}
