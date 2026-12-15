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
    let tool = note(
        "memory_list",
        Arc::new(
            MemoryStore::load(oven_mem::MemoryRoots {
                workspace,
                user: Some(user),
            })
            .await,
        ),
    );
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
        page.contains("workspace/rust/a") && page.contains("offset 1") && !page.contains("body")
    );
    for (args, expected) in [
        (
            json!({"scope":"workspace","path":"missing"}),
            "No current memories in this topic",
        ),
        (
            json!({"scope":"workspace","path":"rust","offset":2}),
            "No current memories on this page",
        ),
    ] {
        assert_eq!(tool.run(&args, &cx).await.unwrap().output, expected);
    }
    for args in [
        json!({"scope":"user","limit":31}),
        json!({"scope":"user","path":"../"}),
        json!({"path":"rust"}),
    ] {
        assert!(tool.run(&args, &cx).await.is_err());
    }
}
