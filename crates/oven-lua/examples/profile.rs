//! Run one process per sample to compare resident memory at different plugin counts.
use oven_lua::PluginHandle;
use serde_json::{Value, json};
use std::time::Instant;

const SOURCE: &str = r#"
-- @plugin review
-- @api 1
-- @capabilities command, prompt
oven.register_command({name="review", run=function(ctx,args)
    return {user_input=args, instructions={"Check correctness and tests."}}
end})
"#;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let n = std::env::args().nth(1).unwrap().parse::<usize>().unwrap();
    let mut plugins = Vec::new();
    let start = Instant::now();
    for _ in 0..n {
        plugins.push(PluginHandle::load(SOURCE.into(), |_| {}).await.unwrap());
    }
    let load = start.elapsed().as_micros();
    let bytes: usize = plugins.iter().map(|p| p.bytes).sum();
    let mut timings = Vec::new();
    for i in 0..if n == 0 { 0 } else { 501 } {
        let start = Instant::now();
        let v = plugins[i % n]
            .call("command:review", Value::Null, json!("review"))
            .await
            .unwrap();
        assert_eq!(v["user_input"], "review");
        timings.push(start.elapsed().as_nanos());
    }
    let first = timings.first().copied().unwrap_or_default();
    timings.sort_unstable();
    println!(
        "{n} {load} {bytes} {first} {} {}",
        timings.get(250).unwrap_or(&0),
        timings.get(475).unwrap_or(&0)
    );
    if std::env::var_os("OVEN_PROFILE_HOLD").is_some() {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        for p in &plugins {
            p.disable();
        }
        for p in &plugins {
            p.closed().await;
        }
        drop(plugins);
        println!("closed");
        std::io::stdin().read_line(&mut line).unwrap();
    }
}
