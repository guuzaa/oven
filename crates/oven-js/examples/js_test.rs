//! Run actual JS callbacks against ordered JSON fixtures without an App or I/O grants.
use oven_js::{JsRuntime, profile};
use oven_plugin::{Host, Request, Result, Runtime};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::VecDeque, path::Path, sync::Mutex};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    name: String,
    plugin: Option<String>,
    profile: Option<String>,
    key: String,
    #[serde(default)]
    args: Value,
    #[serde(default)]
    context: Value,
    #[serde(default)]
    calls: VecDeque<Call>,
    expect: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    op: String,
    args: Value,
    reply: Value,
}

struct Fixture(Mutex<VecDeque<Call>>);

impl Fixture {
    fn next(&self, op: &str, args: Value) -> Result<Value> {
        let expected = self
            .0
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| format!("unexpected request {op} {args}"))?;
        if op != expected.op || args != expected.args {
            return Err(format!(
                "expected {} {}, got {op} {args}",
                expected.op, expected.args
            ));
        }
        Ok(expected.reply)
    }
}

#[async_trait::async_trait]
impl Host for Fixture {
    async fn request(&self, req: Request) -> Result<Value> {
        let (scope, req) = match req {
            Request::GlobalKv(op) => ("kv_global", Request::from(op)),
            req => ("kv", req),
        };
        match req {
            Request::Read(name, args) => {
                let group = if matches!(name.as_str(), "glob" | "grep") {
                    "search"
                } else {
                    "fs"
                };
                self.next(&format!("{group}.{name}"), args)
            }
            Request::Tool(name, args) => self.next("call_tool", json!({"name":name,"args":args})),
            Request::Get(key) => self.next(&format!("{scope}.get"), json!(key)),
            Request::Set(key, value) => {
                self.next(&format!("{scope}.set"), json!({"key":key,"value":value}))
            }
            Request::Delete(key) => self.next(&format!("{scope}.delete"), json!(key)),
            Request::Increment(key, delta) => self.next(
                &format!("{scope}.increment"),
                json!({"key":key,"delta":delta}),
            ),
            Request::Keys => self.next(&format!("{scope}.keys"), Value::Null),
            Request::Clear => self.next(&format!("{scope}.clear"), Value::Null),
            Request::GlobalKv(_) => unreachable!(),
            Request::Emit(name, data) => self.next("emit", json!({"name":name,"data":data})),
            Request::Status(text) => self.next("status", json!(text)),
        }
    }
}

async fn local_call(root: &Path, case: &Case, host: &Fixture) -> Result<Value> {
    let name = case
        .key
        .strip_prefix("tool:")
        .ok_or("expected tool:<name>")?;
    let mut executor = Default::default();
    let binding = if let Some(file) = &case.profile {
        let path = root.join(file);
        let source = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let mut defaults = false;
        let script = if path.extension().is_some_and(|ext| ext == "toml") {
            let config: toml::Value = toml::from_str(&source).map_err(|e| e.to_string())?;
            defaults = config
                .get("runtime")
                .and_then(|r| r.get("defaults"))
                .and_then(toml::Value::as_bool)
                .unwrap_or(true);
            config
                .get("runtime")
                .and_then(|r| r.get("js"))
                .and_then(|v| v.as_str())
                .ok_or("missing runtime.js")?
                .to_owned()
        } else {
            source
        };
        let p = profile::load(defaults, &script)?;
        executor = p.executor.clone();
        Some(
            p.bindings
                .iter()
                .find(|b| b.name == name)
                .ok_or("unknown profile tool")?
                .clone(),
        )
    } else {
        None
    };
    let (text, _) = oven_js::tools::Tool {
        profile: &executor,
        name,
        source: binding.as_ref().map_or(name, |b| &b.execute),
        render: binding.as_ref().is_some_and(|b| b.custom_render),
    }
    .execute(
        &case.args,
        &case.context,
        &Default::default(),
        |op, input| {
            let ops = match &binding {
                Some(b) if b.execute == "script" => &b.operations,
                other => {
                    &oven_js::bundled::definition(other.as_ref().map_or(name, |b| &b.execute))
                        .operations
                }
            };
            std::future::ready(if ops.contains(&op) {
                host.next(&op, input)
            } else {
                Err(format!("undeclared operation {op}"))
            })
        },
    )
    .await?;
    Ok(Value::String(text))
}

async fn run(root: &Path, mut case: Case) -> Result<()> {
    if case.calls.len() > oven_plugin::MAX_HOST_REQUESTS {
        return Err("more than 32 fixture requests".into());
    }
    let host = Fixture(Mutex::new(std::mem::take(&mut case.calls)));
    let actual = if let Some(file) = case.plugin {
        if case.profile.is_some() {
            return Err("choose either plugin or profile".into());
        }
        let (_, source) = JsRuntime.snapshot(&root.join(file))?;
        let plugin = JsRuntime
            .load(source, Box::new(|s| eprintln!("{s}")))
            .await?;
        plugin
            .invoke(&case.key, case.context, case.args, &host)
            .await?
    } else {
        local_call(root, &case, &host).await?
    };
    if let Some(call) = host.0.lock().unwrap().front() {
        return Err(format!("missing request {}", call.op));
    }
    if actual != case.expect {
        return Err(format!("expected {}, got {actual}", case.expect));
    }
    Ok(())
}

async fn suite(file: &Path) -> Result<()> {
    let data = std::fs::read(file).map_err(|e| e.to_string())?;
    let cases: Vec<Case> = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
    if cases.is_empty() {
        return Err("empty suite".into());
    }
    for case in cases {
        let name = case.name.clone();
        run(file.parent().unwrap_or(Path::new(".")), case)
            .await
            .map_err(|e| format!("{name}: {e}"))?;
        println!("ok {name}");
    }
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let files = std::env::args_os().skip(1).collect::<Vec<_>>();
    if files.is_empty() {
        return Err("usage: js_test <suite.json> ...".into());
    }
    for file in files {
        suite(Path::new(&file)).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sample_suite() {
        let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/js-tests");
        for name in ["tools.json", "review.json"] {
            suite(&examples.join(name)).await.unwrap();
        }
    }

    #[tokio::test]
    async fn unexpected_calls_fail_closed() {
        let case = serde_json::from_value(json!({
            "name":"no filesystem","key":"tool:file_read","args":{"path":"secret"},"expect":""
        }))
        .unwrap();
        assert!(
            run(Path::new("."), case)
                .await
                .unwrap_err()
                .contains("unexpected request fs.read")
        );
    }
}
