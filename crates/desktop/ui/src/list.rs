use super::*;

impl Theme {
    pub fn focused_row(self, row: Stateful<Div>) -> Stateful<Div> {
        row.bg(rgb(self.selected))
            .border_1()
            .border_color(rgb(self.focus))
    }

    pub fn choice_row(self, row: Stateful<Div>, selected: bool) -> Stateful<Div> {
        row.aria_selected(selected)
            .when(selected, |b| b.bg(rgb(self.selected)))
    }

    pub fn menu_item(
        self,
        id: impl Into<ElementId>,
        selected: bool,
        focused: bool,
    ) -> Stateful<Div> {
        let row = self
            .base_control(id, if selected { self.selected } else { self.hover })
            .justify_start()
            .min_w_0()
            .px_2()
            .border_1()
            .border_color(transparent_black());
        self.choice_row(row, selected)
            .when(focused, |b| self.focused_row(b))
    }

    pub fn menu_option(
        self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        selected: bool,
        focused: bool,
    ) -> Stateful<Div> {
        let label = label.into();
        self.menu_item(id, selected, focused)
            .aria_label(label.clone())
            .child(self.row_label(label).flex_1())
            .child(self.menu_check(selected))
    }

    pub fn menu_check(self, selected: bool) -> Div {
        div().size(px(16.)).flex_shrink_0().when(selected, |slot| {
            slot.child(Icon::Check.tinted(16., self.ink))
        })
    }

    pub fn empty_state(self, icon: Svg, message: &'static str) -> Div {
        column()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_2()
            .child(icon)
            .child(self.muted(message).text_center())
    }
}

pub fn panel_error(id: &'static str, message: impl IntoElement) -> ScrollArea {
    div().id(id).scrollable().child(message)
}
