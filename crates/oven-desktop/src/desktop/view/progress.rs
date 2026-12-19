use super::*;
use oven_app::TodoStatus;

impl Desktop {
    pub(super) fn progress(&self, chat: &Chat, cx: &Context<Self>) -> Option<Div> {
        let frame = &chat.frame;
        let items = &frame.levels.todos.items;
        let running = frame.levels.phase.is_active();
        if !running && items.is_empty() {
            return None;
        }
        let t = self.theme;
        let mut summary = bar().min_w_0();
        if !items.is_empty() {
            let done = items
                .iter()
                .filter(|i| i.status == TodoStatus::Completed)
                .count();
            let total = items
                .iter()
                .filter(|i| i.status != TodoStatus::Cancelled)
                .count();
            let label = if total == 0 {
                self.t(Key::TodoCancelled).to_owned()
            } else {
                format!("{}  {done}/{total}", self.t(Key::Checklist))
            };
            summary = summary.child(
                self.action("checklist", label, false, cx, |c, _| {
                    c.todos_open = !c.todos_open;
                })
                .aria_expanded(chat.todos_open)
                .h(px(26.))
                .bg(rgb(t.faint))
                .child(
                    if chat.todos_open {
                        Icon::Up
                    } else {
                        Icon::Down
                    }
                    .draw(14.),
                ),
            );
        }
        let current = items.iter().find(|i| i.status == TodoStatus::InProgress);
        let status = if running {
            Activity::status(frame, self.lang)
        } else {
            String::new()
        };
        let text = match current {
            Some(item) if !chat.todos_open && !frame.recovering => {
                let title = item.content.lines().next().unwrap_or_default();
                if running {
                    format!("{status} · {title}")
                } else {
                    title.to_owned()
                }
            }
            _ => status,
        };
        if running {
            summary = summary.child(self.answer_dots());
        }
        summary = summary.child(t.muted(text).flex_1().min_w_0().truncate());
        if !items.is_empty() {
            summary = summary.child(
                t.icon_button(
                    "show-tasks",
                    self.t(Key::Checklist),
                    Icon::RightPanel.draw(15.),
                )
                .w(px(26.))
                .h(px(26.))
                .on_click(cx.listener(|s, _, w, cx| s.select_tool(Some(Tool::Tasks), w, cx))),
            );
        }
        let mut progress = column().gap_1().child(summary);
        if chat.todos_open && !items.is_empty() {
            progress = progress.child(self.checklist(chat).max_h(px(112.)));
        }
        Some(progress)
    }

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
