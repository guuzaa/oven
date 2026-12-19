//! Run one instance count per process to avoid allocator carryover.
use oven_js::JsRuntime;
use oven_plugin::{Host, Instance, Request, Result, Runtime};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Notify;

const PROBE: &str = "// @plugin probe\n// @api 1\n// @capabilities command, kv\noven.registerCommand({name:'probe',run(ctx,a){return a==='host'?oven.kv.get(a):a}})";
const BUSY: &str = "// @plugin probe\n// @api 1\n// @capabilities command, notify\noven.registerCommand({name:'probe',run(ctx,a){if(a){oven.notify('busy');while(true){}}return 'ok'}})";

struct Echo;
#[async_trait::async_trait]
impl Host for Echo {
    async fn request(&self, r: Request) -> Result<Value> {
        match r {
            Request::Get(k) => Ok(json!({"value":k})),
            _ => panic!(),
        }
    }
}

async fn load_probe() -> Arc<dyn Instance> {
    JsRuntime
        .load(PROBE.into(), Box::new(|_| {}))
        .await
        .unwrap()
}

fn rss() -> u64 {
    let output = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    String::from_utf8(output.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut args = std::env::args().skip(1);
    let engine = args.next().unwrap();
    assert_eq!(engine, JsRuntime.id());
    let mode = args.next().unwrap();
    if mode == "recovery" {
        recovery().await;
        return;
    }
    let n: usize = mode.parse().unwrap();
    let base = rss();
    let mut plugins = Vec::new();
    let start = Instant::now();
    for _ in 0..n {
        plugins.push(load_probe().await);
    }
    let load = start.elapsed().as_nanos();
    let resident = rss();
    print!("{engine} {n} {base} {resident} {load}");
    for arg in [
        json!("ping"),
        json!("host"),
        json!({"files":vec!["abcd".repeat(64);16]}),
    ] {
        let mut samples = vec![];
        for i in 0..521 {
            let ctx = json!({});
            let input = arg.clone();
            let start = Instant::now();
            let v = plugins[i % n]
                .invoke("command:probe", ctx, input, &Echo)
                .await
                .unwrap();
            let ns = start.elapsed().as_nanos();
            assert_eq!(v, arg);
            if i >= 20 {
                samples.push(ns)
            }
        }
        samples.sort_unstable();
        print!(" {} {}", samples[250], samples[475]);
    }
    drop(plugins);
    tokio::time::sleep(Duration::from_millis(100)).await;
    println!(" {}", rss());
}

/// Measure cancellation through the first successful reply from a fresh worker.
async fn recovery() {
    let start = Arc::new(Notify::new());
    let load = || {
        let signal = start.clone();
        JsRuntime.load(BUSY.into(), Box::new(move |_| signal.notify_one()))
    };
    let mut plugin = load().await.unwrap();
    let mut times = Vec::new();
    for _ in 0..101 {
        let begin;
        {
            let mut work = plugin.invoke("command:probe", json!({}), json!(true), &Echo);
            tokio::select! {
                biased;
                () = start.notified() => {},
                result = &mut work => panic!("loop stopped early: {result:?}"),
            }
            begin = Instant::now();
        }
        let stopped = plugin.invoke("command:probe", json!({}), json!(false), &Echo);
        assert!(stopped.await.is_err() && !plugin.active());
        plugin = load().await.unwrap();
        let reply = plugin.invoke("command:probe", json!({}), json!(false), &Echo);
        assert_eq!(reply.await.unwrap(), "ok");
        times.push(begin.elapsed().as_nanos());
    }
    times.sort_unstable();
    println!("recovery_ns {} {} {}", times[50], times[95], times[100]);
    drop(plugin);
    for i in 1..=50 {
        let mut instances = vec![];
        for _ in 0..32 {
            let p = load_probe().await;
            assert_eq!(
                p.invoke("command:probe", json!({}), json!("ping"), &Echo)
                    .await
                    .unwrap(),
                "ping"
            );
            instances.push(p);
        }
        drop(instances);
        tokio::time::sleep(Duration::from_millis(100)).await;
        if i == 1 || i % 10 == 0 {
            println!("after {i} {}", rss())
        }
    }
}
