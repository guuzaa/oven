//! A single Agent tool implementation for every Lua declaration.
use super::services::{Invocation, Resources};
use async_trait::async_trait;
use oven_agent::{Tool, ToolCaps, ToolEffect, ToolOutcome, TurnContext};
use oven_host::{Access, Operation};
use oven_lua::{
    bundled::{self, Definition, Execution, Step},
    profile::{Binding, Callback, Profile},
};
use oven_proto::{AgentError, TodoList, ToolPermission, ToolView};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

pub(super) fn permission(access: Access) -> ToolPermission {
    match access {
        Access::Read => ToolPermission::Read,
        Access::Write => ToolPermission::Write,
        Access::Execute => ToolPermission::Execute,
        Access::External => ToolPermission::External,
    }
}

pub(crate) fn present(name: &str, input: &Value, preview: bool) -> ToolView {
    let mut ctx = json!({});
    if bundled::DEFINITIONS.get(name).is_some_and(|d| d.plan_only)
        && let Ok(list) = TodoList::parse(input)
    {
        ctx["summary"] = list.summary().into();
    }
    bundled::inspect(name, "view", input, preview, &ctx).unwrap_or_else(|_| ToolView::named(name))
}

#[derive(Clone)]
pub(crate) struct LuaTool {
    pub(super) name: String,
    pub(super) source: String,
    pub(super) operations: Vec<Operation>,
    pub(super) resources: Resources,
    definition: Arc<Definition>,
    caps: ToolCaps,
    pub(super) script: Option<Callback>,
    renderer: Option<Callback>,
}

impl LuaTool {
    pub(super) fn bundled(name: &str, resources: Resources) -> Self {
        Self::build(name, resources, None).expect("embedded Lua tool")
    }

    fn build(name: &str, resources: Resources, binding: Option<&Binding>) -> Result<Self, String> {
        let source = binding.map_or(name, |b| b.execute.as_str());
        let script = binding.and_then(|b| b.script.clone());
        let mut d = if let Some(b) = binding.filter(|_| script.is_some()) {
            Definition {
                description: String::new(),
                parameters: b.parameters.clone().ok_or("missing parameters")?,
                operations: b.operations.clone(),
                service: None,
                delegate: None,
                gates: Vec::new(),
                limit: None,
                line_bytes: None,
                note: None,
                exclusive: false,
                driver_only: false,
                plan_only: false,
            }
        } else {
            bundled::configure(source, &resources.roles).map_err(|e| e.to_string())?
        };
        if let Some(text) = binding.and_then(|b| b.description.clone()) {
            d.description = text;
        }
        let operations: Vec<Operation> =
            serde_json::from_value(json!(d.operations)).map_err(|e| format!("{name}: {e}"))?;
        if script.is_some()
            && operations.iter().any(|op| {
                !matches!(
                    op,
                    Operation::Read
                        | Operation::Snapshot
                        | Operation::List
                        | Operation::Stat
                        | Operation::Write
                        | Operation::Run
                        | Operation::Glob
                        | Operation::Grep
                )
            })
        {
            return Err(format!("{name}: unsupported profile operation"));
        }
        let mut caps = ToolCaps {
            plan_only: d.plan_only,
            exclusive: d.exclusive,
            ..Default::default()
        };
        for op in &operations {
            let access = op.access();
            if access == Access::Execute || *op == Operation::Write {
                caps.exclusive = true;
            }
            if access != Access::Read
                && (caps.permission == ToolPermission::Read || access != Access::Execute)
            {
                caps.permission = permission(access);
            }
        }
        Ok(Self {
            name: name.into(),
            source: source.into(),
            operations,
            definition: Arc::new(d),
            caps,
            resources,
            script,
            renderer: binding.and_then(|b| b.renderer.clone()),
        })
    }

    async fn execute(&self, args: &Value, cx: &TurnContext) -> Result<ToolOutcome, String> {
        let mut context = json!({"mode":cx.mode().label(),"roles":self.resources.roles});
        if let Some(timeout) = self.resources.timeout {
            context["timeout_ms"] = json!(timeout.as_millis());
        }
        let raw = self.renderer.is_some();
        let (execution, mut state) = match &self.script {
            Some(script) => script.start(&self.name, args, &context, cx.cancellation.clone())?,
            None => Execution::start(&self.source, args, &context, raw)?,
        };
        let host = Invocation { tool: self, cx };
        let mut requests = 0;
        loop {
            match state {
                Step::Request(name, input) => {
                    requests += 1;
                    if requests > 32 {
                        return Err("host request limit exceeded".into());
                    }
                    let op = self
                        .operations
                        .iter()
                        .find(|op| op.name() == name)
                        .ok_or_else(|| format!("undeclared operation {name}"))?;
                    let result = self
                        .resources
                        .workspace
                        .invoke(&host, *op, &input, &cx.cancellation)
                        .await?;
                    state = execution.resume(&result, raw)?;
                }
                Step::Data(data) => {
                    let renderer = self.renderer.as_ref().ok_or("missing formatter")?;
                    return Ok(renderer
                        .render(&self.name, &data, cx.cancellation.clone())?
                        .into());
                }
                Step::Finished(output, detail) => return Ok(ToolOutcome { output, detail }),
            }
        }
    }
}

#[async_trait]
impl Tool for LuaTool {
    fn name(&self) -> &str {
        &self.name
    }
    fn description(&self) -> &str {
        &self.definition.description
    }
    fn schema(&self) -> Arc<Value> {
        self.definition.parameters.clone()
    }
    fn caps(&self) -> ToolCaps {
        self.caps
    }
    fn allow_plugin_read(&self) -> bool {
        self.definition.delegate.is_some() && self.source == self.name
    }
    fn approval_at_host(&self) -> bool {
        self.operations.contains(&Operation::Run)
    }
    fn view(&self, input: &Value) -> ToolView {
        if self.script.is_some() {
            ToolView::named(&self.name)
        } else {
            present(&self.source, input, false)
        }
    }
    fn request_view(&self, input: &Value) -> ToolView {
        present(&self.source, input, true)
    }
    fn effect(&self, input: &Value) -> Option<ToolEffect> {
        if self.operations.contains(&Operation::Todos) {
            TodoList::parse(input).ok().map(ToolEffect::Todos)
        } else {
            None
        }
    }
    fn request_note(&self) -> Option<String> {
        if self.definition.note.as_deref() == Some("memory.delta") {
            self.resources.memory.as_ref()?.delta()
        } else {
            None
        }
    }
    async fn run(&self, args: &Value, cx: &TurnContext) -> Result<ToolOutcome, AgentError> {
        self.execute(args, cx).await.map_err(AgentError::from)
    }
}

type ToolFactory = Box<dyn Fn() -> Box<dyn Tool> + Send + Sync>;
/// Per-builder mounting plan. The declaration catalog lives in Lua.
#[derive(Default)]
pub struct ToolRegistry {
    tools: BTreeMap<String, ToolFactory>,
}
impl ToolRegistry {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn register(
        &mut self,
        name: &str,
        make: impl Fn() -> Box<dyn Tool> + Send + Sync + 'static,
    ) {
        self.tools.insert(name.into(), Box::new(make));
    }
    pub fn contains(&self, name: &str) -> bool {
        self.tools.contains_key(name)
    }
    pub fn len(&self) -> usize {
        self.tools.len()
    }
    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }
    pub fn names(&self) -> Vec<&str> {
        self.tools.keys().map(String::as_str).collect()
    }
    pub fn merged_tools(&self) -> Vec<Arc<dyn Tool>> {
        self.tools.values().map(|f| Arc::from(f())).collect()
    }
    pub fn from_config(root: impl Into<PathBuf>, requested: &[String]) -> Self {
        let mut p = oven_lua::profile::load(true, "").expect("default profile");
        if !requested.is_empty() {
            Arc::make_mut(&mut p).tools = requested.to_vec();
        }
        Self::for_profile(&root.into(), &p, &[]).expect("default declarations")
    }
    pub(crate) fn for_profile(
        root: &Path,
        profile: &Profile,
        disabled: &[String],
    ) -> Result<Self, String> {
        let mut tools = Self::new();
        let resources = Resources::new(root);
        tools.mount(profile, None, resources.clone())?;
        for b in &profile.bindings {
            if disabled.contains(&b.name) || disabled.contains(&b.execute) {
                continue;
            }
            if let Some(default) = bundled::DEFINITIONS.get(&b.name)
                && b.name != b.execute
                && (b.script.is_none() || default.service.is_some() || default.driver_only)
            {
                return Err(format!("cannot change the operation of {}", b.name));
            }
            let tool = LuaTool::build(&b.name, resources.clone(), Some(b))?;
            if tool.script.is_some()
                && tool.operations.iter().any(|op| {
                    let name = bundled::gate(op.name());
                    disabled.iter().any(|n| n == name)
                })
            {
                continue;
            }
            tools.register(&b.name, move || Box::new(tool.clone()));
        }
        Ok(tools)
    }
    pub(crate) fn mount(
        &mut self,
        profile: &Profile,
        service: Option<&str>,
        resources: Resources,
    ) -> Result<(), String> {
        for name in &profile.tools {
            if bundled::DEFINITIONS
                .get(name)
                .is_some_and(|d| d.service.as_deref() == service)
            {
                let tool = LuaTool::build(name, resources.clone(), None)?;
                self.register(name, move || Box::new(tool.clone()));
            }
        }
        Ok(())
    }
}
