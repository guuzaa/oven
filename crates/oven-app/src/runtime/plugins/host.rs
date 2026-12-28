//! Services are scoped to one approved instance. The runtime only borrows a host
//! while the application is awaiting a callback.
use super::super::shared::Shared;
use super::storage::Storage;
use async_trait::async_trait;
use futures::FutureExt;
use oven_agent::TurnContext;
use oven_plugin::{Host, Instance, Request, Result, valid_name};
use oven_proto::{AppEventKind, TurnId};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

#[derive(Debug)]
pub(in crate::runtime) struct Active {
    instance: Arc<dyn Instance>,
    shared: Weak<Shared>,
    disabled: AtomicBool,
    storage: Option<Storage>,
    workspace: oven_host::Workspace,
}

impl std::ops::Deref for Active {
    type Target = dyn Instance;
    fn deref(&self) -> &Self::Target {
        self.instance.as_ref()
    }
}

impl Active {
    pub(super) fn new(
        instance: Arc<dyn Instance>,
        shared: &Arc<Shared>,
        home: &Path,
        root: &Path,
        origin: &str,
        runtime_id: &str,
    ) -> Arc<Self> {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_owned());
        let storage = Storage::new(home, &root, origin, runtime_id, &instance.manifest().id);
        Arc::new(Self {
            instance,
            shared: Arc::downgrade(shared),
            disabled: AtomicBool::new(false),
            workspace: oven_host::Workspace::new(root),
            storage: Some(storage),
        })
    }

    pub(super) fn is_bundled(&self) -> bool {
        self.storage.is_none()
    }

    pub(super) fn bundled_command(
        instance: Arc<dyn Instance>,
        shared: &Arc<Shared>,
        root: &Path,
    ) -> Arc<Self> {
        Arc::new(Self {
            instance,
            shared: Arc::downgrade(shared),
            disabled: AtomicBool::new(false),
            workspace: oven_host::Workspace::new(root),
            storage: None,
        })
    }

    pub(in crate::runtime) fn disable(&self) {
        self.disabled.store(true, Ordering::Release);
        self.instance.disable();
    }

    pub(super) fn disabled_by_user(&self) -> bool {
        self.disabled.load(Ordering::Acquire)
    }

    pub(super) fn stopped(&self) -> bool {
        !self.active() && !self.disabled_by_user()
    }

    pub(super) async fn call(
        &self,
        key: &str,
        ctx: Value,
        args: Value,
        step: Option<&TurnContext>,
    ) -> Result<Value> {
        let host = Invocation {
            owner: self,
            turn: ctx["turn"]["id"].as_u64().map(TurnId),
            step,
            can_read: key.starts_with("tool:")
                || matches!(key, "after_tool_call" | "after_step" | "before_finish"),
            requests: AtomicUsize::new(0),
        };
        match std::panic::AssertUnwindSafe(self.invoke(key, ctx, args, &host))
            .catch_unwind()
            .await
        {
            Ok(result) => result,
            Err(_) => {
                self.instance.disable();
                Err(format!(
                    "plugin {} panicked during {key}",
                    self.manifest().id
                ))
            }
        }
    }
}

struct Invocation<'a> {
    owner: &'a Active,
    turn: Option<TurnId>,
    step: Option<&'a TurnContext>,
    can_read: bool,
    requests: AtomicUsize,
}

#[async_trait]
impl Host for Invocation<'_> {
    async fn request(&self, request: Request) -> Result<Value> {
        use oven_host::Operation::*;
        let (cap, read) = match &request {
            Request::Get(_)
            | Request::Set(..)
            | Request::Delete(_)
            | Request::Increment(..)
            | Request::Keys
            | Request::Clear => ("kv", None),
            Request::GlobalKv(_) => ("kv_global", None),
            Request::Emit(..) => ("emit", None),
            Request::Status(_) => ("status", None),
            Request::Tool(..) => ("call_tool", None),
            Request::Read(name, _) => match name.as_str() {
                "read" => ("fs", Some(Read)),
                "stat" => ("fs", Some(Stat)),
                "list" => ("fs", Some(List)),
                "glob" => ("search", Some(Glob)),
                "grep" => ("search", Some(Grep)),
                _ => return Err("unknown read operation".into()),
            },
        };
        let manifest = self.owner.manifest();
        if !self.owner.active() || !manifest.capabilities.contains(cap) {
            return Err(format!("unavailable capability {cap}"));
        }
        if self.requests.fetch_add(1, Ordering::Relaxed) >= oven_plugin::MAX_HOST_REQUESTS {
            return Err("host request limit exceeded".into());
        }
        let shared = self.owner.shared.upgrade().ok_or("session closed")?;
        let id = &manifest.id;
        match request {
            Request::Emit(name, data) => {
                if !valid_name(&name)
                    || serde_json::to_vec(&data).map_err(|e| e.to_string())?.len() > 4096
                {
                    return Err("expected an event name and up to 4 KiB of JSON".into());
                }
                shared.events.emit(AppEventKind::Plugin {
                    plugin_id: id.clone(),
                    turn_id: self.turn,
                    name,
                    data,
                });
            }
            Request::Status(text) => {
                if self.step.is_none() {
                    return Err("status requires a running step".into());
                }
                if text
                    .as_ref()
                    .is_some_and(|s| s.len() > 160 || s.contains(char::is_control))
                {
                    return Err("expected a single line up to 160 bytes".into());
                }
                shared.state.send_modify(|state| {
                    let statuses = Arc::make_mut(&mut state.plugin_status);
                    if let Some(text) = text.filter(|s| !s.trim().is_empty()) {
                        statuses.insert(id.clone(), text);
                    } else {
                        statuses.remove(id);
                    }
                });
            }
            Request::Tool(name, args) | Request::Read(name, args) => {
                let step = self
                    .step
                    .filter(|_| self.can_read)
                    .ok_or("call_tool requires tool execution or a completed step")?;
                // A synchronous gate on the same FIFO would wait for itself.
                if self
                    .owner
                    .registrations()
                    .iter()
                    .any(|r| r.kind == "hook" && r.name == "before_tool_call")
                {
                    return Err("a tool gate cannot delegate reads from the same instance".into());
                }
                if let Some(op) = read {
                    let mut input = args;
                    if !input.is_object() {
                        return Err("expected a read request".into());
                    }
                    if matches!(op, Glob | Grep) {
                        let spec = oven_js::bundled::definition(oven_js::bundled::gate(op.name()));
                        let default = spec.limit.ok_or("missing search limit")? as u64;
                        input["limit"] =
                            json!(input["limit"].as_u64().unwrap_or(default).min(65536));
                        if let Some(bytes) = spec.line_bytes {
                            input["line_bytes"] = json!(bytes);
                        }
                    }
                    let data = self
                        .owner
                        .workspace
                        .invoke(self, op, &input, &step.cancellation)
                        .await?;
                    if serde_json::to_vec(&data).map_err(|e| e.to_string())?.len() > 65536 {
                        return Err("structured result exceeds 64 KiB, reduce limit".into());
                    }
                    return Ok(data);
                }
                return Ok(match step.call_read_tool(&name, &args).await {
                    Ok(output) => json!({"ok":true,"output":output}),
                    Err(error) => json!({"ok":false,"error":error}),
                });
            }
            request => {
                let storage = self
                    .owner
                    .storage
                    .as_ref()
                    .ok_or("bundled command has no plugin storage")?;
                let cancel = self.step.map_or_else(
                    || shared.shutdown.child_token(),
                    |step| step.cancellation.child_token(),
                );
                return storage.request(request, cancel).await;
            }
        }
        Ok(Value::Null)
    }
}

#[async_trait]
impl oven_host::Services for Invocation<'_> {
    async fn authorize(
        &self,
        op: oven_host::Operation,
        args: &Value,
    ) -> Result<oven_host::Execution> {
        use oven_host::Operation::*;
        if !matches!(op, Read | Stat | List | Glob | Grep) {
            return Err("operation unavailable to plugin".into());
        }
        let name = oven_js::bundled::gate(op.name());
        if self
            .owner
            .shared
            .upgrade()
            .ok_or("session closed")?
            .disabled
            .iter()
            .any(|n| n == name)
        {
            return Err(format!("disabled operation: {name}"));
        }
        let mut step = self.step.ok_or("missing step")?.clone();
        step.authorize_read(name, args).await?;
        step.check_operation(name, oven_proto::ToolPermission::Read)?;
        Ok(if step.permissions().guard_context() {
            oven_host::Execution::Restricted
        } else {
            oven_host::Execution::Direct
        })
    }
    async fn session(&self, _: oven_host::Operation, _: &Value) -> Result<Value> {
        Err("session operation unavailable".into())
    }
}
