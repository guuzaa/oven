use oven_mem::{INVALID_ID, USER_SCOPE_UNAVAILABLE};

use super::*;
use crate::core::memory::{DESCRIPTION_LABEL, KIND_LABEL};

async fn store(user: bool) -> (tempdir::TempDir, JsTool) {
    let tmp = tempdir::TempDir::new("memory-read-tool").unwrap();
    let workspace = tmp.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let loaded = memory_store(&tmp, user).await;
    (tmp, note("memory_read", loaded))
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
    let out = tool
        .output(&json!({"scope": "workspace", "id": "proxy-requires-http2"}))
        .await;
    assert!(out.contains(&format!("{KIND_LABEL}: fact\n")));
    assert!(out.contains(&format!("{DESCRIPTION_LABEL}: proxy fact\n")));
    assert!(out.contains("edited body\n"));
    assert!(!out.contains("first body"));
}

#[tokio::test]
async fn rejects_an_invalid_id_before_reading() {
    let (tmp, tool) = store(false).await;
    let err = tool
        .run_err(&json!({"scope": "workspace", "id": "../x"}))
        .await;
    assert_eq!(err.message, INVALID_ID);
    assert!(!tmp.path().join("x.md").exists());
}

#[tokio::test]
async fn user_scope_unavailable_is_a_tool_error() {
    let (_tmp, tool) = store(false).await;
    let err = tool
        .run_err(&json!({"scope": "user", "id": "shared-id"}))
        .await;
    assert_eq!(err.message, USER_SCOPE_UNAVAILABLE);
}
