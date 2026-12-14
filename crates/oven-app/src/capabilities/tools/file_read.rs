use std::fmt::Write;
use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Value, json};

use super::{file_path_schema, labeled, numbered, require_str, resolve_within};
use oven_agent::{Tool, ToolOutcome, TurnContext};
use oven_proto::AgentError;
use oven_proto::ToolView;

pub struct FileReadTool {
    root: PathBuf,
}

impl FileReadTool {
    pub const NAME: &'static str = "file_read";
    pub const VERB: &'static str = "Read";

    pub fn view_input(input: &Value) -> ToolView {
        labeled(Self::VERB, input, "path")
    }

    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

#[async_trait]
impl Tool for FileReadTool {
    fn allow_plugin_read(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        Self::NAME
    }
    fn view(&self, input: &Value) -> ToolView {
        Self::view_input(input)
    }
    fn description(&self) -> &'static str {
        "Read a UTF-8 text file. Returns selected source lines with their 1-based \
         line numbers in the format `<line>:<content>`, along with the file path \
         and returned line range. Optionally restrict the range with `offset` and `limit`."
    }
    fn schema(&self) -> Arc<Value> {
        Arc::new(json!({
            "type": "object",
            "properties": {
                "path": file_path_schema(),
                "offset": { "type": "integer", "description": "1-based first line to read. Defaults to 1." },
                "limit": { "type": "integer", "description": "Maximum number of lines to read. Defaults to all." }
            },
            "required": ["path"]
        }))
    }
    async fn run(&self, args: &Value, _cx: &TurnContext) -> Result<ToolOutcome, AgentError> {
        let path_str = require_str(args, "path", Self::NAME)?;
        let path = resolve_within(&self.root, path_str)?;
        if !path.is_file() {
            return Err(AgentError::from(format!("not a file: {}", path.display())));
        }
        let content = tokio::fs::read_to_string(&path)
            .await
            .map_err(|e| AgentError::from(format!("read {}: {}", path.display(), e)))?;

        let offset = args
            .get("offset")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(1);
        let limit = args.get("limit").and_then(serde_json::Value::as_i64);

        let lines: Vec<&str> = content.split_inclusive('\n').collect();
        let total = lines.len();
        let start = offset
            .max(1)
            .try_into()
            .map_or(0, |offset: usize| offset.saturating_sub(1).min(total));
        let end = match limit
            .filter(|n| *n > 0)
            .and_then(|n| usize::try_from(n).ok())
        {
            Some(n) => start.saturating_add(n).min(total),
            None => total,
        };
        let range = if start < end {
            format!("{}-{}", start + 1, end)
        } else {
            "empty".to_string()
        };
        let mut output = format!("file: {path_str}\nlines: {range}\n");
        if start >= end || content.is_empty() {
            return Ok(output.into());
        }

        output.push('\n');
        for (index, line) in lines[start..end].iter().enumerate() {
            let _ = write!(output, "{}", numbered(start + index + 1, line));
        }
        Ok(output.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::tools::test_context;
    use serde_json::json;

    fn tmp_dir() -> tempdir::TempDir {
        tempdir::TempDir::new("oven-test").unwrap()
    }

    #[tokio::test]
    async fn tools_reject_path_escape() {
        let tmp = tmp_dir();
        let read = FileReadTool::new(tmp.path());
        let err = read
            .run(&json!({"path": "../etc/passwd"}), &test_context())
            .await
            .unwrap_err();
        assert!(err.message.contains("escapes root"));
    }

    #[tokio::test]
    async fn reads_line_range() {
        let tmp = tmp_dir();
        let path = tmp.path().join("r.txt");
        std::fs::write(&path, "l1\nl2\nl3\nl4\n").unwrap();
        let read = FileReadTool::new(tmp.path());
        let ToolOutcome { output: out, .. } = read
            .run(
                &json!({"path": "r.txt", "offset": 2, "limit": 2}),
                &test_context(),
            )
            .await
            .unwrap();
        assert_eq!(out, "file: r.txt\nlines: 2-3\n\n2:l2\n3:l3\n");
    }

    #[tokio::test]
    async fn offset_beyond_end_returns_empty() {
        let tmp = tmp_dir();
        let path = tmp.path().join("r.txt");
        std::fs::write(&path, "l1\nl2\n").unwrap();
        let read = FileReadTool::new(tmp.path());
        let ToolOutcome { output: out, .. } = read
            .run(
                &json!({"path": "r.txt", "offset": 99, "limit": 5}),
                &test_context(),
            )
            .await
            .unwrap();
        assert_eq!(out, "file: r.txt\nlines: empty\n");
    }

    #[tokio::test]
    async fn full_read_is_unchanged() {
        let tmp = tmp_dir();
        let path = tmp.path().join("r.txt");
        std::fs::write(&path, "one\ntwo").unwrap();
        let read = FileReadTool::new(tmp.path());
        let ToolOutcome { output: out, .. } = read
            .run(&json!({"path": "r.txt"}), &test_context())
            .await
            .unwrap();
        assert_eq!(out, "file: r.txt\nlines: 1-2\n\n1:one\n2:two");
    }

    #[tokio::test]
    async fn offset_without_limit_reads_to_end() {
        let tmp = tmp_dir();
        let path = tmp.path().join("r.txt");
        std::fs::write(&path, "l1\nl2\nl3\nl4\n").unwrap();
        let read = FileReadTool::new(tmp.path());
        let ToolOutcome { output: out, .. } = read
            .run(&json!({"path": "r.txt", "offset": 2}), &test_context())
            .await
            .unwrap();
        assert_eq!(out, "file: r.txt\nlines: 2-4\n\n2:l2\n3:l3\n4:l4\n");
    }
}
