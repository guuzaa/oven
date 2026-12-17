//! A fresh VM per execution keeps profile callbacks independent. The caller
//! owns the host future, so dropping the caller also closes the reply channel.
use crate::{Budget, LIMIT, engine, envelope, err, initialize, tool_error};
use oven_plugin::{MAX_HOST_REQUESTS, Result};
use rquickjs::{CatchResultExt, Context, Function, Object, Promise};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
    time::Instant,
};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

type Transport = mpsc::Sender<(String, Value, oneshot::Sender<Result<Value>>)>;
const PROFILE: &str = include_str!("../../../runtime/js/profile.js");

fn prompts() -> Value {
    json!({
    "system":include_str!("../../../runtime/prompts/system_prompt.md"),
    "main":include_str!("../../../runtime/prompts/top_level.md"),
    "plan":include_str!("../../../runtime/prompts/plan.md"),
    "ask":include_str!("../../../runtime/prompts/ask.md"),
    "memory":include_str!("../../../runtime/prompts/memory.md")
    })
}

#[derive(Debug, Clone, Default)]
pub struct Profile {
    pub defaults: bool,
    pub source: Arc<str>,
}
impl Profile {
    pub fn declarations(&self) -> Result<Value> {
        let text = evaluate(Some(self), None, None, CancellationToken::new())?;
        serde_json::from_str(&text).map_err(err)
    }
}
struct Invocation {
    name: String,
    input: String,
    raw: bool,
}

fn bundled_request(
    send: &impl Fn(String, Value) -> Result<Value>,
    op: String,
    data: String,
    body: Option<String>,
) -> Vec<String> {
    let mut reply = Vec::new();
    let result = serde_json::from_str(&data)
        .map_err(err)
        .and_then(|mut input: Value| {
            if let Some(body) = body {
                input[if op == "text.batch" {
                    "text"
                } else {
                    "content"
                }] = Value::String(body);
            }
            let field = match op.as_str() {
                "fs.snapshot" => Some("content"),
                "text.batch" => Some("text"),
                _ => None,
            };
            let mut output = send(op, input)?;
            if let Some(key) = field
                && let Some(text) = output.get_mut(key)
                && let Value::String(s) = text.take()
            {
                reply.push(s);
            }
            Ok(output)
        });
    reply.insert(0, envelope(result));
    reply
}

struct Vm {
    clock: Rc<RefCell<Budget>>,
    runtime: rquickjs::Runtime,
    context: Context,
}
impl Vm {
    fn new(cancel: CancellationToken) -> Result<Self> {
        let clock = Rc::new(RefCell::new(Budget::new(cancel)));
        let (runtime, context) = engine(clock.clone())?;
        Ok(Self {
            clock,
            runtime,
            context,
        })
    }
    fn bundled(cancel: CancellationToken) -> Result<Self> {
        let vm = Self::new(cancel)?;
        // Only these immutable scripts process large file snapshots.
        vm.runtime.set_memory_limit(256 * 1024 * 1024);
        vm.context.with(|ctx| -> Result<()> {
            ctx.eval::<(), _>(crate::bundled::TOOLS)
                .catch(&ctx)
                .map_err(err)?;
            let html: Function = ctx
                .eval(include_str!("../../../runtime/js/html.js"))
                .catch(&ctx)
                .map_err(err)?;
            ctx.globals().set("html", html).map_err(err)
        })?;
        Ok(vm)
    }
    fn run(
        &self,
        profile: Option<&Profile>,
        call: Option<Invocation>,
        transport: Option<Transport>,
    ) -> Result<String> {
        let active = Rc::new(Cell::new(false));
        let enabled = active.clone();
        let clock = self.clock.clone();
        let result = self.context.with(|ctx| {
            let send = move |op: String, input: Value| -> Result<Value> {
                if !enabled.get() || clock.borrow().expired() {
                    return Err("inactive operation".into());
                }
                let tx = transport.as_ref().ok_or("host unavailable")?;
                let (reply, result) = oneshot::channel();
                let since = Instant::now();
                tx.blocking_send((op, input, reply)).map_err(err)?;
                let result = result.blocking_recv().map_err(err)?;
                clock.borrow_mut().deadline += since.elapsed();
                result
            };
            let api: Object = if let Some(p) = profile {
                if p.source.len() > LIMIT {
                    return Err("runtime.js exceeds 256 KiB".into());
                }
                let bridge = Function::new(ctx.clone(), move |op: String, data: String| {
                    envelope(
                        serde_json::from_str(&data)
                            .map_err(err)
                            .and_then(|input| send(op, input)),
                    )
                })
                .map_err(err)?;
                let init: Function = ctx.eval(PROFILE).catch(&ctx).map_err(err)?;
                let api = init
                    .call((
                        ctx.json_parse(prompts().to_string()).map_err(err)?,
                        p.defaults,
                        bridge,
                    ))
                    .catch(&ctx)
                    .map_err(err)?;
                initialize(&ctx, &p.source)?;
                if self.clock.borrow().rejected {
                    return Err("rejected profile initialization".into());
                }
                api
            } else {
                // Move full file strings separately, avoiding JSON escaping on both paths.
                let bridge = Function::new(
                    ctx.clone(),
                    move |op: String, data: String, body: Option<String>| {
                        bundled_request(&send, op, data, body)
                    },
                )
                .map_err(err)?;
                let init: Function = ctx.globals().get("init").map_err(err)?;
                let html: Function = ctx.globals().get("html").map_err(err)?;
                let bytes = Function::new(ctx.clone(), |v: String| v.len()).map_err(err)?;
                init.call((bridge, html, bytes)).catch(&ctx).map_err(err)?
            };
            if let Some(job) = call {
                let run: Function = api.get("run").map_err(err)?;
                active.set(true);
                let promise: Promise = run
                    .call((job.name, job.input, job.raw))
                    .catch(&ctx)
                    .map_err(err)?;
                promise.finish::<String>().catch(&ctx).map_err(tool_error)
            } else {
                api.get::<_, Function>("profile")
                    .map_err(err)?
                    .call(())
                    .catch(&ctx)
                    .map_err(err)
            }
        });
        if self.runtime.is_job_pending() {
            return Err("detached JS jobs disabled".into());
        }
        result
    }
}

thread_local! { static TRUSTED:RefCell<Option<Vm>>=const{RefCell::new(None)}; }
fn evaluate(
    profile: Option<&Profile>,
    call: Option<Invocation>,
    transport: Option<Transport>,
    cancel: CancellationToken,
) -> Result<String> {
    if profile.is_some() {
        return Vm::new(cancel)?.run(profile, call, transport);
    }
    TRUSTED.with(|slot| {
        let vm = match slot.take() {
            Some(vm) => vm,
            None => Vm::bundled(cancel.clone())?,
        };
        *vm.clock.borrow_mut() = Budget::new(cancel);
        let result = vm.run(None, call, transport);
        if result.is_ok() {
            slot.replace(Some(vm));
        }
        result
    })
}

pub struct Tool<'a> {
    pub profile: &'a Profile,
    pub name: &'a str,
    pub source: &'a str,
    pub render: bool,
}
impl Tool<'_> {
    pub async fn execute<F: Future<Output = Result<Value>> + Send>(
        &self,
        args: &Value,
        ctx: &Value,
        cancel: &CancellationToken,
        mut request: impl FnMut(String, Value) -> F,
    ) -> Result<(String, Option<String>)> {
        if cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        let cancel = cancel.child_token();
        let _guard = cancel.clone().drop_guard();
        let token = cancel.clone();
        let (tx, mut rx) = mpsc::channel::<(String, Value, oneshot::Sender<Result<Value>>)>(1);
        let profile = self.profile.clone();
        let name = self.name.to_owned();
        let source = self.source.to_owned();
        let render = self.render;
        let input = json!([args, ctx]).to_string();
        let mut work = tokio::task::spawn_blocking(move || {
            let script = source == "script";
            let call = Invocation {
                name: if script { name.clone() } else { source },
                input,
                raw: render,
            };
            let mut text = evaluate(
                script.then_some(&profile),
                Some(call),
                Some(tx),
                token.clone(),
            )?;
            if render {
                let call = Invocation {
                    name,
                    input: text,
                    raw: false,
                };
                text = evaluate(Some(&profile), Some(call), None, token)?;
            }
            serde_json::from_str(&text).map_err(err)
        });
        let serve = async {
            for _ in 0..MAX_HOST_REQUESTS {
                let Some((op, input, reply)) = rx.recv().await else {
                    break;
                };
                if cancel.is_cancelled() {
                    return Err("cancelled".into());
                }
                let response = request(op, input).await;
                if cancel.is_cancelled() {
                    return Err("cancelled".into());
                }
                let _ = reply.send(response);
            }
            if rx.recv().await.is_some() {
                return Err("host request limit exceeded".into());
            }
            std::future::pending().await
        };
        tokio::select! {
        biased;
        _=cancel.cancelled()=>Err("cancelled".into()),
        result=&mut work=>result.map_err(err)?,
        result=serve=>result,
        }
    }
}
