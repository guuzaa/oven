//! How a tool call renders when only its name and input survive, e.g. when
//! replaying a saved session: the app's own tools and the built-in ones.

use oven_proto::ToolView;
use oven_proto::{APPLY_EDITS, PTC_TOOL};
use serde_json::Value;

pub fn present_tool(name: &str, input: &Value) -> ToolView {
    if name == APPLY_EDITS {
        return ToolView::named(format!(
            "Apply edits · {}",
            input["proposal"].as_str().unwrap_or_default()
        ));
    }
    if name == PTC_TOOL {
        return ToolView {
            detail: input["code"].as_str().map(str::to_owned),
            ..ToolView::named("PTC · JavaScript")
        };
    }
    super::js::present(name, input, false)
}

#[cfg(test)]
mod tests {
    use super::super::compat::*;
    use super::*;
    use serde_json::json;

    #[test]
    fn present_tool_uses_command_and_path() {
        assert_eq!(
            present_tool(BashTool::NAME, &json!({ "command": "ls -la" })).summary,
            format!("{} ls -la", BashTool::VERB)
        );
        assert_eq!(
            present_tool(FileReadTool::NAME, &json!({ "path": "src/main.rs" })).summary,
            format!("{} src/main.rs", FileReadTool::VERB)
        );
        let edit = present_tool(
            FileEditTool::NAME,
            &json!({
                "path": "src/main.rs",
                "edit": [{ "old_string": "old", "new_string": "new" }]
            }),
        );
        assert_eq!(edit.summary, format!("{} src/main.rs", FileEditTool::VERB));
        assert_eq!(edit.detail.as_deref(), Some("- old\n+ new"));
        assert!(edit.collapse);
        assert_eq!(
            present_tool(
                FileWriteTool::NAME,
                &json!({ "path": "out.txt", "content": "new content" })
            )
            .summary,
            format!("{} out.txt", FileWriteTool::VERB)
        );
        assert_eq!(
            present_tool(
                FileWriteTool::NAME,
                &json!({ "path": "out.txt", "content": "new content" })
            )
            .detail
            .as_deref(),
            Some("+ new content")
        );
        assert!(
            present_tool(
                FileWriteTool::NAME,
                &json!({ "path": "out.txt", "content": "new content" })
            )
            .collapse
        );
        assert_eq!(
            present_tool(GrepTool::NAME, &json!({ "pattern": "foo" })).summary,
            format!("{} foo", GrepTool::VERB)
        );
        assert_eq!(
            present_tool(
                WebFetchTool::NAME,
                &json!({ "url": "https://example.com/docs" })
            )
            .summary,
            format!("{} https://example.com/docs", WebFetchTool::VERB)
        );
        assert_eq!(
            present_tool(WebFetchTool::NAME, &json!({})).summary,
            WebFetchTool::VERB
        );
        assert_eq!(
            present_tool(
                GlobTool::NAME,
                &json!({ "pattern": "**/*.rs", "path": "src" })
            )
            .summary,
            format!("{} **/*.rs in src", GlobTool::VERB)
        );
        assert_eq!(
            present_tool(BashTool::NAME, &json!({})).summary,
            BashTool::VERB
        );
        let todo = present_tool(
            TodoWriteTool::NAME,
            &json!({ "todos": [{"id": "a", "content": "one", "status": "pending"}] }),
        );
        assert!(!todo.collapse);
        assert_eq!(todo.detail, None);
        assert_eq!(
            todo.summary,
            "todo_write · 1 todos (0 in_progress, 0 completed)"
        );
        assert!(present_tool(TodoWriteTool::NAME, &json!({})).summary == TodoWriteTool::NAME);
        assert!(!present_tool(TodoWriteTool::NAME, &json!({})).collapse);
        assert_eq!(
            present_tool(
                TaskTool::NAME,
                &json!({ "description": "find it", "role": "explore" })
            )
            .summary,
            "Agent explore: find it"
        );
        assert_eq!(
            present_tool(TaskOutputTool::NAME, &json!({ "name": "explore#1" })).summary,
            "Agent status: explore#1"
        );
        assert_eq!(
            present_tool(
                AnswerTool::NAME,
                &json!({ "question": "which database?", "options": [{ "label": "postgres" }] })
            )
            .summary,
            format!("{} which database?", AnswerTool::VERB)
        );
        assert_eq!(
            present_tool(AnswerTool::NAME, &json!({})).summary,
            AnswerTool::VERB
        );
    }
}
