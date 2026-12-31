use oven_mem::NOT_FOUND;

use super::*;

#[tokio::test]
async fn unknown_id_fails() {
    let tmp = tempdir::TempDir::new("memory-forget-tool").unwrap();
    let tool = note("memory_forget", memory_store(&tmp, false).await);
    let err = tool
        .run_err(&json!({"scope": "workspace", "id": "missing"}))
        .await;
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
    let tool = note("memory_forget", memory_store(&tmp, false).await);
    let out = tool
        .run_ok(&json!({"scope": "workspace", "id": "proxy-requires-http2"}))
        .await;
    assert_eq!(out.output, "forgot memory workspace/proxy-requires-http2");
    assert!(!path.exists());
}
