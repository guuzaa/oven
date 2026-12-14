//! Stateless visual primitives shared by all desktop screens.
mod icon;
pub mod input;
mod theme;
use gpui::{prelude::*, *};
pub use icon::Icon;
use input::Field;
pub use theme::Theme;

pub fn column() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}
pub fn bar() -> Div {
    div().flex().items_center().gap_2().flex_shrink_0()
}
pub fn heading(label: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(24.))
        .line_height(px(32.))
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
            .rounded(px(5.))
            .border_1()
            .border_color(rgb(self.line))
            .bg(rgb(self.faint))
    }
    pub fn control(self, id: impl Into<ElementId>) -> Stateful<Div> {
        self.base_control(id, self.hover)
    }
    fn base_control(self, id: impl Into<ElementId>, hover: u32) -> Stateful<Div> {
        bar()
            .id(id)
            .role(Role::Button)
            .cursor_pointer()
            .justify_center()
            .h(px(34.))
            .rounded(px(8.))
            .text_size(px(13.))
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
                self.accent
            } else {
                self.line
            }))
            .rounded_lg()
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
            .snap_to_window_with_margin(px(8.))
            .child(
                content
                    .w(px(182.))
                    .p_1()
                    .rounded_lg()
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
