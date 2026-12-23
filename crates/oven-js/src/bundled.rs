use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, LazyLock},
};
pub(crate) const TOOLS: &str = include_str!(concat!(env!("OUT_DIR"), "/tools.js"));

#[derive(Clone, Deserialize, Debug, PartialEq)]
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
    #[serde(default)]
    pub configurable: bool,
}

pub static DEFINITIONS: LazyLock<BTreeMap<String, Definition>> = LazyLock::new(|| {
    serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/catalog.json")))
        .expect("bundled tool catalog")
});
static PRESETS: LazyLock<(Value, BTreeMap<String, Definition>)> = LazyLock::new(|| {
    serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/presets.json")))
        .expect("bundled tool presets")
});

/// Canonical identity for hooks and disabled-operation filters. This is
/// metadata, independent of which model tools are mounted in this session.
pub fn gate(operation: &str) -> &str {
    DEFINITIONS
        .iter()
        .find(|(_, def)| {
            def.gates.iter().any(|op| op == operation)
                || (def.operations.len() == 1 && def.operations[0] == operation)
        })
        .map_or(operation, |(name, _)| name)
}

pub fn definition(name: &str) -> &'static Definition {
    &DEFINITIONS[name]
}

pub fn configure(name: &str, roles: &Value) -> Result<Definition, String> {
    let d = DEFINITIONS
        .get(name)
        .ok_or_else(|| format!("unknown tool {name}"))?;
    if !d.configurable {
        return Ok(d.clone());
    }
    if roles == &PRESETS.0
        && let Some(preset) = PRESETS.1.get(name)
    {
        return Ok(preset.clone());
    }
    inspect(name, "configure", roles, false, &Value::Null)
}
pub fn inspect<T: DeserializeOwned>(
    name: &str,
    method: &str,
    args: &Value,
    preview: bool,
    context: &Value,
) -> Result<T, String> {
    use rquickjs::{CatchResultExt, Context, Function, Runtime};
    thread_local! {
        static VM: Context = {
            let rt = Runtime::new().expect("view runtime");
            let vm = Context::full(&rt).expect("view context");
            vm.with(|ctx| ctx.eval::<(), _>(TOOLS).expect("embedded tools"));
            vm
        };
    }
    VM.with(|vm| {
        vm.with(|ctx| {
            let f: Function = ctx.globals().get("inspect").map_err(crate::err)?;
            let mut input = json!([args, preview, context]);
            if cfg!(windows)
                && method == "view"
                && let Some(Value::String(path)) = input[0].get_mut("path")
            {
                *path = oven_host::display_path(&*path);
            }
            let out: String = f
                .call((name, method, input.to_string()))
                .catch(&ctx)
                .map_err(crate::tool_error)?;
            serde_json::from_str(&out).map_err(crate::err)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::{DEFINITIONS, PRESETS, configure, inspect};
    use serde_json::{Value, json};

    #[test]
    fn generated_metadata_matches_the_runtime() {
        let live = inspect("", "catalog", &Value::Null, false, &Value::Null).unwrap();
        assert_eq!(*DEFINITIONS, live);
        let profile = crate::profile::load(true, "").unwrap();
        let roles = Value::Array(profile.agents.iter().map(|role| {
            json!({"name": role.name, "description": role.description, "read_only": role.read_only})
        }).collect());
        assert_eq!(roles, PRESETS.0);
        for (name, tool) in DEFINITIONS.iter() {
            assert_eq!(tool.configurable, PRESETS.1.contains_key(name));
            if tool.configurable {
                for input in [&roles, &json!([{"name":"custom","description":"test"}])] {
                    let expected = inspect(name, "configure", input, false, &Value::Null).unwrap();
                    assert_eq!(configure(name, input).unwrap(), expected);
                }
            }
        }
    }
}
