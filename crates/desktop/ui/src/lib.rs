//! Stateless visual primitives shared by all desktop screens.
mod button;
mod form;
pub mod i18n;
mod scroll;
pub use scroll::{
    ScrollArea, Scrollable, Scrollbar, horizontal_scrollbar, list_with_scrollbar, scroll_list_by,
};
mod session;
pub mod workbench;
pub use session::{sidebar, sidebar_width};
mod list;
mod marquee;
mod overlay;
mod theme;
pub use form::labeled_field;
use gpui::{prelude::*, *};
pub use list::panel_error;
pub use marquee::MarqueeText;
pub use oven_icons::{Icon, Icons};
pub use overlay::{backdrop, modal_backdrop, overlay, popup};
pub use theme::{Preset, Theme};

pub const HEADER: f32 = if cfg!(windows) { 46. } else { 56. };
pub const READING_WIDTH: f32 = 752.;
// Transcript and composer each have 24 px horizontal padding on both sides.
pub const CONTENT: f32 = READING_WIDTH + 48.;
pub const CONTROL: f32 = 34.;
pub const LABEL: f32 = 13.;
pub const BODY: f32 = 14.;
pub const RADIUS: f32 = 8.;
pub const PANEL_RADIUS: f32 = 12.;
// Critically damped, settles within 0.1% in about 230 ms.
pub const PANEL_SPRING: SpringConfig = SpringConfig::new(1600., 80., 1.);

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
            .debug_selector(|| "hint".into())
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

/// Give named controls and rows the same test selector as their GPUI identity.
/// A more specific debug_selector can still override it.
pub fn named(row: Div, id: impl Into<ElementId>) -> Stateful<Div> {
    let id = id.into();
    row.debug_selector(|| id.to_string()).id(id)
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
    fn muted_text(self) -> Div {
        div().text_size(px(12.)).text_color(rgb(self.muted))
    }

    pub fn muted(self, label: impl Into<SharedString>) -> Div {
        self.muted_text().child(label.into())
    }

    #[track_caller]
    pub fn muted_marquee(self, label: impl Into<SharedString>) -> Div {
        self.muted_text().child(self.marquee(label))
    }

    #[track_caller]
    pub fn row_label(self, label: impl Into<SharedString>) -> Div {
        div().min_w_0().truncate().child(self.marquee(label))
    }

    pub fn shortcut(self, label: impl Into<SharedString>) -> Div {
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
