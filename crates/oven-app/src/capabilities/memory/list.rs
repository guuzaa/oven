use std::sync::Arc;

use async_trait::async_trait;
use oven_agent::{Tool, ToolCaps, ToolOutcome, TurnContext};
use oven_mem::{MemoryScope, MemoryStore};
use oven_proto::{AgentError, ToolPermission, ToolView};
use serde::Deserialize;
use serde_json::{Value, json};

pub struct MemoryListTool(pub Arc<MemoryStore>);

#[derive(Deserialize)]
struct Page {
    scope: MemoryScope,
    #[serde(default)]
    path: String,
    #[serde(default)]
    offset: usize,
    limit: Option<usize>,
}

#[async_trait]
impl Tool for MemoryListTool {
    fn name(&self) -> &str {
        "memory_list"
    }

    fn description(&self) -> &'static str {
        "Browse a topic one level at a time. Lists immediate subtopics with recursive counts and current note summaries. Read a selected note with memory_read."
    }

    fn caps(&self) -> ToolCaps {
        ToolCaps {
            permission: ToolPermission::Read,
            ..Default::default()
        }
    }

    fn schema(&self) -> Arc<Value> {
        Arc::new(json!({
            "type":"object",
            "properties":{
                "scope":super::scope_property(),
                "path":{"type":"string","description":"Topic path within the scope, e.g. rust or rust/ci. Omit for root."},
                "offset":{"type":"integer","minimum":0,"default":0},
                "limit":{"type":"integer","minimum":1,"maximum":30,"default":20}
            },
            "required":["scope"]
        }))
    }

    fn view(&self, input: &Value) -> ToolView {
        super::view::memory_view("Listed memories", input)
    }

    async fn run(&self, args: &Value, _cx: &TurnContext) -> Result<ToolOutcome, AgentError> {
        let page: Page =
            serde_json::from_value(args.clone()).map_err(|e| AgentError::from(e.to_string()))?;
        let limit = page.limit.unwrap_or(20);
        if !(1..=30).contains(&limit) {
            return Err(AgentError::from("memory_list requires limit 1–30"));
        }
        let output = self
            .0
            .list_topic(page.scope, &page.path, page.offset, limit)
            .map_err(|e| AgentError::from(e.to_string()))?;
        Ok(output.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oven_agent::{CancellationToken, Selection};
    use oven_llm::ModelId;
    use oven_proto::{AgentMode, TurnId};
    #[tokio::test]
    async fn memory_list_is_read_only_scoped_and_paginated() {
        let tmp = tempdir::TempDir::new("list").unwrap();
        let workspace = tmp.path().join("workspace");
        let user = tmp.path().join("user");
        for root in [&workspace, &user] {
            std::fs::create_dir_all(root.join("rust")).unwrap();
            for id in ["a", "b"] {
                let text = format!(
                    "---\ntype: fact\ndescription: {} note\n---\n\nbody",
                    root.file_name().unwrap().to_string_lossy()
                );
                std::fs::write(root.join(format!("rust/{id}.md")), text).unwrap();
            }
        }
        let tool = MemoryListTool(Arc::new(
            MemoryStore::load(oven_mem::MemoryRoots {
                workspace,
                user: Some(user),
            })
            .await,
        ));
        let cx = TurnContext::new(
            TurnId::next(),
            CancellationToken::new(),
            Selection::new(AgentMode::Ask, ModelId::new("default"), None),
        );
        assert_eq!(tool.caps().permission, ToolPermission::Read);
        let root = tool
            .run(&json!({"scope":"user"}), &cx)
            .await
            .unwrap()
            .output;
        assert!(root.contains("user/rust/ (2 memories)") && !root.contains("workspace"));
        let page = tool
            .run(&json!({"scope":"workspace","path":"rust","limit":1}), &cx)
            .await
            .unwrap()
            .output;
        assert!(
            page.contains("workspace/rust/a")
                && page.contains("offset 1")
                && !page.contains("body")
        );
        for args in [
            json!({"scope":"user","limit":31}),
            json!({"scope":"user","path":"../"}),
            json!({"path":"rust"}),
        ] {
            assert!(tool.run(&args, &cx).await.is_err());
        }
    }
}
