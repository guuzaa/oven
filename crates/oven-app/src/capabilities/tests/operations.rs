use super::*;
use crate::AppBuilder;

#[tokio::test]
async fn profile_can_compose_versioned_writes_without_builtin_tools() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("a"), "before").unwrap();
    let cfg = toml::from_str(include_str!("../../../../../examples/runtime.toml")).unwrap();
    let app = AppBuilder::new(root).with_config(cfg).await;
    assert_eq!(app.tools().names(), ["append"]);
    let tool = app.tools().merged_tools().remove(0);
    assert!(tool.caps().exclusive);
    assert_eq!(tool.caps().permission, ToolPermission::Write);
    let args = json!({"path":"a","text":" after"});
    assert!(
        tool.run(&args, &test_context_in(AgentMode::Ask))
            .await
            .is_err()
    );
    assert_eq!(
        tool.run(&args, &test_context()).await.unwrap().output,
        "Appended 6 bytes"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("a")).unwrap(),
        "before after"
    );
}

#[tokio::test]
async fn missing_grants_and_disabled_operations_never_write() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = toml::from_str(
        r#"
[runtime]
defaults=false
lua='''
oven.register_tool({
    name="bad", parameters={type="object"}, operations={"fs.stat"},
    execute=function() oven.fs.write("bad","should not exist") return "bad" end,
})
oven.register_tool({
    name="save", parameters={type="object"}, operations={"fs.write"},
    execute=function() oven.fs.write("bad","should not exist") return "bad" end,
})
'''
[tools]
disable=["file_write"]
"#,
    )
    .unwrap();
    let app = AppBuilder::new(dir.path()).with_config(cfg).await;
    assert_eq!(app.tools().names(), ["bad"]);
    let tool = app.tools().merged_tools().remove(0);
    let error = tool.run(&json!({}), &test_context()).await.unwrap_err();
    assert!(
        error.message.contains("undeclared operation fs.write"),
        "{error}"
    );
    assert!(!dir.path().join("bad").exists());
}

#[tokio::test]
async fn stale_snapshot_cannot_overwrite_a_later_write() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = toml::from_str(
        r#"
[runtime]
defaults=false
lua='''
oven.register_tool({
    name="change", parameters={type="object"}, operations={"fs.snapshot","fs.write"},
    execute=function()
        local old=oven.fs.snapshot("a")
        oven.fs.write("a","newer")
        oven.fs.write("a",{content="stale",expected_version=old.version})
        return "bad"
    end,
})
'''
"#,
    )
    .unwrap();
    let app = AppBuilder::new(dir.path()).with_config(cfg).await;
    std::fs::write(dir.path().join("a"), "original").unwrap();
    let tool = app.tools().merged_tools().remove(0);
    let error = tool.run(&json!({}), &test_context()).await.unwrap_err();
    assert!(error.message.contains("file changed since read"), "{error}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a")).unwrap(),
        "newer"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn workspace_links_cannot_reach_outside_files() {
    let dir = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(other.path(), dir.path().join("link")).unwrap();
    let tool = FileWriteTool::new(dir.path());
    let error = tool
        .run(
            &json!({"path":"link/file","content":"bad"}),
            &test_context(),
        )
        .await
        .unwrap_err();
    assert!(error.message.contains("escapes root"), "{error}");
    assert!(!other.path().join("file").exists());
}

#[tokio::test]
async fn custom_executor_can_replace_a_default_read() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a"), "example").unwrap();
    let cfg = toml::from_str(
        r#"
[runtime]
lua='''
oven.register_tool({
    name="file_read", description="First line", parameters={type="object"},
    operations={"fs.read"},
    execute=function(args)
        return "line one " .. oven.fs.read(args.path,{limit=1}).lines[1]
    end,
})
'''
"#,
    )
    .unwrap();
    let app = AppBuilder::new(dir.path()).with_config(cfg).await;
    let tools = app.tools().merged_tools();
    let tool = tools.iter().find(|t| t.name() == "file_read").unwrap();
    assert_eq!(tool.description(), "First line");
    let result = tool
        .run(&json!({"path":"a"}), &test_context())
        .await
        .unwrap();
    assert_eq!(result.output, "line one example");
}

#[tokio::test]
async fn ordered_large_edit_uses_the_batch_result_and_landed_line_numbers() {
    let dir = tempfile::tempdir().unwrap();
    let header = "x".repeat(70000);
    let mut source = format!("{header}\n");
    let mut expected = source.clone();
    let mut edits = vec![];
    for i in 0..10 {
        let key = format!("key{i:02}");
        source.push_str(&format!("{key}\n"));
        expected.push_str("甲\n乙\n");
        edits.push(json!({"old_string":key,"new_string":"甲\n乙"}));
    }
    let path = dir.path().join("file");
    std::fs::write(&path, source).unwrap();
    let tool = FileEditTool::new(dir.path());
    let out = tool
        .run(&json!({"path":"file","edit":edits}), &test_context())
        .await
        .unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap(), expected);
    assert!(
        out.detail
            .unwrap()
            .ends_with("- 20:key09\n+ 20:甲\n+ 21:乙")
    );
}
