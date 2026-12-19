use super::*;

pub fn labeled_field(label: impl IntoElement, field: Div) -> Div {
    column().gap_1().child(label).child(field)
}

impl Theme {
    pub fn field<T: Render + Focusable>(self, field: &Entity<T>, w: &Window, cx: &App) -> Div {
        div()
            .bg(rgb(self.page))
            .border_1()
            .border_color(rgb(if field.read(cx).focus_handle(cx).is_focused(w) {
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
