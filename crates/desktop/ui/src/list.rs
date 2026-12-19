use super::*;

impl Theme {
    pub fn focused_row(self, row: Stateful<Div>) -> Stateful<Div> {
        row.bg(rgb(self.selected))
            .border_1()
            .border_color(rgb(self.focus))
    }

    pub fn choice_row(self, row: Stateful<Div>, selected: bool) -> Stateful<Div> {
        row.aria_selected(selected).when(selected, |b| {
            b.bg(rgb(self.bubble)).text_color(rgb(self.accent))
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

pub fn panel_error(id: &'static str, message: impl IntoElement) -> Stateful<Div> {
    div().id(id).overflow_y_scroll().child(message)
}
