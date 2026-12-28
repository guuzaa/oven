use oven_app::{AgentEvent, AppEvent, AppEventKind, AppLevels, TodoList, TodoStatus};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::list::truncate_str;
use crate::core::theme;

const MAX_HEIGHT: u16 = 6;

/// Read-only checklist of the current session TODO list.
pub struct TodosWidget {
    list: TodoList,
}

impl TodosWidget {
    pub fn new(list: TodoList) -> Self {
        Self { list }
    }

    pub fn height(&self) -> u16 {
        if self.list.is_empty() {
            0
        } else {
            u16::try_from(self.list.items.len())
                .unwrap_or(u16::MAX)
                .min(MAX_HEIGHT)
        }
    }

    /// The driver's checklist as the turn writes it.
    pub fn on_event(&mut self, ev: &AppEvent) {
        if let AppEventKind::Agent(env) = &ev.kind
            && let AgentEvent::TodosChanged { todos } = &env.event
        {
            self.list.clone_from(todos);
        }
    }

    /// Between turns the app's checklist is the truth, which is how a rewind
    /// or `/clear` reaches the widget. While a turn runs it writes its own,
    /// and the snapshot lags behind until the turn ends.
    pub fn sync(&mut self, levels: &AppLevels) {
        if levels.phase.is_idle() && self.list != levels.todos {
            self.list.clone_from(&levels.todos);
        }
    }

    pub fn draw(&self, f: &mut Frame<'_>, area: Rect) {
        if self.list.is_empty() || area.height == 0 {
            return;
        }
        let width = area.width as usize;
        let n = (area.height as usize).min(self.list.items.len());
        let lines: Vec<Line> = self.list.items[..n]
            .iter()
            .map(|item| item_line(item.status, &item.content, width))
            .collect();
        f.render_widget(Paragraph::new(lines), area);
    }
}

fn item_line(status: TodoStatus, content: &str, width: usize) -> Line<'static> {
    let (mark, style) = match status {
        TodoStatus::Pending => ("[ ] ", Style::default()),
        TodoStatus::InProgress => ("[~] ", theme::accent()),
        TodoStatus::Completed => ("[x] ", theme::dim()),
        TodoStatus::Cancelled => ("[-] ", theme::dim()),
    };
    let first = content.lines().next().unwrap_or("");
    let preview = truncate_str(first, width.saturating_sub(mark.len()));
    Line::from(vec![
        Span::styled(mark.to_string(), style),
        Span::styled(preview, style),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::component::idle_levels;
    use oven_app::{AppPhase, TodoItem, TurnId};

    fn item(id: &str, content: &str, status: TodoStatus) -> TodoItem {
        TodoItem {
            id: id.into(),
            content: content.into(),
            status,
        }
    }

    fn list(items: Vec<TodoItem>) -> TodoList {
        TodoList { items }
    }

    fn sample() -> TodoList {
        list(vec![
            item("a", "pending task", TodoStatus::Pending),
            item("b", "active task", TodoStatus::InProgress),
            item("c", "done task", TodoStatus::Completed),
        ])
    }

    fn written(items: Vec<TodoItem>) -> AppEvent {
        crate::core::component::app_event(AgentEvent::TodosChanged {
            todos: TodoList { items },
        })
    }

    fn synced(widget: &mut TodosWidget, items: Vec<TodoItem>) {
        widget.sync(&AppLevels {
            todos: TodoList { items },
            ..idle_levels()
        });
    }

    fn render(widget: &TodosWidget) -> String {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let h = widget.height().max(1);
        let backend = TestBackend::new(40, h);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| {
                widget.draw(f, f.area());
            })
            .unwrap();
        let buf = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..h {
            for x in 0..40 {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn empty_list_has_zero_height() {
        let widget = TodosWidget::new(TodoList::default());
        assert_eq!(widget.height(), 0);
    }

    #[test]
    fn finished_list_stays_visible() {
        let widget = TodosWidget::new(list(vec![
            item("a", "done", TodoStatus::Completed),
            item("b", "dropped", TodoStatus::Cancelled),
        ]));
        assert_eq!(widget.height(), 2);
    }

    #[test]
    fn non_empty_renders_checklist_marks() {
        let widget = TodosWidget::new(sample());
        assert_eq!(widget.height(), 3);
        let row = render(&widget);
        assert!(row.contains("[ ]"), "pending mark missing: {row:?}");
        assert!(row.contains("[~]"), "in_progress mark missing: {row:?}");
        assert!(row.contains("[x]"), "completed mark missing: {row:?}");
        assert!(row.contains("pending task"), "{row:?}");
        assert!(row.contains("active task"), "{row:?}");
        assert!(row.contains("done task"), "{row:?}");
    }

    #[test]
    fn todo_updated_empty_hides_widget() {
        let mut widget = TodosWidget::new(sample());
        assert_eq!(widget.height(), 3);
        widget.on_event(&written(Vec::new()));
        assert_eq!(widget.height(), 0);
    }

    #[test]
    fn todo_updated_replaces_list() {
        let mut widget = TodosWidget::new(sample());
        widget.on_event(&written(vec![item(
            "n",
            "next task",
            TodoStatus::InProgress,
        )]));
        assert_eq!(widget.height(), 1);
        let row = render(&widget);
        assert!(row.contains("[~]"), "{row:?}");
        assert!(row.contains("next task"), "{row:?}");
        assert!(!row.contains("pending task"), "{row:?}");
        assert!(!row.contains("[ ]"), "{row:?}");
        assert!(!row.contains("[x]"), "{row:?}");
    }

    #[test]
    fn history_cleared_hides_widget() {
        let mut widget = TodosWidget::new(sample());
        synced(&mut widget, Vec::new());
        assert_eq!(widget.height(), 0);
    }

    #[test]
    fn a_running_turn_keeps_its_own_checklist() {
        let mut widget = TodosWidget::new(TodoList::default());
        widget.on_event(&written(vec![item("n", "next task", TodoStatus::Pending)]));
        widget.sync(&AppLevels {
            permissions: Default::default(),
            phase: AppPhase::Running {
                turn_id: TurnId::next(),
            },
            ..idle_levels()
        });
        assert_eq!(widget.height(), 1, "the snapshot lags behind the turn");
    }

    #[test]
    fn resume_snapshot_shows_list_without_event() {
        let mut widget = TodosWidget::new(TodoList::default());
        synced(&mut widget, sample().items);
        assert_eq!(widget.height(), 3);
        let row = render(&widget);
        assert!(row.contains("[ ]"));
        assert!(row.contains("[~]"));
        assert!(row.contains("[x]"));
    }

    #[test]
    fn height_caps_at_six() {
        let items = (0..10)
            .map(|i| item(&format!("t{i}"), &format!("task {i}"), TodoStatus::Pending))
            .collect();
        let widget = TodosWidget::new(list(items));
        assert_eq!(widget.height(), 6);
    }

    #[test]
    fn cancelled_uses_dash_mark() {
        let widget = TodosWidget::new(list(vec![item("x", "dropped", TodoStatus::Cancelled)]));
        let row = render(&widget);
        assert!(row.contains("[-]"), "{row:?}");
        assert!(row.contains("dropped"), "{row:?}");
    }
}
