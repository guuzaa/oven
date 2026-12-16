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
    let tool = note("memory_search", Arc::new(store));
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
