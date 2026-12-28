use super::*;
use crate::AppBuilder;

#[tokio::test]
async fn profile_can_compose_versioned_writes_without_builtin_tools() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(root.join("a"), "before").unwrap();
    let cfg = toml::from_str(include_str!("../../../../../examples/runtime.toml")).unwrap();
    let app = AppBuilder::legacy_fixture(root).with_config(cfg).await;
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
js='''
oven.registerTool({
    name:"bad", parameters:{type:"object"}, operations:["fs.stat"],
    execute:async function() { (await oven.fs.write("bad","should not exist")); return "bad" },
})
oven.registerTool({
    name:"save", parameters:{type:"object"}, operations:["fs.write"],
    execute:async function() { (await oven.fs.write("bad","should not exist")); return "bad" },
})
'''
[tools]
disable=["file_write"]
"#,
    )
    .unwrap();
    let app = AppBuilder::legacy_fixture(dir.path())
        .with_config(cfg)
        .await;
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
js='''
oven.registerTool({
    name:"change", parameters:{type:"object"}, operations:["fs.snapshot","fs.write"],
    execute:async function() {
        let old=(await oven.fs.snapshot("a"));
        (await oven.fs.write("a","newer"));
        (await oven.fs.write("a",{content:"stale",expected_version:old.version}))
        return "bad"
    },
})
'''
"#,
    )
    .unwrap();
    let app = AppBuilder::legacy_fixture(dir.path())
        .with_config(cfg)
        .await;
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
js='''
oven.registerTool({
    name:"file_read", description:"First line", parameters:{type:"object"},
    operations:["fs.read"],
    execute:async function(args) {
        return "line one " + (await oven.fs.read(args.path,{limit:1})).lines[0]
    },
})
'''
"#,
    )
    .unwrap();
    let app = AppBuilder::legacy_fixture(dir.path())
        .with_config(cfg)
        .await;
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

#[tokio::test]
async fn profile_errors_and_request_budget_stop_before_later_side_effects() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = crate::config::AppConfig::default();
    cfg.runtime.defaults = Some(false);
    cfg.runtime.js = Some(r#"
        oven.registerTool({name:"probe",parameters:{type:"object"},operations:["fs.read","fs.write","fs.stat"],
            execute:async function(args) {
                if(args.missing) await oven.fs.read("missing"); else for(let i=0;i<32;i++) await oven.fs.stat(".");
                (await oven.fs.write("bad","bad"))
                return "unexpected"
            }})
    "#.into());
    let app = AppBuilder::legacy_fixture(dir.path())
        .with_config(cfg)
        .await;
    let tool = app.tools().merged_tools().remove(0);
    for (args, message) in [
        (json!({"missing":true}), "not a file"),
        (json!({}), "host request limit exceeded"),
    ] {
        let error = tool.run(&args, &test_context()).await.unwrap_err();
        assert!(error.message.contains(message), "{error}");
        assert!(!dir.path().join("bad").exists());
    }
}

#[tokio::test]
async fn cancelling_a_suspended_executor_does_not_resume_or_publish() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = crate::config::AppConfig::default();
    cfg.runtime.defaults = Some(false);
    cfg.runtime.js = Some(r#"
        oven.registerTool({name:"slow",parameters:{type:"object"},operations:["process.run","fs.write"],
            execute:async function(args) {
                (await oven.process.run(args.command, {timeout_ms:args.ms}));
                (await oven.fs.write("late","bad"))
                return "unexpected"
            }})
    "#.into());
    let app = AppBuilder::legacy_fixture(dir.path())
        .with_config(cfg)
        .await;
    let tool = app.tools().merged_tools().remove(0);
    let command = if cfg!(windows) {
        "Start-Sleep -Seconds 10"
    } else {
        "sleep 10"
    };
    for cancel in [false, true] {
        let cx = test_context();
        let token = cx.cancellation.clone();
        let args = json!({"command":command, "ms":if cancel {15000} else {100}});
        let run = tool.run(&args, &cx);
        tokio::pin!(run);
        if cancel {
            tokio::select! {
                result=&mut run=>panic!("completed before cancellation: {result:?}"),
                ()=tokio::time::sleep(Duration::from_millis(100))=>token.cancel(),
            }
        }
        let err = tokio::time::timeout(Duration::from_secs(4), run)
            .await
            .unwrap()
            .unwrap_err();
        assert!(
            err.message
                .contains(if cancel { "cancelled" } else { "timed out" }),
            "{err}"
        );
        assert!(!dir.path().join("late").exists());
    }
}

#[tokio::test]
async fn js_profile_checks_operations_and_renders_direct_reads() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a"), "first\nsecond").unwrap();
    let mut cfg = crate::config::AppConfig::default();
    cfg.runtime.defaults = Some(false);
    cfg.runtime.js = Some(
        r#"
 oven.registerTool({name:"read",execute:oven.fs.read,render:data=>data.lines.join("")});
 oven.registerTool({name:"bad",parameters:{type:"object"},operations:["fs.stat"],
    async execute(){await oven.fs.write("bad","should not exist");return "bad"}});
 oven.registerTool({name:"save",parameters:{type:"object"},operations:["fs.write"],
    async execute(){await oven.fs.write("bad","should not exist");return "bad"}});
 "#
        .into(),
    );
    cfg.runtime.disable_tools.push("file_write".into());
    let app = AppBuilder::legacy_fixture(dir.path())
        .with_config(cfg)
        .await;
    assert_eq!(app.tools().names(), ["bad", "read"]);
    let tools = app.tools().merged_tools();
    let error = tools[0].run(&json!({}), &test_context()).await.unwrap_err();
    assert!(
        error.message.contains("undeclared operation fs.write"),
        "{error}"
    );
    assert!(!dir.path().join("bad").exists());
    assert_eq!(
        tools[1]
            .run(&json!({"path":"a"}), &test_context())
            .await
            .unwrap()
            .output,
        "first\nsecond"
    );
}
