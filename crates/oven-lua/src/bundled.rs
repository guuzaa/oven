//! Compiled-in scripts only. A call owns a Lua coroutine, never a VM lock,
//! across an await. Dropping the driver also drops the suspended call.
use mlua::{Function, Lua, LuaSerdeExt, Table, Thread, Value as LuaValue};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    sync::{Arc, LazyLock},
};

#[derive(Clone, Deserialize, Debug)]
pub struct Definition {
    pub description: String,
    pub parameters: Arc<Value>,
    pub operations: Vec<String>,
    pub service: Option<String>,
    pub delegate: Option<String>,
    #[serde(default)]
    pub gates: Vec<String>,
    pub limit: Option<usize>,
    pub line_bytes: Option<usize>,
    pub note: Option<String>,
    #[serde(default)]
    pub exclusive: bool,
    #[serde(default)]
    pub driver_only: bool,
    #[serde(default)]
    pub plan_only: bool,
}

struct Tools {
    lua: Lua,
    table: Table,
}
impl Tools {
    fn load() -> mlua::Result<Self> {
        // Even the bundled definitions only get computation and coroutine
        // primitives. All I/O must pass through an authorized request.
        use mlua::{LuaOptions, StdLib};
        let lua = Lua::new_with(
            StdLib::COROUTINE | StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8,
            LuaOptions::default(),
        )?;
        for key in ["dofile", "loadfile", "load"] {
            lua.globals().raw_remove(key)?;
        }
        lua.globals().set("null", lua.null())?;
        lua.globals().set(
            "array",
            lua.create_function(|lua, ()| {
                let t = lua.create_table()?;
                t.set_metatable(Some(lua.array_metatable()))?;
                Ok(t)
            })?,
        )?;
        lua.globals().set(
            "is_array",
            lua.create_function(|lua, t: Table| Ok(t.metatable() == Some(lua.array_metatable())))?,
        )?;
        let table = lua
            .load(include_str!(concat!(env!("OUT_DIR"), "/tools.lua")))
            .set_name("runtime/tools")
            .eval()?;
        Ok(Self { lua, table })
    }
}
thread_local! { static TOOLS: Tools = Tools::load().expect("bundled Lua tools"); }

pub static DEFINITIONS: LazyLock<BTreeMap<String, Definition>> = LazyLock::new(|| {
    TOOLS
        .with(|vm| -> mlua::Result<_> {
            vm.table
                .clone()
                .pairs::<String, Table>()
                .map(|pair| {
                    let (name, t) = pair?;
                    let fields = vm.lua.create_table()?;
                    for pair in t.pairs::<String, LuaValue>() {
                        let (key, v) = pair?;
                        if !v.is_function() && key != "name" {
                            fields.set(key, v)?;
                        }
                    }
                    Ok((name, vm.lua.from_value(LuaValue::Table(fields))?))
                })
                .collect()
        })
        .expect("bundled tool declarations")
});

/// Canonical identity for hooks and disabled-operation filters. This is
/// metadata, independent of which model tools are mounted in this session.
pub fn gate(operation: &str) -> &str {
    DEFINITIONS
        .iter()
        .find(|(_, def)| def.gates.iter().any(|op| op == operation))
        .map_or(operation, |(name, _)| name)
}

pub fn definition(name: &str) -> &'static Definition {
    &DEFINITIONS[name]
}

/// Give each catalog its own schema, even when several sessions share a VM.
pub fn configure(name: &str, roles: &Value) -> mlua::Result<Definition> {
    TOOLS.with(|vm| {
        let mut d = definition(name).clone();
        if let Some(f) = vm
            .table
            .get::<Table>(name)?
            .get::<Option<Function>>("configure")?
        {
            let schema = vm.lua.to_value(&d.parameters)?;
            d.description = f.call((d.description, schema.clone(), vm.lua.to_value(roles)?))?;
            d.parameters = vm.lua.from_value(schema)?;
        }
        Ok(d)
    })
}

pub fn inspect<T: DeserializeOwned>(
    name: &str,
    method: &str,
    args: &Value,
    preview: bool,
    ctx: &Value,
) -> Result<T, String> {
    TOOLS
        .with(|vm| -> mlua::Result<T> {
            let f = vm.table.get::<Table>(name)?.get::<Function>(method)?;
            vm.lua
                .from_value(f.call((vm.lua.to_value(args)?, preview, vm.lua.to_value(ctx)?))?)
        })
        .map_err(message)
}
fn message(e: mlua::Error) -> String {
    match e {
        mlua::Error::RuntimeError(s) => s.split("\nstack traceback:").next().unwrap_or(&s).into(),
        other => other.to_string(),
    }
}

pub struct Execution {
    lua: Lua,
    thread: Thread,
    render: Option<Function>,
}
pub enum Step {
    Request(String, Value),
    Finished(String, Option<String>),
    Data(Value),
}
impl Execution {
    pub fn start(name: &str, args: &Value, ctx: &Value, raw: bool) -> Result<(Self, Step), String> {
        TOOLS
            .with(|vm| -> mlua::Result<_> {
                let t = vm.table.get::<Table>(name)?;
                let f = t.get::<Function>("execute")?;
                let render = t.get::<Option<Function>>("render")?;
                Self::begin(vm.lua.clone(), f, render, args, ctx, Some(t), raw)
            })
            .map_err(message)
    }
    pub(crate) fn begin(
        lua: Lua,
        f: Function,
        render: Option<Function>,
        args: &Value,
        ctx: &Value,
        spec: Option<Table>,
        raw: bool,
    ) -> mlua::Result<(Self, Step)> {
        let thread = lua.create_thread(f)?;
        let result = thread.resume((lua.to_value(args)?, lua.to_value(ctx)?, spec))?;
        let call = Self {
            lua,
            thread,
            render,
        };
        let state = call.unpack(result, raw)?;
        Ok((call, state))
    }
    pub fn resume(&self, value: &Value, raw: bool) -> Result<Step, String> {
        crate::vm::ExecutionClock::resume(&self.lua);
        self.lua
            .to_value(value)
            .and_then(|v| self.thread.resume(v))
            .and_then(|pair| self.unpack(pair, raw))
            .map_err(message)
    }
    fn unpack(&self, (value, second): (LuaValue, LuaValue), raw: bool) -> mlua::Result<Step> {
        if self.thread.is_resumable() {
            crate::vm::ExecutionClock::pause(&self.lua);
            return Ok(Step::Request(
                self.lua.from_value(value)?,
                self.lua.from_value(second)?,
            ));
        }
        if raw {
            return Ok(Step::Data(self.lua.from_value(value)?));
        }
        let text = match &self.render {
            Some(f) => f.call(value)?,
            None => self.lua.from_value(value)?,
        };
        Ok(Step::Finished(text, self.lua.from_value(second)?))
    }
}

#[cfg(test)]
mod test {
    use super::*;
    #[test]
    fn defaults_resolve_to_executable_scripts() {
        let profile = crate::profile::load(true, "").unwrap();
        for name in &profile.tools {
            let d = definition(name);
            assert!(
                d.parameters["type"] == "object" && !d.operations.is_empty(),
                "{name}"
            );
        }
        assert_eq!(profile.tools.len(), DEFINITIONS.len());
    }
}
