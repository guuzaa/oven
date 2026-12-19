use super::*;

pub fn overlay() -> Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .p_6()
}

pub fn backdrop(color: u32) -> Div {
    div()
        .absolute()
        .inset_0()
        .child(div().absolute().inset_0().with_animation(
            "backdrop-enter",
            entrance(),
            move |el, delta| el.bg(rgba(color).opacity(delta)),
        ))
}

impl Theme {
    pub fn modal_surface(self) -> Div {
        column().w_full().bg(rgb(self.page)).shadow_lg()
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
                    .occlude()
                    .with_animation("popup-enter", entrance(), |el, t| el.opacity(0.6 + 0.4 * t)),
            ),
    )
    .with_priority(3)
    .into_any_element()
}
