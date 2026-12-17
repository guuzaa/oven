//! Offline QuickJS boundary benchmark.
use oven_agent::{CancellationToken, Selection, Tool, TurnContext};
use oven_app::{AgentMode, AppBuilder, TurnId, config::AppConfig};
use oven_llm::ModelId;
use oven_plugin::Runtime;
use oven_plugin::{Host, Request, Result};
use serde_json::{Value, json};
use std::{sync::Arc, time::Instant};

struct Events;
#[async_trait::async_trait]
impl Host for Events {
    async fn request(&self, req: Request) -> Result<Value> {
        match req {
            Request::Status(_) | Request::Emit(..) => Ok(Value::Null),
            _ => Err("unexpected plugin request".into()),
        }
    }
}

fn report(label: &str, mut samples: Vec<u128>) {
    samples.sort_unstable();
    println!(
        "{label:<32} p50 {:>9.2} us  p95 {:>9.2} us",
        samples[10] as f64 / 1000.,
        samples[19] as f64 / 1000.
    );
}

async fn measure(
    tools: &[Arc<dyn Tool>],
    cx: &TurnContext,
    label: &str,
    name: &str,
    args: Value,
    expected: &str,
) {
    let tool = tools.iter().find(|t| t.name() == name).unwrap();
    let mut samples = vec![];
    for i in 0..22 {
        let start = Instant::now();
        let out = tool.run(&args, cx).await.unwrap();
        let elapsed = start.elapsed().as_nanos();
        assert!(out.output.contains(expected), "{label}");
        if i > 0 {
            samples.push(elapsed)
        }
    }
    report(label, samples);
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut config = AppConfig::default();
    if std::env::var_os("OVEN_BENCH_INIT").is_some() {
        let start = Instant::now();
        let builder = AppBuilder::new(root).with_config(config).await;
        let elapsed = start.elapsed().as_nanos();
        assert!(builder.tools().contains("file_read"));
        println!("{elapsed}");
        return;
    }
    config.runtime.js = Some(
        r#"
        oven.registerTool({name:"collect",parameters:{type:"object"},
          operations:["search.grep","fs.read","fs.snapshot","fs.write"],
          async execute(){
            const {matches}=await oven.search.grep("MARK",{path:"src"});
            if(matches.length!==12)throw Error("wrong hit count");
            const out=[];
            for(const hit of matches){
              const f=await oven.fs.read(hit.path,{offset:hit.line-1,limit:3});
              out.push(hit.path+f.lines.join(""));
            }
            out.sort();
            const previous=await oven.fs.snapshot("report");
            await oven.fs.write("report",{content:out.join(""),expected_version:previous.version});
            return "collected";
          }});
        "#
        .into(),
    );
    let builder = AppBuilder::new(root).with_config(config).await;
    let tools = builder.tools().merged_tools();
    let cx = TurnContext::new(
        TurnId::next(),
        CancellationToken::new(),
        Selection::new(AgentMode::Agent, ModelId::new("default"), None),
    );
    let line = format!("{}\n", "x".repeat(63));
    for mib in [1, 8] {
        let mut text = line.repeat(mib * 16384);
        let mut edits = vec![];
        for i in 0..16 {
            let key = format!("marker{i:02}");
            let pos = i * text.len() / 16;
            text.replace_range(pos..pos + key.len(), &key);
            // Idempotent substitutions keep every measured iteration identical.
            edits.push(json!({"old_string":key,"new_string":key}));
        }
        std::fs::write(root.join("large"), text).unwrap();
        for (action, tool, args, expected) in [
            (
                "read capped",
                "file_read",
                json!({"path":"large"}),
                "truncated at 64 KiB",
            ),
            (
                "read 20 lines",
                "file_read",
                json!({"path":"large","limit":20}),
                "marker00",
            ),
            (
                "grep",
                "grep",
                json!({"path":"large","pattern":"marker"}),
                "marker15",
            ),
            (
                "16 edits",
                "file_edit",
                json!({"path":"large","edit":edits}),
                "16 edit",
            ),
        ] {
            measure(
                &tools,
                &cx,
                &format!("{mib} MiB {action}"),
                tool,
                args,
                expected,
            )
            .await;
        }
    }
    std::fs::create_dir(root.join("src")).unwrap();
    for i in 0..12 {
        std::fs::write(
            root.join(format!("src/{i}.txt")),
            format!("{}MARK\nafter\n", line.repeat(256)),
        )
        .unwrap();
    }
    std::fs::write(root.join("report"), "").unwrap();
    measure(
        &tools,
        &cx,
        "profile: 15 host requests",
        "collect",
        json!({}),
        "collected",
    )
    .await;
    assert_eq!(
        std::fs::read_to_string(root.join("report"))
            .unwrap()
            .matches("MARK")
            .count(),
        12
    );

    review_cycles().await;
}

async fn review_cycles() {
    let (backend, source) = (oven_js::JsRuntime, oven_js::command_source("loop").unwrap());
    let plugin = backend.load(source.into(), Box::new(|_| {})).await.unwrap();
    let mut samples = vec![];
    for i in 0..22 {
        let start = Instant::now();
        let mut ctx = json!({"turn":{"id":i}});
        plugin
            .invoke("command:loop", ctx.clone(), json!("test"), &Events)
            .await
            .unwrap();
        for action in [
            Some("Add a regression test."),
            Some("Fix the fixture."),
            None,
        ] {
            let step = plugin
                .invoke("before_step", ctx.clone(), Value::Null, &Events)
                .await
                .unwrap();
            assert!(step["tools"].is_null());
            ctx["outcome"] = json!("success");
            plugin
                .invoke("after_tool_call", ctx.clone(), Value::Null, &Events)
                .await
                .unwrap();
            let next = plugin
                .invoke("before_finish", ctx.clone(), Value::Null, &Events)
                .await
                .unwrap();
            assert_eq!(next["action"], "continue");
            let review = plugin
                .invoke("before_step", ctx.clone(), Value::Null, &Events)
                .await
                .unwrap();
            assert!(
                review["tools"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("loop_retry"))
            );
            if let Some(action) = action {
                let result = plugin
                    .invoke(
                        "tool:loop_retry",
                        ctx.clone(),
                        json!({"action":action}),
                        &Events,
                    )
                    .await
                    .unwrap();
                assert_eq!(result, action);
            } else {
                let result = plugin
                    .invoke("before_finish", ctx.clone(), Value::Null, &Events)
                    .await
                    .unwrap();
                assert!(result.is_null());
            }
        }
        if i > 0 {
            samples.push(start.elapsed().as_nanos())
        }
    }
    report("plugin: 3 review cycles", samples);
}
