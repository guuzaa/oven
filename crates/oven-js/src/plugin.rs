use oven_plugin::{
    HOOKS, Host, Instance, MAX_HOST_REQUESTS, Manifest, Registration, Request, Result, Runtime,
    valid_name,
};
use rquickjs::{CatchResultExt, Function, Object, Promise};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
    sync::Arc,
};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::{Budget, LIMIT, TIMEOUT, engine, envelope, err, initialize, package};
mod process;
pub use process::init_plugin_processes;

pub struct JsRuntime;
type Bridge = mpsc::Sender<(Request, oneshot::Sender<Result<Value>>)>;
struct Call {
    key: String,
    input: String,
    bridge: Option<Bridge>,
    reply: oneshot::Sender<Result<Value>>,
    cancel: CancellationToken,
}
#[derive(Debug)]
struct Plugin {
    manifest: Manifest,
    entries: Vec<Registration>,
    queue: mpsc::Sender<Call>,
    stop: CancellationToken,
}

fn manifest(source: &str) -> Result<Manifest> {
    if source.len() > LIMIT {
        return Err("JS exceeds 256 KiB".into());
    }
    Manifest::parse(source)
}

#[async_trait::async_trait]
impl Runtime for JsRuntime {
    fn id(&self) -> &'static str {
        "js"
    }
    fn supports(&self, path: &Path) -> bool {
        path.extension().is_some_and(|v| v == "js" || v == "md")
            || path.join("plugin.toml").is_file()
    }
    fn snapshot(&self, path: &Path) -> Result<(Manifest, String)> {
        let source = package::source(path)?;
        Ok((manifest(&source)?, source))
    }
    async fn load(
        &self,
        source: String,
        notify: Box<dyn Fn(String) + Send>,
    ) -> Result<Arc<dyn Instance>> {
        let manifest = manifest(&source)?;
        let caps = manifest.clone();
        let (queue, rx) = mpsc::channel(16);
        let (tx, ready) = oneshot::channel();
        let stop = CancellationToken::new();
        let guard = stop.clone().drop_guard();
        let token = stop.clone();
        if process::enabled() {
            tokio::spawn(process::supervise(source, token, notify, rx, tx));
        } else {
            std::thread::Builder::new()
                .name(format!("oven-js-{}", manifest.id))
                .spawn(move || {
                    let _exit = token.clone().drop_guard();
                    worker(source, caps, token, notify, rx, tx);
                })
                .map_err(err)?;
        }
        let entries = tokio::time::timeout(TIMEOUT, ready)
            .await
            .map_err(|_| "plugin initialization timed out")?
            .map_err(|_| "plugin worker exited during initialization")??;
        guard.disarm();
        Ok(Arc::new(Plugin {
            manifest,
            entries,
            queue,
            stop,
        }))
    }
}

impl Drop for Plugin {
    fn drop(&mut self) {
        self.disable()
    }
}
#[async_trait::async_trait]
impl Instance for Plugin {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }
    fn registrations(&self) -> &[Registration] {
        &self.entries
    }
    fn active(&self) -> bool {
        !self.stop.is_cancelled() && !self.queue.is_closed()
    }
    fn disable(&self) {
        self.stop.cancel();
        self.release_turn()
    }
    fn release_turn(&self) {
        let _ = self.queue.try_send(Call {
            key: String::new(),
            input: String::new(),
            bridge: None,
            reply: oneshot::channel().0,
            cancel: self.stop.child_token(),
        });
    }
    async fn invoke(&self, key: &str, ctx: Value, args: Value, host: &dyn Host) -> Result<Value> {
        if key.is_empty() || !self.active() {
            return Err("invalid call or disabled plugin".into());
        }
        let cancel = self.stop.child_token();
        let _guard = cancel.clone().drop_guard();
        let (reply, result) = oneshot::channel();
        let (bridge, mut requests) = mpsc::channel(1);
        self.queue
            .try_send(Call {
                key: key.into(),
                input: json!([ctx, args]).to_string(),
                bridge: Some(bridge),
                reply,
                cancel,
            })
            .map_err(err)?;
        let serve = async {
            while let Some((req, tx)) = requests.recv().await {
                let _ = tx.send(host.request(req).await);
            }
            std::future::pending::<()>().await
        };
        tokio::select! {
            biased;
            result = tokio::time::timeout(TIMEOUT, result) => match result {
                Ok(Ok(value)) => value,
                Ok(Err(_)) => Err("plugin worker exited unexpectedly".into()),
                Err(_) => {
                    self.disable();
                    Err("plugin timed out".into())
                }
            },
            _ = self.stop.cancelled() => Err("plugin worker stopped".into()),
            () = serve => unreachable!(),
        }
    }
}

fn request(m: &Manifest, op: &str, key: String, data: String) -> Result<Request> {
    if !m
        .capabilities
        .contains(op.split('.').next().unwrap_or_default())
    {
        return Err("undeclared capability".into());
    }
    let v: Value = serde_json::from_str(&data).map_err(err)?;
    Ok(match op {
        op if op.starts_with("kv.") || op.starts_with("kv_global.") => {
            use oven_plugin::Kv;
            let (scope, verb) = op.split_once('.').ok_or("invalid storage operation")?;
            let operation = match verb {
                "get" => Kv::Get(key),
                "set" => Kv::Set(key, v),
                "delete" => Kv::Delete(key),
                "increment" => Kv::Increment(key, v.as_i64().ok_or("expected integer delta")?),
                "keys" => Kv::Keys,
                "clear" => Kv::Clear,
                _ => return Err("invalid storage operation".into()),
            };
            if scope == "kv_global" {
                Request::GlobalKv(operation)
            } else {
                operation.into()
            }
        }
        "emit" => Request::Emit(key, v),
        "status" => Request::Status(serde_json::from_value(v).map_err(err)?),
        "call_tool" => Request::Tool(key, v),
        "fs" if matches!(key.as_str(), "read" | "stat" | "list") => Request::Read(key, v),
        "search" if matches!(key.as_str(), "grep" | "glob") => Request::Read(key, v),
        _ => return Err("invalid host operation".into()),
    })
}

fn validate(m: &Manifest, raw: String) -> Result<Vec<Registration>> {
    let entries: Vec<Registration> = serde_json::from_str(&raw).map_err(err)?;
    let mut keys = std::collections::HashSet::new();
    for r in &entries {
        let cap = match r.kind.as_str() {
            "hook" if HOOKS.contains(&r.name.as_str()) => &r.name,
            "tool" | "command" | "prompt" => &r.kind,
            _ => return Err("invalid registration".into()),
        };
        if !m.capabilities.contains(cap)
            || !valid_name(&r.name)
            || !keys.insert((&r.kind, &r.name))
            || !matches!(r.exposure.as_str(), "inline" | "auto" | "deferred")
        {
            return Err(format!("invalid or undeclared {} {}", r.kind, r.name));
        }
    }
    Ok(entries)
}

fn register<'js>(
    ctx: &rquickjs::Ctx<'js>,
    source: &str,
    m: &Manifest,
    send: Function<'js>,
    notice: Function<'js>,
) -> Result<(Vec<Registration>, Function<'js>)> {
    let init: Function = ctx
        .eval(include_str!("../../../runtime/js/plugin.js"))
        .catch(ctx)
        .map_err(err)?;
    let api: Object = init
        .call((
            m.capabilities.iter().cloned().collect::<Vec<_>>(),
            send,
            notice,
        ))
        .catch(ctx)
        .map_err(err)?;
    initialize(ctx, source)?;
    let close: Function = api.get("close").map_err(err)?;
    let entries = validate(m, close.call(()).catch(ctx).map_err(err)?)?;
    let call: Function = api.get("call").map_err(err)?;
    Ok((entries, call))
}

// Read the same registration as the turn worker without starting a thread
// or granting access to the host.
pub(crate) fn command_description(name: &str, source: &str) -> Result<String> {
    let m = manifest(source)?;
    if m.id != name {
        return Err(format!("expected plugin ID {name}, got {}", m.id));
    }
    let budget = Rc::new(RefCell::new(Budget::new(CancellationToken::new())));
    let (rt, context) = engine(budget.clone())?;
    let entries = context.with(|ctx| {
        let noop = Function::new(ctx.clone(), || ()).map_err(err)?;
        register(&ctx, source, &m, noop.clone(), noop).map(|(entries, _)| entries)
    })?;
    if budget.borrow().rejected || rt.is_job_pending() {
        return Err("async initialization unsupported".into());
    }
    let mut commands = entries.into_iter().filter(|r| r.kind == "command");
    match (commands.next(), commands.next()) {
        (Some(r), None) if r.name == name => Ok(r.description),
        _ => Err(format!("expected a single command /{name}")),
    }
}

fn worker(
    source: String,
    m: Manifest,
    stop: CancellationToken,
    notify: Box<dyn Fn(String) + Send>,
    mut rx: mpsc::Receiver<Call>,
    ready: oneshot::Sender<Result<Vec<Registration>>>,
) {
    let budget = Rc::new(RefCell::new(Budget::new(stop.clone())));
    let (rt, context) = match engine(budget.clone()) {
        Ok(pair) => pair,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let bridge = Rc::new(RefCell::new(None::<Bridge>));
    let count = Rc::new(Cell::new(0));
    let notices = Rc::new(Cell::new(0));
    let setup = context.with(|ctx| {
        let tx = bridge.clone();
        let permit = m.clone();
        let n = count.clone();
        let send = Function::new(ctx.clone(), move |op: String, key: String, data: String| {
            let run = || -> Result<Value> {
                if n.get() >= MAX_HOST_REQUESTS {
                    return Err("host request limit exceeded".into());
                }
                n.set(n.get() + 1);
                let req = request(&permit, &op, key, data)?;
                let (reply, result) = oneshot::channel();
                tx.borrow()
                    .as_ref()
                    .ok_or("host requires callback")?
                    .blocking_send((req, reply))
                    .map_err(err)?;
                result.blocking_recv().map_err(err)?
            };
            envelope(run())
        })
        .map_err(err)?;
        let used = notices.clone();
        let allow = m.capabilities.contains("notify");
        let notice = Function::new(ctx.clone(), move |text: String| -> rquickjs::Result<()> {
            if !allow || used.get() >= 8 || text.len() > 4096 {
                return Err(rquickjs::Error::new_from_js_message(
                    "string",
                    "notification",
                    "notification limit exceeded",
                ));
            }
            used.set(used.get() + 1);
            notify(text);
            Ok(())
        })
        .map_err(err)?;
        let (entries, call) = register(&ctx, &source, &m, send, notice)?;
        Ok((entries, rquickjs::Persistent::save(&ctx, call)))
    });
    let (entries, call) = match setup {
        Ok(v) if !budget.borrow().rejected && !rt.is_job_pending() => v,
        Ok(_) => {
            let _ = ready.send(Err("async initialization unsupported".into()));
            return;
        }
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    if ready.send(Ok(entries)).is_err() {
        return;
    }
    while let Some(job) = rx.blocking_recv() {
        if stop.is_cancelled() {
            break;
        }
        if job.cancel.is_cancelled() {
            continue;
        }
        *budget.borrow_mut() = Budget::new(job.cancel);
        *bridge.borrow_mut() = job.bridge;
        notices.set(0);
        count.set(0);
        let result = context.with(|ctx| {
            let f = call.clone().restore(&ctx).map_err(err)?;
            let promise: Promise = f
                .call((job.key.as_str(), job.input))
                .catch(&ctx)
                .map_err(err)?;
            let text: String = promise.finish().catch(&ctx).map_err(err)?;
            let value: Value = serde_json::from_str(&text).map_err(err)?;
            if job.key.starts_with("prompt:") && value.as_str().is_none_or(|s| s.len() > 65536) {
                return Err("expanded prompt exceeds 64 KiB".into());
            }
            Ok(value)
        });
        bridge.borrow_mut().take();
        if budget.borrow().expired() || rt.is_job_pending() {
            let error = if budget.borrow().expired() {
                "plugin timed out or cancelled"
            } else {
                "detached JS jobs disabled"
            };
            rx.close();
            let _ = job.reply.send(Err(error.into()));
            break;
        }
        let _ = job.reply.send(result);
    }
}
