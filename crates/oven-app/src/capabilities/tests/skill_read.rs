use super::*;
use crate::capabilities::skills::SKILL_FILE;

use serde_json::json;

#[tokio::test]
async fn reads_skill_content_dynamically() {
    let tmp = tempdir::TempDir::new("skill-tool").unwrap();
    let file = tmp.path().join(SKILL_FILE);
    std::fs::write(&file, "full body\n").unwrap();
    let sources = Arc::new(BTreeMap::from([("files".to_string(), file.clone())]));
    let tool = SkillReadTool::new(sources);

    let ToolOutcome { output: out, .. } = tool
        .run(&json!({"skill_id": "files"}), &test_context())
        .await
        .unwrap();
    assert_eq!(out, "full body\n");

    // Content is re-read from disk on every call.
    std::fs::write(&file, "updated body\n").unwrap();
    let ToolOutcome { output: out, .. } = tool
        .run(&json!({"skill_id": "files"}), &test_context())
        .await
        .unwrap();
    assert_eq!(out, "updated body\n");
    std::fs::remove_file(&file).unwrap();
    let err = tool
        .run(&json!({"skill_id": "files"}), &test_context())
        .await
        .unwrap_err();
    assert!(err.message.contains(SKILL_FILE), "{}", err.message);
}

#[tokio::test]
async fn unknown_skill_errors() {
    let tool = SkillReadTool::new(Arc::new(BTreeMap::new()));
    let err = tool
        .run(&json!({"skill_id": "nope"}), &test_context())
        .await
        .unwrap_err();
    assert!(err.message.contains("unknown skill"));
}
