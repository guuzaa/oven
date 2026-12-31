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
        self.icon_button(selector, label, icon.tinted(18., self.muted))
            .aria_expanded(open)
    }

    pub fn base_control(self, id: impl Into<ElementId>, hover: u32) -> Stateful<Div> {
        named(bar(), id)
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
            .child(self.row_label(label))
    }

    pub fn segmented(self) -> Div {
        bar()
            .p(px(3.))
            .gap_0()
            .rounded(px(PANEL_RADIUS))
            .bg(rgb(self.faint))
    }

    pub fn segment_control(self, id: impl Into<ElementId>, selected: bool) -> Stateful<Div> {
        let active = self.selected_segment();
        self.base_control(id, if selected { active } else { self.hover })
            .aria_selected(selected)
            .h(px(CONTROL - 6.))
            .text_color(rgb(if selected { self.ink } else { self.muted }))
            .when(selected, |b| b.bg(rgb(active)).shadow_sm())
    }

    pub fn segment(
        self,
        id: impl Into<ElementId>,
        label: &'static str,
        selected: bool,
    ) -> Stateful<Div> {
        self.segment_control(id, selected)
            .aria_label(label)
            .px(px(10.))
            .child(self.row_label(label))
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
            .child(icon.tinted(16., self.ink))
            .child(self.row_label(label).flex_1())
    }
}
