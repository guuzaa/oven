use super::*;

impl Theme {
    pub fn control(self, id: impl Into<ElementId>) -> Stateful<Div> {
        self.base_control(id, self.hover)
    }
    pub fn icon_button(
        self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        icon: impl IntoElement,
    ) -> Stateful<Div> {
        let label = label.into();
        self.control(id)
            .aria_label(label.clone())
            .tooltip(hint(self, label))
            .child(icon)
    }

    pub fn panel_toggle(
        self,
        selector: &'static str,
        label: impl Into<SharedString>,
        icon: Icon,
        open: bool,
    ) -> Stateful<Div> {
        self.icon_button(selector, label, icon.draw(18.).text_color(rgb(self.muted)))
            .debug_selector(move || selector.into())
            .aria_expanded(open)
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
            .child(div().min_w_0().truncate().child(self.marquee(label)))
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
            .child(icon.draw(16.).text_color(rgb(self.ink)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(self.marquee(label)),
            )
    }
}
