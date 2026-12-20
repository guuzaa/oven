use oven_plugin::valid_name;
use serde::Deserialize;
use std::sync::{Arc, LazyLock};
#[derive(Deserialize, Debug, Default, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct Profile {
    #[serde(skip)]
    pub executor: crate::tools::Profile,
    #[serde(deserialize_with = "crate::commands::deserialize")]
    pub commands: Vec<(String, String)>,
    pub tools: Vec<String>,
    /// False for an explicit tool list, including an empty list.
    pub default_tools: bool,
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
    pub custom_render: bool,
    #[serde(default)]
    pub operations: Vec<String>,
    pub parameters: Option<Arc<serde_json::Value>>,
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

static DEFAULT: LazyLock<Arc<Profile>> =
    LazyLock::new(|| compile(true, "").expect("default JS profile"));
pub fn load(defaults: bool, script: &str) -> Result<Arc<Profile>, String> {
    if defaults && script.is_empty() {
        return Ok(DEFAULT.clone());
    }
    compile(defaults, script).map_err(|e| format!("runtime.js: {e}"))
}
fn compile(defaults: bool, script: &str) -> Result<Arc<Profile>, String> {
    let executor = crate::tools::Profile {
        defaults,
        source: script.into(),
    };
    let mut p: Profile =
        serde_json::from_value(executor.declarations()?).map_err(|e| e.to_string())?;
    validate(&p)?;
    p.executor = executor;
    Ok(Arc::new(p))
}
fn validate(data: &Profile) -> Result<(), String> {
    for b in &data.bindings {
        if b.execute == "script" {
            if b.parameters.as_ref().is_none_or(|v| v["type"] != "object") || b.custom_render {
                return Err("expected script and object schema".into());
            }
        } else if !b.operations.is_empty() || b.parameters.is_some() {
            return Err("direct bindings inherit their operations and schema".into());
        }
        if b.custom_render
            && !crate::bundled::DEFINITIONS
                .get(&b.execute)
                .is_some_and(|d| d.delegate.is_some())
        {
            return Err("render requires a read operation".into());
        }
    }
    if data
        .modes
        .iter()
        .any(|m| !valid_name(&m.name) || m.name.len() > 32)
        || data.agents.iter().any(|r| !valid_name(&r.name))
        || data.bindings.iter().any(|b| {
            !valid_name(&b.name)
                || (b.execute != "script"
                    && !crate::bundled::DEFINITIONS
                        .get(&b.execute)
                        .is_some_and(|d| d.service.is_none() && !d.driver_only))
        })
    {
        return Err("invalid mode, role or tool binding".into());
    }
    Ok(())
}
