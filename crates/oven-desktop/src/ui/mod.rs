//! Stateless visual primitives shared by all desktop screens.
mod icon;
pub mod input;
mod theme;
use gpui::{prelude::*, *};
pub use icon::Icon;
use input::Field;
pub use theme::Theme;

pub const HEADER: f32 = 56.;
pub const CONTENT: f32 = 768.;
pub const CONTROL: f32 = 34.;
pub const LABEL: f32 = 13.;
pub const BODY: f32 = 15.;
pub const RADIUS: f32 = 8.;
pub const PANEL_RADIUS: f32 = 12.;

pub fn reveal<E: Styled + IntoElement + 'static>(element: E, id: &'static str) -> impl IntoElement {
    element.with_animation(
        id,
        Animation::new(std::time::Duration::from_millis(140)),
        |el, delta| el.opacity(0.65 + 0.35 * delta),
    )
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
    pub fn control(self, id: impl Into<ElementId>) -> Stateful<Div> {
        self.base_control(id, self.hover)
    }
    pub fn base_control(self, id: impl Into<ElementId>, hover: u32) -> Stateful<Div> {
        bar()
            .id(id)
            .role(Role::Button)
            .cursor_pointer()
            .justify_center()
            .h(px(CONTROL))
            .rounded(px(RADIUS))
            .text_size(px(LABEL))
            .hover(move |b| b.bg(rgb(hover)))
            .active(|b| b.opacity(0.8))
    }
    pub fn button(
        self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        primary: bool,
    ) -> Stateful<Div> {
        let label = label.into();
        self.base_control(id, if primary { self.pressed } else { self.hover })
            .aria_label(label.clone())
            .px_3()
            .when(primary, |b| {
                b.bg(rgb(self.primary))
                    .text_color(rgb(self.page))
                    .font_weight(FontWeight::MEDIUM)
            })
            .child(div().min_w_0().truncate().child(label))
    }
    pub fn nav(
        self,
        id: impl Into<ElementId>,
        icon: Icon,
        label: impl Into<SharedString>,
    ) -> Stateful<Div> {
        let label = label.into();
        self.control(id)
            .aria_label(label.clone())
            .justify_start()
            .px_2()
            .gap_3()
            .child(icon.draw(17.).text_color(rgb(self.muted)))
            .child(div().flex_1().min_w_0().truncate().child(label))
    }
    pub fn field(self, field: &Entity<Field>, w: &Window, cx: &App) -> Div {
        div()
            .bg(rgb(self.page))
            .border_1()
            .border_color(rgb(if field.read(cx).focus.is_focused(w) {
                self.focus
            } else {
                self.line
            }))
            .rounded(px(RADIUS))
            .p_2()
            .px_3()
            .child(field.clone())
    }
}

pub fn popup(position: Point<Pixels>, content: Div, t: Theme) -> AnyElement {
    deferred(
        anchored()
            .position_mode(AnchoredPositionMode::Window)
            .position(position)
            .snap_to_window_with_margin(px(RADIUS))
            .child(
                content
                    .w(px(232.))
                    .p_1()
                    .rounded(px(RADIUS))
                    .bg(rgb(t.page))
                    .text_color(rgb(t.ink))
                    .border_1()
                    .border_color(rgb(t.line))
                    .shadow_lg()
                    .occlude(),
            ),
    )
    .with_priority(3)
    .into_any_element()
}
