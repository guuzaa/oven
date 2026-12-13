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
    pub fn control(self, id: impl Into<ElementId>) -> Stateful<Div> {
        self.base_control(id, self.hover)
    }
    fn base_control(self, id: impl Into<ElementId>, hover: u32) -> Stateful<Div> {
        bar()
            .id(id)
            .cursor_pointer()
            .justify_center()
            .h(px(32.))
            .rounded(px(9.))
            .text_size(px(13.))
            .hover(move |b| b.bg(rgb(hover)))
    }
    pub fn button(
        self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        primary: bool,
    ) -> Stateful<Div> {
        self.base_control(id, if primary { self.pressed } else { self.hover })
            .px_3()
            .when(primary, |b| {
                b.bg(rgb(self.primary))
                    .text_color(rgb(0xffffff))
                    .font_weight(FontWeight::MEDIUM)
            })
            .child(label.into())
    }
    pub fn nav(
        self,
        id: impl Into<ElementId>,
        icon: Icon,
        label: impl Into<SharedString>,
    ) -> Stateful<Div> {
        self.control(id)
            .justify_start()
            .px_2()
            .gap_3()
            .child(icon.draw(17.))
            .child(div().flex_1().min_w_0().truncate().child(label.into()))
    }
    pub fn field(self, field: &Entity<Field>) -> Div {
        div()
            .bg(rgb(self.page))
            .border_1()
            .border_color(rgb(self.line))
            .rounded_lg()
            .p_2()
            .px_3()
            .child(field.clone())
    }
}
