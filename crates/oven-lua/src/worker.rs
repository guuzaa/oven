use crate::{Manifest, Result, vm::Vm};
use oven_plugin::{Host, Instance, Registration, Request};
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

type Start = Box<dyn FnOnce() + Send>;

#[derive(Debug)]
struct Executor(mpsc::Sender<Start>);

impl Executor {
    // Keep no runtime or thread alive when the last plugin goes away.
    fn acquire() -> Result<Arc<Self>> {
        use std::sync::{Mutex, Weak};
        static ACTIVE: Mutex<Weak<Executor>> = Mutex::new(Weak::new());
        let mut slot = ACTIVE.lock().map_err(|_| "plugin executor poisoned")?;
        if let Some(active) = slot.upgrade() {
            return Ok(active);
        }
        let (tx, mut rx) = mpsc::channel::<Start>(64);
        let runtime = tokio::runtime::Builder::new_current_thread()
            // Poll incoming calls between slices of a CPU-bound callback.
            .global_queue_interval(2)
            .enable_time()
            .build()
            .map_err(|e| e.to_string())?;
        std::thread::Builder::new()
            .name("oven-lua".into())
            .spawn(move || {
                runtime.block_on(async move {
                    while let Some(start) = rx.recv().await {
                        start();
                    }
                });
            })
            .map_err(|e| e.to_string())?;
        let active = Arc::new(Self(tx));
        *slot = Arc::downgrade(&active);
        Ok(active)
    }
}

const QUEUE: usize = 16;
pub(crate) const TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Default, Clone, Debug)]
pub struct CallPath(Vec<String>);
impl CallPath {
    pub fn enter(&self, id: &str) -> Result<Self> {
        let mut chain = self.clone();
        chain.0.push(id.to_owned());
        if self.0.iter().any(|s| s == id) {
            return Err(format!("recursive plugin call: {}", chain.0.join(" -> ")));
        }
        Ok(chain)
    }
}

pub(crate) type Bridge = mpsc::Sender<(Request, oneshot::Sender<Result<Value>>)>;

pub(crate) struct Call {
    pub bridge: Option<Bridge>,
    pub key: String,
    pub ctx: Value,
    pub args: Value,
    pub cancel: CancellationToken,
    reply: oneshot::Sender<Result<Value>>,
}

#[derive(Debug)]
pub struct PluginHandle {
    pub manifest: Manifest,
    pub registrations: Vec<Registration>,
    pub bytes: usize,
    needs_host: bool,
    queue: mpsc::Sender<Call>,
    _executor: Arc<Executor>,
    stop: CancellationToken,
}

impl Drop for PluginHandle {
    fn drop(&mut self) {
        self.disable();
    }
}

impl PluginHandle {
    /// Load the same immutable source snapshot that the host approved.
    pub async fn load(
        source: String,
        notify: impl Fn(String) + Send + 'static,
    ) -> Result<Arc<Self>> {
        let manifest = Manifest::parse(&source)?;
        let meta = manifest.clone();
        let (queue, mut rx) = mpsc::channel::<Call>(QUEUE);
        let (ready, loaded) = oneshot::channel();
        let stop = CancellationToken::new();
        let shutdown = stop.clone();
        let guard = stop.clone().drop_guard();
        let executor = Executor::acquire()?;
        executor
            .0
            .try_send(Box::new(move || {
                let (vm, items) = match Vm::load(source, meta, notify, shutdown.clone()) {
                    Ok(v) => v,
                    Err(e) => {
                        let _ = ready.send(Err(e.to_string()));
                        return;
                    }
                };
                if ready.send(Ok((items, vm.bytes()))).is_err() {
                    return;
                }
                tokio::spawn(async move {
                    loop {
                        let job = tokio::select! {
                            biased;
                            _ = shutdown.cancelled() => break,
                            job = rx.recv() => match job { Some(job) => job, None => break },
                        };
                        let result = tokio::select! {
                            biased;
                            _ = shutdown.cancelled() => break,
                            _ = job.cancel.cancelled() => continue,
                            res = tokio::time::timeout(TIMEOUT, vm.run(&job)) => match res {
                                Ok(out) => out.map_err(|e|format!("{}: {e}", job.key)),
                                Err(_) => Err(format!("{} timed out", job.key))
                            }
                        };
                        let _ = job.reply.send(result);
                    }
                });
            }))
            .map_err(|e| e.to_string())?;
        let (registrations, bytes) = tokio::time::timeout(TIMEOUT, loaded)
            .await
            .map_err(|_| "plugin load timed out")?
            .map_err(|_| "plugin worker stopped")??;
        guard.disarm();
        Ok(Arc::new(Self {
            needs_host: manifest.capabilities.iter().any(|cap| {
                matches!(
                    cap.as_str(),
                    "kv" | "call_tool" | "fs" | "search" | "emit" | "status"
                )
            }),
            manifest,
            registrations,
            _executor: executor,
            bytes,
            queue,
            stop,
        }))
    }
    pub fn disable(&self) {
        self.stop.cancel()
    }
    pub async fn closed(&self) {
        self.queue.closed().await;
    }
    pub fn active(&self) -> bool {
        !self.stop.is_cancelled() && !self.queue.is_closed()
    }
    /// Enqueue cleanup after the last callback without waiting on another VM.
    pub fn release_turn(&self) {
        let (reply, _) = oneshot::channel();
        let _ = self.queue.try_send(Call {
            bridge: None,
            key: String::new(),
            ctx: Value::Null,
            args: Value::Null,
            cancel: self.stop.clone(),
            reply,
        });
    }
    pub async fn call(&self, key: &str, ctx: Value, args: Value) -> Result<Value> {
        self.call_from(&CallPath::default(), key, ctx, args).await
    }
    pub async fn call_from(
        &self,
        parent: &CallPath,
        key: &str,
        ctx: Value,
        args: Value,
    ) -> Result<Value> {
        self.dispatch(parent, key, ctx, args, None).await
    }
    async fn dispatch(
        &self,
        parent: &CallPath,
        key: &str,
        ctx: Value,
        args: Value,
        host: Option<&dyn Host>,
    ) -> Result<Value> {
        if !self.active() {
            return Err("plugin disabled".into());
        }
        let _path = parent.enter(&self.manifest.id)?;
        let cancel = self.stop.child_token();
        let _guard = cancel.clone().drop_guard();
        let (reply, result) = oneshot::channel();
        let (bridge, receiver) = if self.needs_host && host.is_some() {
            let (tx, rx) = mpsc::channel(1);
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };
        self.queue
            .try_send(Call {
                bridge,
                key: key.into(),
                ctx,
                args,
                cancel,
                reply,
            })
            .map_err(|e| e.to_string())?;
        // Poll host work on the caller's runtime. The VM thread can service other sessions.
        let serve = async {
            if let (Some(host), Some(mut rx)) = (host, receiver) {
                while let Some((request, reply)) = rx.recv().await {
                    let _ = reply.send(host.request(request).await);
                }
            }
            std::future::pending::<()>().await
        };
        tokio::select! {
            biased;
            _=self.stop.cancelled()=>Err("plugin disabled".into()),
            r=tokio::time::timeout(TIMEOUT,result)=>r.map_err(|_|"plugin timed out")?.map_err(|_|"plugin worker stopped".to_owned())?,
            ()=serve=>unreachable!(),
        }
    }
}

pub struct LuaRuntime;

#[async_trait::async_trait]
impl oven_plugin::Runtime for LuaRuntime {
    fn id(&self) -> &'static str {
        "lua"
    }
    fn supports(&self, path: &std::path::Path) -> bool {
        path.extension().is_some_and(|v| v == "lua" || v == "md")
            || path.join("plugin.toml").is_file()
    }
    fn snapshot(&self, path: &std::path::Path) -> Result<(Manifest, String)> {
        let source = crate::package::source(path)?;
        Ok((Manifest::parse(&source)?, source))
    }

    async fn load(
        &self,
        source: String,
        notify: Box<dyn Fn(String) + Send>,
    ) -> Result<Arc<dyn Instance>> {
        Ok(PluginHandle::load(source, notify).await?)
    }
}

#[async_trait::async_trait]
impl Instance for PluginHandle {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }
    fn registrations(&self) -> &[Registration] {
        &self.registrations
    }
    fn active(&self) -> bool {
        self.active()
    }
    fn disable(&self) {
        self.disable()
    }
    fn release_turn(&self) {
        self.release_turn()
    }
    async fn invoke(&self, key: &str, ctx: Value, args: Value, host: &dyn Host) -> Result<Value> {
        self.dispatch(&CallPath::default(), key, ctx, args, Some(host))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::{CallPath, PluginHandle, QUEUE};
    use serde_json::{Value, json};
    use tokio::sync::mpsc;

    const SCRIPT: &str = r#"
-- @plugin test
-- @api 1
-- @capabilities command, tool, notify
oven.register_command({name="wait",run=function(ctx,args)
    oven.notify("started")
    if args=="wait" then oven.wait() end
    while true do end
end})
oven.register_tool({name="echo",parameters={type="object"}, execute=function(args,ctx)
    ctx.turn.state.calls=(ctx.turn.state.calls or 0)+1
    return {args=args,count=ctx.turn.state.calls}
end})
"#;
    #[tokio::test]
    async fn paired_calls_scoped_state_and_cycles() {
        let h = PluginHandle::load(SCRIPT.into(), |_| {}).await.unwrap();
        let ctx = json!({"turn":{"id":1}});
        let (a, b) = tokio::join!(
            h.call("tool:echo", ctx.clone(), json!("a")),
            h.call("tool:echo", ctx, json!("b"))
        );
        assert_eq!(a.unwrap()["args"], "a");
        assert_eq!(b.unwrap()["args"], "b");
        let result = h
            .call("tool:echo", json!({"turn":{"id":2}}), json!("c"))
            .await
            .unwrap();
        assert_eq!(result["count"], 1);
        let parent = CallPath::default().enter("test").unwrap();
        for path in [parent.clone(), parent.enter("other").unwrap()] {
            assert!(
                h.call_from(&path, "tool:echo", Value::Null, Value::Null)
                    .await
                    .unwrap_err()
                    .contains("recursive")
            );
        }
        assert!(h.call("tool:echo", Value::Null, json!(1)).await.is_ok());
    }

    #[tokio::test]
    #[ignore = "host timing"]
    async fn bench_shared_vm_latency() {
        use std::time::Instant;
        let (tx, mut started) = mpsc::unbounded_channel();
        let busy = PluginHandle::load(
            SCRIPT.replace(
                "while true do end",
                "local n=0 for i=1,3000000 do n=n+i end return n",
            ),
            move |_| {
                let _ = tx.send(());
            },
        )
        .await
        .unwrap();
        let mut others = Vec::new();
        for _ in 0..31 {
            others.push(PluginHandle::load(SCRIPT.into(), |_| {}).await.unwrap());
        }
        let mut times = vec![];
        for _ in 0..12 {
            let vm = busy.clone();
            let pending = tokio::spawn(async move {
                vm.call("command:wait", Value::Null, json!("compute"))
                    .await
                    .unwrap()
            });
            started.recv().await.unwrap();
            let start = Instant::now();
            let mut calls = tokio::task::JoinSet::new();
            for vm in &others {
                let vm = vm.clone();
                calls.spawn(async move {
                    vm.call("tool:echo", Value::Null, json!("ok"))
                        .await
                        .unwrap();
                    start.elapsed()
                });
            }
            while let Some(res) = calls.join_next().await {
                times.push(res.unwrap());
            }
            assert_eq!(pending.await.unwrap(), json!(4500001500000u64));
        }
        times.sort();
        eprintln!(
            "31 peers: p50={:?} p99={:?}",
            times[times.len() / 2],
            times[times.len() * 99 / 100]
        );
    }

    #[tokio::test]
    async fn cooperative_yields_preserve_the_instruction_budget() {
        let h = PluginHandle::load(SCRIPT.into(), |_| {}).await.unwrap();
        let error = h
            .call("command:wait", Value::Null, json!("spin"))
            .await
            .unwrap_err();
        assert!(error.contains("instruction limit exceeded"), "{error}");
        assert_eq!(
            h.call("tool:echo", Value::Null, json!(42)).await.unwrap()["args"],
            42
        );
    }

    #[tokio::test]
    async fn cancellation_interrupts_async_and_cpu_callbacks() {
        for arg in ["wait", "spin"] {
            let (tx, mut started) = mpsc::unbounded_channel();
            let h = PluginHandle::load(SCRIPT.into(), move |s| {
                let _ = tx.send(s);
            })
            .await
            .unwrap();
            let instance = h.clone();
            let pending = tokio::spawn(async move {
                instance.call("command:wait", Value::Null, json!(arg)).await
            });
            assert_eq!(started.recv().await.as_deref(), Some("started"));
            pending.abort();
            assert!(pending.await.unwrap_err().is_cancelled());
            assert!(h.call("tool:echo", Value::Null, json!(1)).await.is_ok());
        }
    }

    #[tokio::test]
    async fn disable_with_full_queue() {
        let (tx, mut started) = mpsc::unbounded_channel();
        let h = PluginHandle::load(SCRIPT.into(), move |s| {
            let _ = tx.send(s);
        })
        .await
        .unwrap();
        let instance = h.clone();
        let pending = tokio::spawn(async move {
            instance
                .call("command:wait", Value::Null, json!("wait"))
                .await
        });
        assert!(started.recv().await.is_some());
        let mut jobs = Vec::new();
        for _ in 0..QUEUE {
            let instance = h.clone();
            jobs.push(tokio::spawn(async move {
                instance.call("tool:echo", Value::Null, Value::Null).await
            }));
        }
        tokio::time::timeout(std::time::Duration::from_secs(1), async {
            while h.queue.capacity() != 0 {
                tokio::task::yield_now().await
            }
        })
        .await
        .unwrap();
        assert!(h.call("tool:echo", Value::Null, Value::Null).await.is_err());
        let other = PluginHandle::load(SCRIPT.into(), |_| {}).await.unwrap();
        assert_eq!(
            other
                .call("tool:echo", Value::Null, json!("other"))
                .await
                .unwrap()["args"],
            "other"
        );
        h.disable();
        jobs.push(pending);
        for job in jobs {
            assert!(job.await.unwrap().is_err());
        }
        h.queue.closed().await;
    }

    #[tokio::test]
    async fn rejects_runaway_and_incomplete_initialization() {
        for code in [
            "while true do end",
            "return string.rep('a', 12000000)",
            "oven.on('before_finish', function() end)",
            "assert(io or os or debug or load or require or dofile)",
        ] {
            assert!(
                PluginHandle::load(format!("{SCRIPT}\n{code}"), |_| {})
                    .await
                    .is_err(),
                "{code}"
            );
        }
    }

    #[tokio::test]
    async fn explicit_json_shapes_and_expansion_limit() {
        let h = PluginHandle::load(
            r#"-- @plugin shapes
-- @api 1
-- @capabilities command, prompt
oven.register_command({name="shape", run=function() return {oven.null, oven.array(), {}} end})
oven.register_prompt({name="double", template="$ARGUMENTS$ARGUMENTS"})"#
                .into(),
            |_| {},
        )
        .await
        .unwrap();
        assert_eq!(
            h.call("command:shape", Value::Null, Value::Null)
                .await
                .unwrap(),
            json!([null, [], {}])
        );
        assert!(
            h.call("prompt:double", Value::Null, json!("测".repeat(12000)))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn finish_timeout_releases_the_vm_for_the_next_callback() {
        let plugin = PluginHandle::load(
            r#"-- @plugin timeout
-- @api 1
-- @capabilities before_finish
oven.on("before_finish", function(ctx)
    if ctx.index == 1 then oven.wait() end
    return {action="accept"}
end)"#
                .into(),
            |_| {},
        )
        .await
        .unwrap();
        let error = plugin
            .call("before_finish", json!({"index":1}), Value::Null)
            .await
            .unwrap_err();
        assert!(error.contains("timed out"), "{error}");
        let next = plugin
            .call("before_finish", json!({"index":2}), Value::Null)
            .await
            .unwrap();
        assert_eq!(next["action"], "accept");
    }
}
