use std::fmt::Write;
use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Value, json};

use super::matching::compile_glob;
use super::{parse_limit, require_str, resolve_within};
use oven_agent::{Tool, ToolOutcome, TurnContext};
use oven_host::walk_dir_stream;
use oven_proto::AgentError;
use oven_proto::ToolView;

pub struct GlobTool {
    root: PathBuf,
    max_results: usize,
}

impl GlobTool {
    pub const NAME: &'static str = "glob";
    pub const VERB: &'static str = "Found";

    pub fn view_input(input: &Value) -> ToolView {
        let Some(pattern) = input.get("pattern").and_then(Value::as_str) else {
            return ToolView::named(Self::VERB);
        };
        let path = input
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|path| !path.is_empty());
        let verb = Self::VERB;
        let summary = match path {
            Some(path) => format!("{verb} {pattern} in {path}"),
            None => format!("{verb} {pattern}"),
        };
        ToolView {
            summary,
            collapse: true,
            detail: None,
        }
    }

    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            max_results: 100,
        }
    }
}

#[async_trait]
impl Tool for GlobTool {
    fn allow_plugin_read(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        Self::NAME
    }
    fn description(&self) -> &'static str {
        "Find files by glob pattern. Patterns support `**` for recursive matches. \
         Results are paths relative to the workspace root, usable directly by \
         file_read/file_edit. Respects .gitignore."
    }
    fn schema(&self) -> Arc<Value> {
        Arc::new(json!({
            "type": "object",
            "properties": {
                "pattern": { "type": "string", "description": "Glob pattern, e.g. \"**/*.rs\" or \"src/**/*.md\"." },
                "path": { "type": "string", "description": "Directory to search within, relative to the workspace root. Defaults to root." },
                "limit": { "type": "integer", "description": "Maximum number of results to return. Defaults to 100." }
            },
            "required": ["pattern"]
        }))
    }
    fn view(&self, input: &Value) -> ToolView {
        Self::view_input(input)
    }
    async fn run(&self, args: &Value, cx: &TurnContext) -> Result<ToolOutcome, AgentError> {
        let pattern = require_str(args, "pattern", Self::NAME)?;
        let matcher = compile_glob(pattern)
            .map_err(|e| AgentError::from(format!("glob: invalid pattern {pattern:?}: {e}")))?;

        let base_str = args
            .get("path")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(".");
        let base = resolve_within(&self.root, base_str)?;
        let is_dir = tokio::fs::metadata(&base)
            .await
            .is_ok_and(|meta| meta.is_dir());
        if !is_dir {
            return Err(AgentError::from(format!(
                "glob: not a directory: {}",
                base.display()
            )));
        }
        let limit = parse_limit(args, self.max_results);

        let mut hits = Vec::new();
        let mut entries = walk_dir_stream(&base);
        while let Some(entry) = entries.recv().await {
            if hits.len() >= limit {
                break;
            }
            if cx.cancellation.is_cancelled() {
                return Err(AgentError::cancelled());
            }
            let entry = entry.map_err(|e| AgentError::from(format!("glob: walk: {e}")))?;
            if entry.is_file()
                && let Ok(rel) = entry.path().strip_prefix(&base)
                && matcher.is_match(rel)
            {
                let full = entry.path().strip_prefix(&self.root).unwrap_or(rel);
                hits.push(full.to_string_lossy().into_owned());
            }
        }
        hits.sort();

        if hits.is_empty() {
            return Ok("(no matches)".into());
        }
        let mut out = hits.join("\n");
        if hits.len() >= limit {
            let _ = write!(out, "\n[truncated at {limit} results]");
        }
        Ok(out.into())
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

    fn write(root: &std::path::Path, rel: &str, content: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    #[cfg(not(target_os = "windows"))]
    #[tokio::test]
    async fn recursive_match() {
        let tmp = tmp_dir();
        let root = tmp.path();
        write(root, "src/lib.rs", "x");
        write(root, "src/main.rs", "x");
        write(root, "README.md", "x");
        let glob = GlobTool::new(root);
        let ToolOutcome { output: out, .. } = glob
            .run(&json!({"pattern": "**/*.rs"}), &test_context())
            .await
            .unwrap();
        assert!(out.contains("src/lib.rs"), "{out}");
        assert!(out.contains("src/main.rs"), "{out}");
        assert!(!out.contains("README.md"), "{out}");
    }

    #[tokio::test]
    async fn respects_gitignore() {
        let tmp = tmp_dir();
        let root = tmp.path();
        write(root, "keep.txt", "x");
        write(root, ".gitignore", "skip.txt\n");
        write(root, "skip.txt", "x");
        write(root, ".github/keep.txt", "x");
        let glob = GlobTool::new(root);
        let ToolOutcome { output: out, .. } = glob
            .run(&json!({"pattern": "**/*.txt"}), &test_context())
            .await
            .unwrap();
        assert!(out.contains("keep.txt"), "{out}");
        #[cfg(windows)]
        assert!(out.contains(r".github\keep.txt"), "{out}");
        #[cfg(not(windows))]
        assert!(out.contains(".github/keep.txt"), "{out}");
        assert!(!out.contains("skip.txt"), "{out}");
    }

    #[tokio::test]
    async fn skips_dot_dirs_without_gitignore() {
        let tmp = tmp_dir();
        let root = tmp.path();
        write(root, "keep.txt", "x");
        write(root, ".hidden/x.txt", "x");
        let glob = GlobTool::new(root);
        let ToolOutcome { output: out, .. } = glob
            .run(&json!({"pattern": "**/*.txt"}), &test_context())
            .await
            .unwrap();
        assert!(out.contains("keep.txt"), "{out}");
        assert!(!out.contains(".hidden"), "{out}");
    }

    #[tokio::test]
    async fn limits_results() {
        let tmp = tmp_dir();
        let root = tmp.path();
        for i in 0..5 {
            write(root, &format!("f{i}.txt"), "x");
        }
        let glob = GlobTool::new(root);
        let ToolOutcome { output: out, .. } = glob
            .run(&json!({"pattern": "**/*.txt", "limit": 2}), &test_context())
            .await
            .unwrap();
        assert!(out.contains("truncated at 2"), "{out}");
        assert_eq!(out.lines().count(), 3);
    }

    #[tokio::test]
    async fn invalid_pattern_errors() {
        let tmp = tmp_dir();
        let glob = GlobTool::new(tmp.path());
        let err = glob
            .run(&json!({"pattern": "["}), &test_context())
            .await
            .unwrap_err();
        assert!(err.message.contains("invalid pattern"), "{}", err.message);
    }

    #[tokio::test]
    async fn rejects_path_escape() {
        let tmp = tmp_dir();
        let glob = GlobTool::new(tmp.path());
        let err = glob
            .run(
                &json!({"pattern": "*.rs", "path": "../etc"}),
                &test_context(),
            )
            .await
            .unwrap_err();
        assert!(err.message.contains("escapes root"), "{}", err.message);
    }
}
