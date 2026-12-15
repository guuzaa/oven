use oven_agent::{CancellationToken, Selection, Tool, ToolOutcome, TurnContext};
use oven_llm::ModelId;
use oven_mem::{MemoryId, MemoryRoots, MemoryScope, MemoryStore};
use oven_proto::{AgentMode, SESSION_FORMAT_VERSION, TurnId};
use serde_json::json;

use crate::core::session::{Session, SessionStore};

use super::*;

const SESSION: &str = "01J8Z";

fn turn() -> TurnContext {
    TurnContext::new(
        TurnId::next(),
        CancellationToken::new(),
        Selection::new(AgentMode::Agent, ModelId::new("default"), None),
    )
}

async fn tool(source: Option<&str>) -> (tempdir::TempDir, LuaTool) {
    let tmp = tempdir::TempDir::new("memory-write-tool").unwrap();
    let workspace = tmp.path().join("workspace");
    let loaded = MemoryStore::load(MemoryRoots {
        workspace,
        user: None,
    })
    .await;
    let sessions = match source {
        Some(id) => {
            let dir = tmp.path().join("sessions");
            let session = Session::open(&dir, id).await.unwrap();
            Some(SessionStore::new(
                session,
                tmp.path(),
                true,
                SESSION_FORMAT_VERSION,
            ))
        }
        None => None,
    };
    (
        tmp,
        notes("memory_write", std::sync::Arc::new(loaded), sessions),
    )
}

fn args(description: &str) -> serde_json::Value {
    json!({
        "scope": "workspace",
        "id": "proxy-requires-http2",
        "kind": "fact",
        "description": description,
        "body": "use http2\n",
    })
}

#[tokio::test]
async fn reports_created_and_persists_source() {
    let (tmp, tool) = tool(Some(SESSION)).await;
    let ToolOutcome { output: out, .. } = tool.run(&args("proxy fact"), &turn()).await.unwrap();
    assert_eq!(out, "created memory workspace/proxy-requires-http2");
    let store = MemoryStore::load(MemoryRoots {
        workspace: tmp.path().join("workspace"),
        user: None,
    })
    .await;
    let memory = store
        .read(
            MemoryScope::Workspace,
            &MemoryId::new("proxy-requires-http2").unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(memory.source.as_deref(), Some(SESSION));
}

#[tokio::test]
async fn reports_replaced_with_the_previous_description() {
    let (_tmp, tool) = tool(None).await;
    tool.run(&args("first fact"), &turn()).await.unwrap();
    let ToolOutcome { output: out, .. } = tool.run(&args("revised fact"), &turn()).await.unwrap();
    assert_eq!(
        out,
        "replaced memory workspace/proxy-requires-http2; previous description: \"first fact\""
    );
}
