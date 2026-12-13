use async_trait::async_trait;
use oven_agent::{Tool, ToolCaps, ToolOutcome, TurnContext};
use oven_mem::{MemoryKind, MemoryScope, MemoryStore};
use oven_proto::{AgentError, ToolPermission, ToolView};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

pub struct MemorySearchTool(pub Arc<MemoryStore>);

#[derive(Deserialize)]
struct Query {
    #[serde(default)]
    query: String,
    #[serde(default)]
    tags: Vec<String>,
    status: Option<String>,
    scope: Option<MemoryScope>,
    kind: Option<MemoryKind>,
    limit: Option<usize>,
}

#[async_trait]
impl Tool for MemorySearchTool {
    fn name(&self) -> &str {
        "memory_search"
    }
    fn description(&self) -> &'static str {
        "Find saved memories including those outside the catalog. Supply query terms, tags or status. All terms and tags must match. Draft and deprecated results are historical. Read hits with memory_read."
    }
    fn caps(&self) -> ToolCaps {
        ToolCaps {
            permission: ToolPermission::Read,
            ..Default::default()
        }
    }
    fn schema(&self) -> Arc<Value> {
        Arc::new(json!({
            "type":"object","properties":{
                "tags":{"type":"array","items":{"type":"string","minLength":1},"minItems":1},
                "status":{"type":"string","enum":["stable","draft","deprecated"]},
                "query":{"type":"string","minLength":1},
                "scope":super::scope_property(),
                "kind":{"type":"string","enum":["fact","preference"]},
                "limit":{"type":"integer","minimum":1,"maximum":20}
            }
        }))
    }
    fn view(&self, input: &Value) -> ToolView {
        super::view::memory_view("Searched memories", input)
    }
    async fn run(&self, args: &Value, _cx: &TurnContext) -> Result<ToolOutcome, AgentError> {
        let q: Query =
            serde_json::from_value(args.clone()).map_err(|e| AgentError::from(e.to_string()))?;
        let limit = q.limit.unwrap_or(5);
        if (q.query.trim().is_empty() && q.tags.is_empty() && q.status.is_none())
            || q.tags.iter().any(|tag| tag.trim().is_empty())
            || !matches!(
                q.status.as_deref(),
                None | Some("stable" | "draft" | "deprecated")
            )
            || !(1..=20).contains(&limit)
        {
            return Err(AgentError::from(
                "memory_search requires a query, tags or valid status and limit 1–20",
            ));
        }
        let hits = self
            .0
            .search_filtered(
                &q.query,
                q.scope,
                q.kind,
                &q.tags,
                q.status.as_deref(),
                limit,
            )
            .await;
        if hits.is_empty() {
            return Ok("No matching memories".to_owned().into());
        }
        Ok(hits
            .iter()
            .map(|e| {
                format!(
                    "{}/{} ({}, {}) {}{}",
                    e.scope,
                    e.id,
                    e.kind.as_str(),
                    e.metadata.status(),
                    e.description,
                    e.metadata
                        .superseded_by
                        .as_ref()
                        .map(|s| format!(" → {s}"))
                        .unwrap_or_default()
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
            .into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oven_agent::{CancellationToken, Selection};
    use oven_llm::ModelId;
    use oven_proto::{AgentMode, TurnId};
    #[tokio::test]
    async fn memory_search_filters_and_bounds_results() {
        let tmp = tempdir::TempDir::new("search").unwrap();
        for name in ["a", "b"] {
            std::fs::write(
                tmp.path().join(format!("{name}.md")),
                "---\ntype: fact\ntags: [rust, Build]\ndescription: Cargo\n---\n\n离线测试",
            )
            .unwrap();
        }
        let store = MemoryStore::load(oven_mem::MemoryRoots {
            workspace: tmp.path().to_owned(),
            user: None,
        })
        .await;
        let tool = MemorySearchTool(Arc::new(store));
        let cx = TurnContext::new(
            TurnId::next(),
            CancellationToken::new(),
            Selection::new(AgentMode::Ask, ModelId::new("default"), None),
        );
        let out = tool
            .run(
                &json!({"query":"cargo 测试","scope":"workspace","kind":"fact","limit":1}),
                &cx,
            )
            .await
            .unwrap()
            .output;
        assert!(out.starts_with("workspace/"));
        assert_eq!(out.lines().count(), 1);
        let tagged = tool
            .run(&json!({"tags":["RUST","build"]}), &cx)
            .await
            .unwrap()
            .output;
        assert_eq!(tagged.lines().count(), 2);
        assert_eq!(
            tool.run(&json!({"tags":["rust","absent"]}), &cx)
                .await
                .unwrap()
                .output,
            "No matching memories"
        );
        for args in [
            json!({"query":"cargo","scope":"user"}),
            json!({"query":"cargo","kind":"preference"}),
        ] {
            assert_eq!(
                tool.run(&args, &cx).await.unwrap().output,
                "No matching memories"
            );
        }
        for args in [json!({"query":" "}), json!({"query":"a","limit":21})] {
            assert!(tool.run(&args, &cx).await.is_err());
        }
    }
}
