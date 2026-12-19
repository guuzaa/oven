use oven_js::JsRuntime;
use oven_plugin::{Host, Instance, Request, Result, Runtime};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
struct Test;
#[async_trait::async_trait]
impl Host for Test {
    async fn request(&self, req: Request) -> Result<Value> {
        match req {
            Request::Read(op, data) if op == "read" => Ok(data),
            Request::Get(_) => std::future::pending().await,
            _ => panic!("unexpected request {req:?}"),
        }
    }
}
async fn load(body: &str) -> Result<Arc<dyn Instance>> {
    JsRuntime
        .load(
            format!(
                "// @plugin test\n// @api 1\n// @capabilities command, fs, kv, before_step\n{body}"
            ),
            Box::new(|_| {}),
        )
        .await
}
#[tokio::test]
async fn lifecycle() {
    let plugin = load(
        r#"
 oven.registerCommand({name:'run',panel:'Review',async run(ctx,args){
   ctx.turn.state.saved = await oven.fs.read(args.path);
   return [null,[],{},typeof oven.callTool,typeof process];
 }});
 oven.on('before_step',ctx=>ctx.turn.state.saved);
 "#,
    )
    .await
    .unwrap();
    assert_eq!(plugin.registrations().len(), 2);
    assert_eq!(plugin.registrations()[0].panel.as_deref(), Some("Review"));
    let call = |key: &'static str| {
        plugin.invoke(key, json!({"turn":{"id":1}}), json!({"path":"test"}), &Test)
    };
    assert_eq!(
        call("command:run").await.unwrap(),
        json!([null, [], {}, "undefined", "undefined"])
    );
    assert_eq!(call("before_step").await.unwrap(), json!({"path":"test"}));
    plugin.release_turn();
    assert_eq!(call("before_step").await.unwrap(), Value::Null);
    plugin.disable();
    assert!(call("before_step").await.is_err());
}
#[tokio::test]
async fn limits() {
    for bad in [
        "oven.on('after_tool_call',()=>{})",
        "oven.registerTool({})",
        "oven.on('before_step',()=>{}); oven.on('before_step',()=>{})",
        "Promise.resolve().then(()=>{})",
        "new ArrayBuffer(16000000)",
    ] {
        assert!(load(bad).await.is_err(), "{bad}");
    }
    let p =
        load("oven.on('before_step',async()=>{ for(let i=0;i<33;i++) await oven.fs.read('x') })")
            .await
            .unwrap();
    assert!(
        p.invoke("before_step", json!({}), Value::Null, &Test)
            .await
            .unwrap_err()
            .contains("limit")
    );
}
#[tokio::test]
async fn cancellation() {
    for body in [
        "while(true){}",
        "return oven.kv.get('a')",
        "for(;;) await Promise.resolve()",
    ] {
        let p = load(&format!(
            "oven.on('before_step',async(ctx,a)=>{{if(a){{{body}}}return 1}})"
        ))
        .await
        .unwrap();
        let call = |run| p.invoke("before_step", json!({}), json!(run), &Test);
        assert!(
            tokio::time::timeout(Duration::from_millis(30), call(true))
                .await
                .is_err()
        );
        let result = tokio::time::timeout(Duration::from_millis(300), call(false))
            .await
            .unwrap();
        assert!(result == Ok(json!(1)) || !p.active(), "{result:?}");
    }
}

#[tokio::test]
async fn loads_only_the_snapshot_and_expands_prompts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("review.js");
    std::fs::write(&path, "// @plugin review\n// @api 1\n// @capabilities prompt\noven.registerPrompt({name:'review',template:'Review $ARGUMENTS'})").unwrap();
    let (_, snapshot) = JsRuntime.snapshot(&path).unwrap();
    std::fs::write(&path, "throw Error('not approved')").unwrap();
    let plugin = JsRuntime.load(snapshot, Box::new(|_| {})).await.unwrap();
    let text = plugin
        .invoke("prompt:review", json!({}), json!("main.rs"), &Test)
        .await
        .unwrap();
    assert!(text.as_str().unwrap().contains("main.rs"));
    assert!(
        plugin
            .invoke("prompt:review", json!({}), json!("x".repeat(65536)), &Test)
            .await
            .is_err()
    );
    assert!(!JsRuntime.supports(&dir.path().join("review.lua")));
}

#[tokio::test]
async fn failed_initialization_never_publishes_callbacks() {
    for body in [
        "(async()=>{throw Error('failed')})()",
        "void Promise.reject(Error('failed'))",
        "new Promise(()=>{})",
    ] {
        assert!(
            load(&format!("oven.on('before_step',()=>1);{body}"))
                .await
                .is_err()
        );
        assert!(oven_js::profile::load(true, body).is_err());
    }
}
