use oven_agent::{CancellationToken, Selection, Tool, ToolOutcome, TurnContext};
use oven_llm::ModelId;
use oven_mem::{INVALID_ID, MemoryRoots, MemoryStore, USER_SCOPE_UNAVAILABLE};
use oven_proto::{AgentMode, TurnId};
use serde_json::json;

use super::*;
use crate::core::memory::{DESCRIPTION_LABEL, KIND_LABEL};

fn turn() -> TurnContext {
    TurnContext::new(
        TurnId::next(),
        CancellationToken::new(),
        Selection::new(AgentMode::Agent, ModelId::new("default"), None),
    )
}

async fn store(user: bool) -> (tempdir::TempDir, LuaTool) {
    let tmp = tempdir::TempDir::new("memory-read-tool").unwrap();
    let workspace = tmp.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let user_root = user.then(|| tmp.path().join("user"));
    let loaded = MemoryStore::load(MemoryRoots {
        workspace,
        user: user_root,
    })
    .await;
    (tmp, note("memory_read", std::sync::Arc::new(loaded)))
}

#[tokio::test]
async fn returns_a_body_edited_after_the_store_loaded() {
    let (tmp, tool) = store(false).await;
    let path = tmp.path().join("workspace").join("proxy-requires-http2.md");
    std::fs::write(
        &path,
        "---\nkind: fact\ndescription: proxy fact\n---\n\nfirst body\n",
    )
    .unwrap();
    std::fs::write(
        &path,
        "---\nkind: fact\ndescription: proxy fact\n---\n\nedited body\n",
    )
    .unwrap();
    let ToolOutcome { output: out, .. } = tool
        .run(
            &json!({"scope": "workspace", "id": "proxy-requires-http2"}),
            &turn(),
        )
        .await
        .unwrap();
    assert!(out.contains(&format!("{KIND_LABEL}: fact\n")));
    assert!(out.contains(&format!("{DESCRIPTION_LABEL}: proxy fact\n")));
    assert!(out.contains("edited body\n"));
    assert!(!out.contains("first body"));
}

#[tokio::test]
async fn rejects_an_invalid_id_before_reading() {
    let (tmp, tool) = store(false).await;
    let err = tool
        .run(&json!({"scope": "workspace", "id": "../x"}), &turn())
        .await
        .unwrap_err();
    assert_eq!(err.message, INVALID_ID);
    assert!(!tmp.path().join("x.md").exists());
}

#[tokio::test]
async fn user_scope_unavailable_is_a_tool_error() {
    let (_tmp, tool) = store(false).await;
    let err = tool
        .run(&json!({"scope": "user", "id": "shared-id"}), &turn())
        .await
        .unwrap_err();
    assert_eq!(err.message, USER_SCOPE_UNAVAILABLE);
}
