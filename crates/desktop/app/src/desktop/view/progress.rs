use super::*;
use oven_app::TodoStatus;

impl Desktop {
    pub(super) fn checklist(&self, chat: &Chat) -> Stateful<Div> {
        let t = self.theme;
        let items = &chat.frame.levels.todos.items;
        let rows = items.iter().map(|item| {
            let (label, color) = match item.status {
                TodoStatus::Completed => (Key::TodoDone, t.good),
                TodoStatus::InProgress => (Key::TodoActive, t.accent),
                TodoStatus::Pending => (Key::TodoPending, t.muted),
                TodoStatus::Cancelled => (Key::TodoCancelled, t.muted),
            };
            bar()
                .items_start()
                .child(t.muted(self.t(label)).w(px(84.)).text_color(rgb(color)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.))
                        .child(item.content.clone()),
                )
        });
        column()
            .id("checklist-items")
            .overflow_y_scroll()
            .gap_1()
            .px_3()
            .children(rows)
    }
}
