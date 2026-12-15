use crate::{
    Manifest, Registration,
    host::HostBridge,
    worker::{Call, TIMEOUT},
};
use mlua::{
    Error, Function, HookTriggers, Lua, LuaOptions, LuaSerdeExt, Result, StdLib, Table, VmState,
    chunk::ChunkMode,
};
use oven_plugin::{HOOKS, valid_name};
use serde_json::Value;
use std::{
    cell::Cell,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

fn prompt_function(lua: &Lua, template: String) -> Result<Function> {
    let count = template.matches("$ARGUMENTS").count();
    let fixed = template.len() - count * "$ARGUMENTS".len();
    lua.create_function(move |_, (_, args): (Table, String)| {
        if fixed.saturating_add(count.saturating_mul(args.len())) > 65536 {
            return Err(Error::runtime("expanded prompt exceeds 64 KiB"));
        }
        Ok(template.replace("$ARGUMENTS", &args))
    })
}

pub(crate) struct Vm {
    host: HostBridge,
    lua: Lua,
    functions: Table,
    states: Table,
    notices: Arc<AtomicU8>,
    stop: CancellationToken,
}

// The instruction hook stays installed across yields. Only charge the wall
// clock while the profile runs, including its initial script evaluation.
pub(crate) struct ExecutionClock {
    started: Instant,
    remaining: Duration,
}

impl ExecutionClock {
    pub(crate) fn pause(lua: &Lua) {
        if let Some(mut clock) = lua.app_data_mut::<Self>() {
            clock.remaining = clock.remaining.saturating_sub(clock.started.elapsed());
        }
    }

    pub(crate) fn resume(lua: &Lua) {
        if let Some(mut clock) = lua.app_data_mut::<Self>() {
            clock.started = Instant::now();
        }
    }
}

pub(crate) fn limit(lua: &Lua, cancel: CancellationToken) -> Result<()> {
    install_limit(lua, cancel, false)
}

fn install_limit(lua: &Lua, cancel: CancellationToken, cooperative: bool) -> Result<()> {
    let remaining = Cell::new(1000u32);
    lua.set_app_data(ExecutionClock {
        started: Instant::now(),
        remaining: TIMEOUT,
    });
    lua.set_global_hook(
        HookTriggers::new().every_nth_instruction(10000),
        move |lua, _| {
            let clock = lua
                .app_data_ref::<ExecutionClock>()
                .expect("installed execution clock");
            if cancel.is_cancelled()
                || clock.started.elapsed() >= clock.remaining
                || remaining.get() == 0
            {
                return Err(Error::runtime(
                    "plugin cancelled or instruction limit exceeded",
                ));
            }
            remaining.set(remaining.get() - 1);
            // Only call_async understands hook yields. Synchronous profile
            // coroutines reserve every yield for an actual host request.
            if cooperative {
                return Ok(VmState::Yield);
            }
            Ok(VmState::Continue)
        },
    )
}

impl Vm {
    pub fn load(
        source: String,
        manifest: Manifest,
        notify: impl Fn(String) + Send + 'static,
        stop: CancellationToken,
    ) -> Result<(Self, Vec<Registration>)> {
        let lua = Lua::new_with(
            StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8,
            LuaOptions::default(),
        )?;
        lua.set_memory_limit(8 * 1024 * 1024)?;
        limit(&lua, stop.clone())?;
        let env = lua.create_table()?;
        for key in [
            "assert", "error", "ipairs", "next", "pairs", "select", "tonumber", "tostring", "type",
            "math", "string", "table", "utf8", "_VERSION",
        ] {
            env.set(key, lua.globals().get::<mlua::Value>(key)?)?;
        }
        let oven = crate::host::api(&lua)?;
        oven.set("skills", lua.create_table()?)?;
        env.set("oven", oven.clone())?;
        let functions = lua.create_table()?;
        let items = Arc::new(Mutex::new(Some(Vec::new())));
        let notices = Arc::new(AtomicU8::new(0));
        if manifest.capabilities.contains("notify") {
            let count = notices.clone();
            oven.set(
                "notify",
                lua.create_function(move |_, text: String| {
                    if text.len() > 4096 {
                        return Err(Error::runtime("notification too long"));
                    }
                    if count.load(Ordering::Relaxed) >= 8 {
                        return Err(Error::runtime("too many notifications"));
                    }
                    count.fetch_add(1, Ordering::Relaxed);
                    notify(text);
                    Ok(())
                })?,
            )?;
        }
        #[cfg(test)]
        oven.set(
            "wait",
            lua.create_async_function(|_, ()| async {
                std::future::pending::<Result<()>>().await
            })?,
        )?;
        for kind in ["command", "tool", "prompt"] {
            if !manifest.capabilities.contains(kind) {
                continue;
            }
            let items = items.clone();
            let functions = functions.clone();
            let prompt = manifest.capabilities.contains("prompt");
            oven.set(
                format!("register_{kind}"),
                lua.create_function(move |lua, t: Table| {
                    let name: String = t.get("name")?;
                    let description = t.get::<Option<String>>("description")?.unwrap_or_default();
                    let key = format!("{kind}:{name}");
                    if !valid_name(&name) || functions.contains_key(key.as_str())? {
                        return Err(Error::runtime(format!("invalid or duplicate {key}")));
                    }
                    let parameters = if kind == "tool" {
                        lua.from_value(t.get("parameters")?)?
                    } else {
                        Value::Null
                    };
                    let f = match kind {
                        "tool" => t.get::<Function>("execute")?,
                        "prompt" if prompt => prompt_function(lua, t.get("template")?)?,
                        _ => t.get::<Function>("run")?,
                    };
                    items
                        .lock()
                        .unwrap()
                        .as_mut()
                        .ok_or_else(|| Error::runtime("registration closed"))?
                        .push(Registration {
                            exposure: match t
                                .get::<Option<String>>("exposure")?
                                .as_deref()
                                .unwrap_or("auto")
                            {
                                e @ ("inline" | "auto" | "deferred") => e.to_owned(),
                                _ => return Err(Error::runtime("invalid tool exposure")),
                            },
                            keywords: t
                                .get::<Option<Vec<String>>>("keywords")?
                                .unwrap_or_default(),
                            kind: kind.into(),
                            name,
                            description,
                            parameters,
                        });
                    functions.set(key, f)
                })?,
            )?;
        }
        let hooks = functions.clone();
        let entries = items.clone();
        let host = HostBridge::install(&lua, &oven, &manifest)?;
        let caps = manifest.capabilities;
        oven.set(
            "on",
            lua.create_function(move |_, (name, f): (String, Function)| {
                if !HOOKS.contains(&name.as_str())
                    || !caps.contains(&name)
                    || hooks.contains_key(name.as_str())?
                {
                    return Err(Error::runtime(format!(
                        "undeclared or duplicate hook {name}"
                    )));
                }
                entries
                    .lock()
                    .unwrap()
                    .as_mut()
                    .ok_or_else(|| Error::runtime("registration closed"))?
                    .push(Registration {
                        exposure: "auto".into(),
                        keywords: vec![],
                        kind: "hook".into(),
                        name: name.clone(),
                        description: String::new(),
                        parameters: Value::Null,
                    });
                hooks.set(name, f)
            })?,
        )?;
        lua.load(&source)
            .set_name(&manifest.id)
            .set_mode(ChunkMode::Text)
            .set_environment(env)
            .exec()?;
        let registrations = items.lock().unwrap().take().unwrap_or_default();
        let states = lua.create_table()?;
        Ok((
            Self {
                host,
                lua,
                functions,
                states,
                notices,
                stop,
            },
            registrations,
        ))
    }
    pub fn bytes(&self) -> usize {
        self.lua.used_memory()
    }
    pub async fn run(&self, job: &Call) -> Result<Value> {
        if job.key.is_empty() {
            self.states.raw_remove("turn")?;
            return Ok(Value::Null);
        }
        self.host.bind(job.bridge.clone());
        self.notices.store(0, Ordering::Relaxed);
        install_limit(&self.lua, job.cancel.clone(), true)?;
        let f: Function = self.functions.get(job.key.as_str())?;
        let ctx = match self.lua.to_value(&job.ctx)? {
            mlua::Value::Table(t) => t,
            _ => self.lua.create_table()?,
        };
        for scope in ["session", "agent", "turn"] {
            let t = ctx
                .get::<Option<Table>>(scope)?
                .map_or_else(|| self.lua.create_table(), Ok)?;
            let id = t.get::<mlua::Value>("id")?;
            let state = match self.states.get::<Option<Table>>(scope)? {
                Some(old) if old.get::<mlua::Value>("id")? == id => old,
                _ => {
                    let s = self.lua.create_table()?;
                    s.set("id", id)?;
                    s.set("data", self.lua.create_table()?)?;
                    self.states.set(scope, s.clone())?;
                    s
                }
            };
            t.set("state", state.get::<Table>("data")?)?;
            ctx.set(scope, t)?;
        }
        let args = self.lua.to_value(&job.args)?;
        let output = if job.key.starts_with("tool:") {
            f.call_async((args, ctx)).await?
        } else {
            f.call_async((ctx, args)).await?
        };
        if self.stop.is_cancelled() {
            return Err(Error::runtime("plugin disabled"));
        }
        self.lua.from_value(output)
    }
}
