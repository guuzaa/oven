use oven_app::present_tool;
use oven_llm::{ContentBlock, Message, Role};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowKind {
    User,
    Assistant,
    Stopped,
    Tool(String),
}
#[derive(Clone)]
pub struct Row {
    pub kind: RowKind,
    pub body: String,
    pub failed: bool,
}
impl Row {
    pub fn new(kind: RowKind, body: impl Into<String>) -> Self {
        Self {
            kind,
            body: body.into(),
            failed: false,
        }
    }
}
/// Chunk before publishing so an expanded file only shapes visible lines.
#[derive(Clone, Default)]
pub struct FileChange {
    pub path: String,
    pub edits: usize,
    pub added: usize,
    pub removed: usize,
    pub chunks: Vec<String>,
}

impl FileChange {
    pub(crate) fn append(&mut self, diff: &str) {
        self.edits += 1;
        let mut chunk = String::new();
        for (i, line) in diff.lines().enumerate() {
            if i > 0 && i % 48 == 0 {
                self.chunks.push(std::mem::take(&mut chunk));
            }
            self.added += usize::from(line.starts_with('+'));
            self.removed += usize::from(line.starts_with('-'));
            if !chunk.is_empty() {
                chunk.push('\n');
            }
            chunk.push_str(line);
        }
        if !chunk.is_empty() {
            self.chunks.push(chunk);
        }
    }
}

#[derive(Clone, Default)]
pub struct History {
    // Cloning the list to append the pending input must not copy tool bodies.
    pub rows: Vec<Arc<Row>>,
    pub files: Arc<Vec<FileChange>>,
}
#[derive(Default)]
pub(super) struct HistoryCache {
    messages: Vec<Arc<Message>>,
    history: Arc<History>,
    unmatched_calls: bool,
}

impl HistoryCache {
    pub fn snapshot(&self) -> Arc<History> {
        self.history.clone()
    }

    pub fn project(&mut self, messages: &[Arc<Message>]) -> Arc<History> {
        let prefix = self.messages.len();
        let extends = messages.len() >= prefix
            && self
                .messages
                .iter()
                .zip(messages)
                .all(|(a, b)| Arc::ptr_eq(a, b));
        if extends && messages.len() == prefix {
            return self.snapshot();
        }
        // A result may refer to a call in a previous batch. Replay that case,
        // as well as rewinds and compactions, with a complete call map.
        let start = if extends && !self.unmatched_calls {
            prefix
        } else {
            self.history = Arc::default();
            self.messages.clear();
            0
        };
        self.messages.extend_from_slice(&messages[start..]);
        self.unmatched_calls = Arc::make_mut(&mut self.history).append(&messages[start..]);
        self.snapshot()
    }
}
impl History {
    fn append(&mut self, messages: &[Arc<Message>]) -> bool {
        let mut calls = std::collections::HashMap::new();
        for msg in messages {
            if msg.role == Role::System {
                continue;
            }
            for block in &msg.content {
                match block {
                    ContentBlock::Text { text } if !text.is_empty() => {
                        self.rows.push(Arc::new(Row::new(
                            if msg.role == Role::User {
                                RowKind::User
                            } else {
                                RowKind::Assistant
                            },
                            text,
                        )))
                    }
                    ContentBlock::ToolUse(call) => {
                        let view = present_tool(call.name(), call.input());
                        calls.insert(call.id(), (call, view));
                    }
                    ContentBlock::ToolResult {
                        tool_use_id,
                        content,
                        is_error,
                    } => {
                        let output = content
                            .iter()
                            .filter_map(|b| {
                                if let ContentBlock::Text { text } = b {
                                    Some(text.as_str())
                                } else {
                                    None
                                }
                            })
                            .collect::<Vec<_>>()
                            .join("\n");
                        let mut row = Row::new(RowKind::Tool(String::new()), output);
                        row.failed = *is_error;
                        if let Some((call, view)) = calls.remove(tool_use_id.as_str()) {
                            row.kind = RowKind::Tool(view.summary);
                            if matches!(call.name(), "file_edit" | "file_write")
                                && !is_error
                                && let Some(path) = call.input()["path"].as_str()
                                && let Some(diff) = view.detail
                            {
                                let files = Arc::make_mut(&mut self.files);
                                let index = files
                                    .iter()
                                    .position(|file| file.path == path)
                                    .unwrap_or_else(|| {
                                        files.push(FileChange {
                                            path: path.into(),
                                            ..Default::default()
                                        });
                                        files.len() - 1
                                    });
                                files[index].append(&diff);
                            }
                        }
                        self.rows.push(Arc::new(row));
                    }
                    _ => {}
                }
            }
        }
        !calls.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_reuses_rows_and_replacement_or_rewind_rebuilds() {
        let mut cache = HistoryCache::default();
        let mut messages = vec![Arc::new(Message::user_text("first"))];
        let first = cache.project(&messages);
        assert!(Arc::ptr_eq(&first, &cache.project(&messages)));
        messages.push(Arc::new(Message::assistant_text("second")));
        let next = cache.project(&messages);
        assert!(Arc::ptr_eq(&first.rows[0], &next.rows[0]));
        assert!(Arc::ptr_eq(&first.files, &next.files));
        assert_eq!(first.rows.len(), 1);
        assert_eq!(next.rows.len(), 2);
        messages[0] = Arc::new(Message::user_text("changed"));
        assert_eq!(cache.project(&messages).rows[0].body, "changed");
        assert_eq!(cache.project(&messages[..1]).rows.len(), 1);
        assert!(cache.project(&[]).rows.is_empty());
    }

    #[test]
    fn result_in_next_batch_keeps_tool_label_and_diff() {
        let mut cache = HistoryCache::default();
        let call = ContentBlock::tool_use(
            "edit",
            "file_edit",
            serde_json::json!({
                "path": "a.rs", "edit": [{"old_string":"a", "new_string":"b"}]
            }),
        );
        let mut messages = vec![Arc::new(Message::assistant(vec![call]))];
        let before = cache.project(&messages);
        messages.push(Arc::new(Message::tool_result("edit", "ok", false)));
        let after = cache.project(&messages);
        assert!(matches!(&after.rows[0].kind, RowKind::Tool(label) if !label.is_empty()));
        assert!(before.files.is_empty());
        assert_eq!(after.files[0].path, "a.rs");
        assert_eq!(after.files[0].edits, 1);
    }
}
