//! How a tool call renders when only its name and input survive, e.g. when
//! replaying a saved session: the app's own tools and the built-in ones.

use oven_proto::ToolView;
use oven_proto::{APPLY_EDITS, PTC_TOOL};
use serde_json::{Value, json};
use std::sync::Arc;

const MAX_TITLE_CHARS: usize = 72;

pub(crate) fn activity_schema(mut schema: Arc<Value>) -> Arc<Value> {
    Arc::make_mut(&mut schema)["properties"]["activity_title"] = json!({
        "type": "string",
        "description": "Brief intent in the user's language (verb + object).",
        "maxLength": MAX_TITLE_CHARS
    });
    schema
}

pub(super) fn activity_view(mut view: ToolView, input: &Value) -> ToolView {
    if let Some(raw) = input["activity_title"].as_str() {
        let mut title = String::new();
        for ch in raw.trim().chars().take(MAX_TITLE_CHARS) {
            if ch.is_whitespace() || ch.is_control() {
                if !title.is_empty() && !title.ends_with(' ') {
                    title.push(' ');
                }
            } else {
                title.push(ch);
            }
        }
        if title.ends_with(' ') {
            title.pop();
        }
        if !title.is_empty() && !title.eq_ignore_ascii_case("PTC") {
            view.activity_title = Some(Arc::new(title));
        }
    }
    view
}

pub fn present_tool(name: &str, input: &Value) -> ToolView {
    let (name, input) = match (name, input["name"].as_str()) {
        ("tool_invoke", Some(target)) => (target, &input["arguments"]),
        _ => (name, input),
    };
    let view = match name {
        APPLY_EDITS => ToolView::named(format!(
            "Apply edits · {}",
            input["proposal"].as_str().unwrap_or_default()
        )),
        PTC_TOOL => ToolView {
            detail: input["code"].as_str().map(str::to_owned),
            ..ToolView::named("Run script")
        },
        "browser" => ToolView::named(format!(
            "browser {}",
            input["action"].as_str().unwrap_or_default()
        )),
        _ => return super::js::present(name, input, false),
    };
    activity_view(view, input)
}

#[cfg(test)]
mod tests {
    use super::super::compat::*;
    use super::*;
    use serde_json::json;

    #[test]
    fn activity_titles_are_bounded_and_never_replace_the_operation() {
        let args = json!({"command":"cargo test", "activity_title":"  检查\n  API\t变更  "});
        let call = present_tool("bash", &args);
        assert_eq!(call.summary, "Ran cargo test");
        assert_eq!(call.activity_title(), Some("检查 API 变更"));
        assert_eq!(
            present_tool("tool_invoke", &json!({"name":"bash", "arguments":args})),
            call
        );
        let input = json!({"code":"return 42", "activity_title":"测".repeat(100)});
        let program = present_tool(PTC_TOOL, &input);
        assert_eq!(
            program.activity_title.unwrap().chars().count(),
            MAX_TITLE_CHARS
        );
        assert_eq!(program.detail.as_deref(), Some("return 42"));
        for title in [json!(null), json!(42), json!("  \n"), json!("PTC")] {
            let fallback = present_tool(PTC_TOOL, &json!({"activity_title":title}));
            assert_eq!(fallback, ToolView::named("Run script"));
        }
    }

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
