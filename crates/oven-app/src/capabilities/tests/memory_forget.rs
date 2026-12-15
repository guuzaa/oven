use oven_agent::{CancellationToken, Selection, Tool, TurnContext};
use oven_llm::ModelId;
use oven_mem::{MemoryRoots, MemoryStore, NOT_FOUND};
use oven_proto::{AgentMode, TurnId};
use serde_json::json;

use super::*;

fn turn() -> TurnContext {
    TurnContext::new(
        TurnId::next(),
        CancellationToken::new(),
        Selection::new(AgentMode::Agent, ModelId::new("default"), None),
    )
}

async fn loaded(tmp: &tempdir::TempDir) -> std::sync::Arc<MemoryStore> {
    std::sync::Arc::new(
        MemoryStore::load(MemoryRoots {
            workspace: tmp.path().join("workspace"),
            user: None,
        })
        .await,
    )
}

#[tokio::test]
async fn unknown_id_fails() {
    let tmp = tempdir::TempDir::new("memory-forget-tool").unwrap();
    let tool = note("memory_forget", loaded(&tmp).await);
    let err = tool
        .run(&json!({"scope": "workspace", "id": "missing"}), &turn())
        .await
        .unwrap_err();
    assert_eq!(err.message, format!("{NOT_FOUND}: workspace/missing"));
}

#[tokio::test]
async fn deletes_the_file() {
    let tmp = tempdir::TempDir::new("memory-forget-ok").unwrap();
    let workspace = tmp.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let path = workspace.join("proxy-requires-http2.md");
    std::fs::write(
        &path,
        "---\nkind: fact\ndescription: proxy fact\n---\n\nbody\n",
    )
    .unwrap();
    let store = MemoryStore::load(MemoryRoots {
        workspace: workspace.clone(),
        user: None,
    })
    .await;
    let tool = note("memory_forget", std::sync::Arc::new(store));
    let out = tool
        .run(
            &json!({"scope": "workspace", "id": "proxy-requires-http2"}),
            &turn(),
        )
        .await
        .unwrap();
    assert_eq!(out.output, "forgot memory workspace/proxy-requires-http2");
    assert!(!path.exists());
}
