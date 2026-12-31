use super::*;
use crate::capabilities::skills::SKILL_FILE;

#[tokio::test]
async fn reads_skill_content_dynamically() {
    let tmp = tempdir::TempDir::new("skill-tool").unwrap();
    let file = tmp.path().join(SKILL_FILE);
    std::fs::write(&file, "full body\n").unwrap();
    let sources = Arc::new(BTreeMap::from([("files".to_string(), file.clone())]));
    let tool = SkillReadTool::new(sources);

    let out = tool.output(&json!({"skill_id": "files"})).await;
    assert_eq!(out, "full body\n");

    // Content is re-read from disk on every call.
    std::fs::write(&file, "updated body\n").unwrap();
    let out = tool.output(&json!({"skill_id": "files"})).await;
    assert_eq!(out, "updated body\n");
    std::fs::remove_file(&file).unwrap();
    tool.assert_error(&json!({"skill_id": "files"}), SKILL_FILE)
        .await;
}

#[tokio::test]
async fn unknown_skill_errors() {
    let tool = SkillReadTool::new(Arc::new(BTreeMap::new()));
    tool.assert_error(&json!({"skill_id": "nope"}), "unknown skill")
        .await;
}
