use super::*;
use oven_app::TodoStatus;

impl Desktop {
    pub(super) fn checklist(
        &self,
        session: &Session,
        glass: &std::rc::Rc<glass::Glass>,
    ) -> Stateful<Div> {
        let t = self.theme;
        let items = &session.frame.levels.todos.items;
        let rows = items.iter().enumerate().map(|(i, item)| {
            let (label, color) = match item.status {
                TodoStatus::Completed => (Key::TodoDone, t.good),
                TodoStatus::InProgress => (Key::TodoActive, t.accent),
                TodoStatus::Pending => (Key::TodoPending, t.muted),
                TodoStatus::Cancelled => (Key::TodoCancelled, t.muted),
            };
            bar()
                .debug_selector(move || format!("checklist-item-{i}"))
                .items_start()
                .child(
                    div()
                        .text_size(px(12.))
                        .w(px(84.))
                        .text_color(rgb(color))
                        .child(glass::Text(StyledText::new(self.t(label)), glass.clone())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.))
                        .child(glass::Text(
                            StyledText::new(item.content.clone()),
                            glass.clone(),
                        )),
                )
        });
        column()
            .id("checklist-items")
            .debug_selector(|| "checklist-items".into())
            .overflow_y_scroll()
            .pt(px(ui::HEADER + 12.))
            .pb_3()
            .gap_1()
            .px_3()
            .children(rows)
    }
}
