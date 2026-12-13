use oven_app::{AppState, present_tool};
use oven_llm::{ContentBlock, Role};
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
#[derive(Default)]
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

#[derive(Default)]
pub struct History {
    // Cloning the list to append the pending input must not copy tool bodies.
    pub rows: Vec<Arc<Row>>,
    pub files: Arc<Vec<FileChange>>,
}
impl History {
    pub fn read(state: &AppState) -> Self {
        let mut result = Self::default();
        let mut files: Vec<FileChange> = vec![];
        let mut calls = std::collections::HashMap::new();
        for msg in &state.history {
            if msg.role == Role::System {
                continue;
            }
            for block in &msg.content {
                match block {
                    ContentBlock::Text { text } if !text.is_empty() => {
                        result.rows.push(Arc::new(Row::new(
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
                        result.rows.push(Arc::new(row));
                    }
                    _ => {}
                }
            }
        }
        result.files = Arc::new(files);
        result
    }
}
