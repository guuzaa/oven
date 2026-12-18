//! Relaunch this test executable just like the CLI. A test-only watcher can
//! force one worker to exit without unwinding or sending a callback result.
use oven_js::{JsRuntime, init_plugin_processes};
use oven_plugin::{Host, Request, Result, Runtime};
use serde_json::{Value, json};
use std::{path::PathBuf, time::Duration};

fn main() {
    let Some(dir) = std::env::var_os("OVEN_TEST_WORKERS").map(PathBuf::from) else {
        let tmp = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .env("OVEN_TEST_WORKERS", tmp.path())
            .status()
            .unwrap();
        assert!(status.success());
        return;
    };
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == "--oven-js-worker")
    {
        let mut marker = dir.join("exit");
        if marker.exists() {
            marker = dir.join("host-exit");
        }
        if !marker.exists() {
            std::thread::spawn(move || {
                while !marker.exists() {
                    std::thread::sleep(Duration::from_millis(5));
                }
                std::process::exit(42);
            });
        }
    }
    init_plugin_processes();
    check(dir);
}

struct BlockedHost(PathBuf);
#[async_trait::async_trait]
impl Host for BlockedHost {
    async fn request(&self, _: Request) -> Result<Value> {
        std::fs::write(&self.0, b"").unwrap();
        std::future::pending().await
    }
}

struct TestHost;
#[async_trait::async_trait]
impl Host for TestHost {
    async fn request(&self, request: Request) -> Result<Value> {
        match request {
            Request::Get(key) if key == "key" => Ok(json!({"value": 42})),
            Request::Keys => Ok(json!(["key"])),
            Request::Clear => Ok(Value::Null),
            Request::GlobalKv(oven_plugin::Kv::Increment(k, -2)) if k == "count" => Ok(json!(3)),
            other => panic!("unexpected request {other:?}"),
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn check(dir: PathBuf) {
    let source = r#"// @plugin check
// @api 1
// @capabilities before_step, kv, kv_global, notify
oven.on("before_step", async (ctx, arg) => {
  if (arg === "storage") return [await oven.kv.keys(), await oven.kv.clear(), await oven.kv.global.increment("count", -2)];
  if (arg === "hang") while (true) {}
  if (arg === "exit") { oven.notify("exit"); while (true) {} }
  if (arg === "throw") throw Error("bad input");
  ctx.turn.state.calls = (ctx.turn.state.calls || 0) + 1;
  return [ctx.turn.state.calls, await oven.kv.get("key")];
});"#;
    let blocked = BlockedHost(dir.join("host-exit"));
    let broken = JsRuntime
        .load(
            source.into(),
            Box::new(move |text| {
                assert_eq!(text, "exit");
                std::fs::write(dir.join("exit"), b"").unwrap();
            }),
        )
        .await
        .unwrap();
    let call = |arg| broken.invoke("before_step", json!({}), json!(arg), &TestHost);
    let (first, queued) = tokio::time::timeout(Duration::from_secs(1), async {
        tokio::join!(biased; call("exit"), call("next"))
    })
    .await
    .unwrap();
    assert!(first.is_err() && queued.is_err() && !broken.active());

    let waiting = JsRuntime
        .load(source.into(), Box::new(|_| {}))
        .await
        .unwrap();
    let call = |arg| waiting.invoke("before_step", json!({}), json!(arg), &blocked);
    let (first, queued) = tokio::time::timeout(Duration::from_secs(1), async {
        tokio::join!(biased; call("waiting"), call("next"))
    })
    .await
    .expect("worker exit must interrupt a pending host request");
    assert!(blocked.0.exists());
    assert!(first.unwrap_err().contains("exited unexpectedly"));
    assert!(queued.is_err() && !waiting.active());

    let healthy = JsRuntime
        .load(source.into(), Box::new(|_| {}))
        .await
        .unwrap();
    let call = |arg| healthy.invoke("before_step", json!({}), json!(arg), &TestHost);
    assert_eq!(call("storage").await.unwrap(), json!([["key"], null, 3]));
    assert!(call("throw").await.unwrap_err().contains("bad input"));
    assert_eq!(call("first").await.unwrap(), json!([1, 42]));
    assert_eq!(call("second").await.unwrap(), json!([2, 42]));
    healthy.release_turn();
    let hung = JsRuntime
        .load(source.into(), Box::new(|_| {}))
        .await
        .unwrap();
    let (timeout, other) = tokio::join!(
        hung.invoke("before_step", json!({}), json!("hang"), &TestHost),
        call("other")
    );
    assert!(timeout.unwrap_err().contains("timed out"));
    assert!(!hung.active());
    assert_eq!(other.unwrap(), json!([1, 42]));
    assert_eq!(call("after").await.unwrap(), json!([2, 42]));
    healthy.disable();
}
