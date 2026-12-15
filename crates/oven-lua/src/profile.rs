//! User profiles declare tools at startup. Executors run in isolated states and can
//! suspend on named host requests. Lua never receives direct system access.
use crate::vm::limit;
use mlua::{Function, Lua, LuaSerdeExt, Table, chunk::ChunkMode};
use oven_plugin::{
    checklist::{Checklist, Decision, Phase, Policy},
    valid_name,
};
use serde::Deserialize;
use std::sync::{Arc, LazyLock};
use tokio_util::sync::CancellationToken;

#[derive(Deserialize, Debug, Default, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct Profile {
    #[serde(deserialize_with = "crate::commands::deserialize")]
    pub commands: Vec<(String, String)>,
    pub tools: Vec<String>,
    pub modes: Vec<Mode>,
    pub agents: Vec<Role>,
    pub prompt: Prompt,
    pub checklist: Option<Todo>,
    pub bindings: Vec<Binding>,
}
#[derive(Deserialize, Debug, Default, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct Prompt {
    pub system: String,
    pub main: String,
    pub context: bool,
    pub memory: String,
}
#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub exposure: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    pub name: String,
    pub execute: String,
    pub description: Option<String>,
    custom_render: bool,
    #[serde(default)]
    pub operations: Vec<String>,
    pub parameters: Option<Arc<serde_json::Value>>,
    #[serde(skip)]
    pub script: Option<Callback>,
    #[serde(skip)]
    pub renderer: Option<Callback>,
}
#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Mode {
    pub name: String,
    #[serde(default)]
    pub instructions: String,
    pub tools: Option<Vec<String>>,
}
#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Role {
    pub name: String,
    pub description: String,
    pub read_only: bool,
    pub instructions: String,
    pub tools: Option<Vec<String>>,
}
#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Todo {
    pub mode: String,
    pub after: u8,
    pub dismiss_finished: bool,
    pub show_changes: bool,
    pub reminder: Option<String>,
}
thread_local! {
    static WORKFLOW:(Lua,Function)={
        let lua=Lua::new();
        let f=lua.load(include_str!("../../../runtime/workflows/todo.lua")).eval().expect("embedded checklist policy");
        (lua,f)
    };
}
impl Policy for Todo {
    fn evaluate(&self, s: Checklist<'_>) -> Decision<'_> {
        let phase = match s.phase {
            Phase::Begin => "begin",
            Phase::Request => "request",
            Phase::Accepted => "accepted",
            Phase::Round => "round",
        };
        let (misses, due, show, dismiss): (u8, bool, bool, bool) = WORKFLOW
            .with(|(_, f)| {
                f.call((
                    phase,
                    s.mode == self.mode,
                    s.misses,
                    self.after,
                    s.nonempty,
                    s.finished,
                    s.changed,
                    self.show_changes,
                    self.dismiss_finished,
                ))
            })
            .expect("embedded checklist decision");
        Decision {
            misses,
            show,
            dismiss,
            reminder: due.then(|| {
                self.reminder
                    .as_deref()
                    .unwrap_or(include_str!("../../../runtime/prompts/plan_reminder.md").trim_end())
            }),
        }
    }
}

static DEFAULT: LazyLock<Arc<Profile>> =
    LazyLock::new(|| Arc::new(compile(true, "").expect("embedded runtime")));
pub fn load(defaults: bool, script: &str) -> Result<Arc<Profile>, String> {
    if script.trim().is_empty() {
        return Ok(if defaults {
            DEFAULT.clone()
        } else {
            Arc::new(Profile::default())
        });
    }
    if script.len() > 256 * 1024 {
        return Err("runtime.lua exceeds 256 KiB".into());
    }
    compile(defaults, script)
        .map(Arc::new)
        .map_err(|e| format!("runtime.lua: {e}"))
}
// Recreate a restricted VM for each user-defined callback. Only the source
// crosses threads. Default formatting uses the preloaded bundled VM instead.
#[derive(Clone, Debug)]
pub struct Callback {
    defaults: bool,
    source: Arc<str>,
}
impl Callback {
    pub fn start(
        &self,
        name: &str,
        args: &serde_json::Value,
        ctx: &serde_json::Value,
        cancel: CancellationToken,
    ) -> Result<(crate::bundled::Execution, crate::bundled::Step), String> {
        let run = || {
            let (lua, _, _, executors) = evaluate(self.defaults, &self.source, cancel)?;
            let f = executors.get::<Function>(name)?;
            crate::bundled::Execution::begin(lua, f, None, args, ctx, None, false)
        };
        run().map_err(|e| format!("runtime.lua {name}: {e}"))
    }

    pub fn render(
        &self,
        name: &str,
        data: &serde_json::Value,
        cancel: CancellationToken,
    ) -> Result<String, String> {
        let run = || -> mlua::Result<String> {
            let (lua, _, renders, _) = evaluate(self.defaults, &self.source, cancel)?;
            renders.get::<Function>(name)?.call(lua.to_value(data)?)
        };
        run().map_err(|e| format!("runtime.lua {name}: {e}"))
    }
}
fn evaluate(
    defaults: bool,
    script: &str,
    cancel: CancellationToken,
) -> mlua::Result<(Lua, Table, Table, Table)> {
    let lua = Lua::new();
    lua.set_memory_limit(8 * 1024 * 1024)?;
    let env = lua.create_table()?;
    env.set("ipairs", lua.globals().get::<Function>("ipairs")?)?;
    let prompts = lua.create_table()?;
    for (name, body) in [
        (
            "system",
            include_str!("../../../runtime/prompts/system_prompt.md"),
        ),
        (
            "main",
            include_str!("../../../runtime/prompts/top_level.md"),
        ),
        ("plan", include_str!("../../../runtime/prompts/plan.md")),
        ("ask", include_str!("../../../runtime/prompts/ask.md")),
        ("memory", include_str!("../../../runtime/prompts/memory.md")),
    ] {
        prompts.set(name, body)?;
    }
    env.set("prompts", prompts)?;
    let (oven, aliases) = crate::host::executor_api(&lua, "profile")?;
    env.set("oven", oven)?;
    env.set("direct_bindings", aliases)?;
    env.set("pairs", lua.globals().get::<Function>("pairs")?)?;
    let (profile, renders, executors): (Table, Table, Table) = lua
        .load(include_str!("../../../runtime/profile.lua"))
        .set_environment(env.clone())
        .eval()?;
    if defaults {
        lua.load(include_str!("../../../runtime/init.lua"))
            .set_environment(env.clone())
            .exec()?;
    }
    if !script.is_empty() {
        limit(&lua, cancel)?;
        for key in [
            "ipairs", "pairs", "type", "assert", "error", "tostring", "tonumber", "math", "string",
            "utf8",
        ] {
            env.set(key, lua.globals().get::<mlua::Value>(key)?)?;
        }
        env.set("table", lua.globals().get::<Table>("table")?)?;
        lua.load(script)
            .set_name("runtime.lua")
            .set_mode(ChunkMode::Text)
            .set_environment(env)
            .exec()?;
    }
    Ok((lua, profile, renders, executors))
}
fn compile(defaults: bool, script: &str) -> mlua::Result<Profile> {
    let (lua, profile, _, executors) = evaluate(defaults, script, CancellationToken::new())?;
    let mut data: Profile = lua.from_value(mlua::Value::Table(profile))?;
    let source: Arc<str> = script.into();
    for binding in &mut data.bindings {
        if binding.execute == "script" {
            if !executors.contains_key(binding.name.as_str())?
                || binding
                    .parameters
                    .as_ref()
                    .is_none_or(|v| v["type"] != "object")
            {
                return Err(mlua::Error::runtime("expected script and object schema"));
            }
            binding.script = Some(Callback {
                defaults,
                source: source.clone(),
            });
        } else if !binding.operations.is_empty() || binding.parameters.is_some() {
            return Err(mlua::Error::runtime(
                "direct bindings inherit their operations and schema",
            ));
        }
        if binding.custom_render {
            if !crate::bundled::DEFINITIONS
                .get(&binding.execute)
                .is_some_and(|d| d.delegate.is_some())
            {
                return Err(mlua::Error::runtime("render requires a read operation"));
            }
            binding.renderer = Some(Callback {
                defaults,
                source: source.clone(),
            });
        }
    }
    if data
        .modes
        .iter()
        .any(|m| !valid_name(&m.name) || m.name.len() > 32)
        || data.agents.iter().any(|r| !valid_name(&r.name))
        || data.bindings.iter().any(|b| {
            !valid_name(&b.name)
                || (b.script.is_none()
                    && !crate::bundled::DEFINITIONS
                        .get(&b.execute)
                        .is_some_and(|d| d.service.is_none() && !d.driver_only))
        })
    {
        return Err(mlua::Error::runtime("invalid mode, role or tool binding"));
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn executor_excludes_suspended_time_and_keeps_instruction_budget() {
        let callback = Callback {
            defaults: false,
            source: r#"
                oven.register_tool({name="probe",parameters={type="object"},operations={"fs.stat"},
                    execute=function()
                        for i=1,12 do
                            oven.fs.stat("note")
                            local n=0
                            for j=1,600000 do n=n+j end
                        end
                        return "unexpected completion"
                    end})
            "#
            .into(),
        };
        let input = serde_json::json!({});
        let (execution, first) = callback
            .start("probe", &input, &input, Default::default())
            .unwrap();
        assert!(matches!(first, crate::bundled::Step::Request(..)));
        std::thread::sleep(crate::worker::TIMEOUT + std::time::Duration::from_millis(50));
        assert!(matches!(
            execution.resume(&input, false).unwrap(),
            crate::bundled::Step::Request(..)
        ));
        for _ in 1..12 {
            match execution.resume(&input, false) {
                Ok(crate::bundled::Step::Request(..)) => (),
                Err(e) if e.contains("instruction limit exceeded") => return,
                _ => panic!("unexpected executor result"),
            }
        }
        panic!("budget was reset on resume");
    }

    #[test]
    fn bundled_commands_follow_profile_selection() {
        assert!(load(false, "").unwrap().commands.is_empty());
        assert!(
            load(true, "oven.set_commands({})")
                .unwrap()
                .commands
                .is_empty()
        );
        let selected = load(false, "oven.set_commands({'loop'})").unwrap();
        assert_eq!(selected.commands[0].0, "loop");
        assert!(load(true, "oven.set_commands({'unknown'})").is_err());
        assert!(load(true, "oven.set_commands({'loop', 'loop'})").is_err());
    }

    #[test]
    fn empty_lists_and_override_are_preserved() {
        let p = load(
            true,
            r#"
            oven.set_tools({})
            oven.register_mode({name="agent", tools={}})
            oven.register_tool({name="read", execute=oven.fs.read,
                render=function(data) return table.concat(data.lines) end})
        "#,
        )
        .unwrap();
        assert!(p.tools.is_empty());
        assert_eq!(p.modes.len(), 3);
        assert_eq!(p.modes[0].tools.as_deref(), Some(&[][..]));
        assert_eq!(
            p.bindings[0]
                .renderer
                .as_ref()
                .unwrap()
                .render(
                    "read",
                    &serde_json::json!({"lines":["a","b"]}),
                    Default::default()
                )
                .unwrap(),
            "ab"
        );
    }
    #[test]
    fn isolated_profile_rejects_invalid_declarations() {
        for script in [
            "os.exit()",
            "require('io')",
            "while true do end",
            "oven.register_mode({name='oops',tool={}})",
            "oven.register_tool({name='cmd', execute=oven.process.run, render=function() end})",
        ] {
            assert!(load(false, script).is_err(), "{script}");
        }
    }
}
