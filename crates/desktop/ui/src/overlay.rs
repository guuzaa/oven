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

pub fn modal_backdrop() -> Div {
    backdrop(0x00000055).occlude()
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
    fn bordered(self, radius: f32) -> Div {
        column()
            .rounded(px(radius))
            .border_1()
            .border_color(rgb(self.line))
    }

    pub fn card(self) -> Div {
        self.bordered(RADIUS)
    }

    pub fn panel(self) -> Div {
        self.bordered(PANEL_RADIUS).bg(rgb(self.page))
    }

    pub fn hint_panel(self) -> Div {
        self.panel()
            .p_3()
            .gap_1()
            .shadow_lg()
            .text_size(px(LABEL))
            .line_height(px(19.))
            .text_color(rgb(self.ink))
    }

    pub fn modal_surface(self) -> Div {
        self.panel().w_full().shadow_lg().occlude()
    }

    pub fn menu_surface(self, content: Div) -> Div {
        content
            .p_1()
            .rounded(px(PANEL_RADIUS))
            .bg(rgb(self.page))
            .border_1()
            .border_color(rgb(self.line))
            .shadow_md()
            .text_color(rgb(self.ink))
            .text_size(px(LABEL))
            .occlude()
    }
}

pub fn popup(position: Point<Pixels>, content: Div, t: Theme) -> AnyElement {
    deferred(
        anchored()
            .position_mode(AnchoredPositionMode::Window)
            .position(position)
            .snap_to_window_with_margin(px(RADIUS))
            .child(t.menu_surface(content).w(px(232.)).with_animation(
                "popup-enter",
                entrance(),
                |el, t| el.opacity(0.6 + 0.4 * t),
            )),
    )
    .with_priority(3)
    .into_any_element()
}
