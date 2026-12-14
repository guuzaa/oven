use super::{ChatId, Context, Desktop, Key, Locale};
use crate::model::{History, RowKind};
use oven_app::{TodoItem, TodoStatus};
use std::fmt::Write;

fn excerpt(text: &str, limit: usize) -> String {
    let mut chars = text.chars();
    let mut result: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        result.push('…');
    }
    result
}

// Only include completed conversation records. Never copy private reasoning,
// tool output, unsent drafts or image data into another model's prompt.
fn draft(
    history: &History,
    todos: &[TodoItem],
    session: &str,
    model: &str,
    lang: Locale,
) -> String {
    let t = |key| lang.get(key);
    let mut text = format!("{} · {session} · {model}\n", t(Key::Handoff));
    let requests: Vec<_> = history
        .rows
        .iter()
        .filter(|r| matches!(r.kind, RowKind::User | RowKind::Reply))
        .collect();
    let _ = writeln!(text, "\n{}", t(Key::HandoffRequests));
    for (i, row) in requests.iter().enumerate() {
        if i != 0 && i < requests.len().saturating_sub(5) {
            if i == 1 {
                text.push_str("…\n");
            }
            continue;
        }
        let _ = writeln!(text, "- {}", excerpt(&row.body, 1200));
    }
    if let Some(last) = history
        .rows
        .iter()
        .rev()
        .find(|r| r.kind == RowKind::Assistant)
    {
        let _ = writeln!(
            text,
            "\n{}\n{}",
            t(Key::HandoffReply),
            excerpt(&last.body, 3000)
        );
    }
    if !history.files.is_empty() {
        let _ = writeln!(text, "\n{}", t(Key::Changes));
        for file in history.files.iter().take(30) {
            let _ = writeln!(
                text,
                "- {} (+{} −{}, {} {})",
                excerpt(&file.path, 160),
                file.added,
                file.removed,
                file.failures,
                t(Key::HandoffFailures)
            );
        }
        if history.files.len() > 30 {
            text.push_str("…\n");
        }
    }
    for item in todos {
        let status = match item.status {
            TodoStatus::Completed => Key::TodoDone,
            TodoStatus::InProgress => Key::TodoActive,
            TodoStatus::Pending => Key::TodoPending,
            TodoStatus::Cancelled => Key::TodoCancelled,
        };
        let _ = writeln!(text, "- [{}] {}", t(status), item.content);
    }
    let _ = writeln!(text, "\n{}", t(Key::HandoffVerify));
    text
}

impl Desktop {
    pub(super) fn handoff(&mut self, id: ChatId, cx: &mut Context<Self>) {
        self.session_menu = None;
        let Some(c) = self.chats.get(&id).filter(|c| c.idle()) else {
            return;
        };
        let Some(session) = &c.frame.levels.session.id else {
            return;
        };
        let text = draft(
            &c.frame.history,
            &c.frame.levels.todos.items,
            session,
            &c.frame.levels.model,
            self.lang,
        );
        self.open_with_draft(
            c.root.clone(),
            None,
            Some(super::branch::Draft {
                text,
                images: vec![],
            }),
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Row;
    use std::sync::Arc;
    #[test]
    fn handoff_limits_context_and_excludes_internal_rows() {
        let mut h = History::default();
        for i in 0..10 {
            h.rows
                .push(Arc::new(Row::new(RowKind::User, format!("request-{i}"))));
        }
        h.rows
            .push(Arc::new(Row::new(RowKind::Thinking(None), "internal")));
        h.rows.push(Arc::new(Row::new(
            RowKind::Tool("test".into()),
            "raw output",
        )));
        h.rows
            .push(Arc::new(Row::new(RowKind::Assistant, "结果".repeat(5000))));
        let text = draft(
            &h,
            &[TodoItem {
                id: "1".into(),
                content: "verify packaging".into(),
                status: TodoStatus::Pending,
            }],
            "source",
            "provider/model",
            Locale::En,
        );
        for expected in [
            "request-0",
            "request-9",
            "verify packaging",
            "source",
            "provider/model",
            "结果…",
        ] {
            assert!(text.contains(expected));
        }
        for excluded in ["internal", "raw output", "request-2"] {
            assert!(!text.contains(excluded));
        }
    }
}
