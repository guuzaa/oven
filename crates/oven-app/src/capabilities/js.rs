//! A single Agent tool implementation for every QuickJS declaration.
use super::services::{Invocation, Resources};
use async_trait::async_trait;
use oven_agent::{Tool, ToolCaps, ToolEffect, ToolOutcome, TurnContext};
use oven_host::{Access, Operation};
use oven_js::{
    bundled::{self, Definition},
    profile::{Binding, Profile},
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
        Access::Delegate => ToolPermission::Delegate,
    }
}

pub(crate) fn present(name: &str, input: &Value, preview: bool) -> ToolView {
    let mut ctx = json!({});
    if bundled::DEFINITIONS.get(name).is_some_and(|d| d.plan_only)
        && let Ok(list) = TodoList::parse(input)
    {
        ctx["summary"] = list.summary().into();
    }
    let view = bundled::inspect(name, "view", input, preview, &ctx)
        .unwrap_or_else(|_| ToolView::named(name));
    if preview || !bundled::DEFINITIONS.contains_key(name) {
        view
    } else {
        super::view::activity_view(view, input)
    }
}

#[derive(Clone)]
pub(crate) struct JsTool {
    pub(super) name: String,
    pub(super) source: String,
    pub(super) operations: Vec<Operation>,
    pub(super) resources: Resources,
    definition: Arc<Definition>,
    caps: ToolCaps,
    binding: Option<Arc<Binding>>,
    js: oven_js::tools::Profile,
}

impl JsTool {
    pub(super) fn bundled(name: &str, resources: Resources) -> Self {
        Self::build(name, resources, None).expect("embedded QuickJS tool")
    }

    fn build(name: &str, resources: Resources, binding: Option<&Binding>) -> Result<Self, String> {
        if let Some(e) = binding.and_then(|b| b.exposure.as_deref())
            && !matches!(e, "inline" | "auto" | "deferred")
        {
            return Err(format!("invalid exposure for {name}"));
        }
        let source = binding.map_or(name, |b| b.execute.as_str());
        let mut d = if let Some(b) = binding.filter(|b| b.execute == "script") {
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
                configurable: false,
            }
        } else {
            bundled::configure(source, &resources.roles).map_err(|e| e.to_string())?
        };
        if let Some(text) = binding.and_then(|b| b.description.clone()) {
            d.description = text;
        }
        if binding.is_none() && name != "answer" {
            d.parameters = super::view::activity_schema(d.parameters);
        }
        let operations: Vec<Operation> =
            serde_json::from_value(json!(d.operations)).map_err(|e| format!("{name}: {e}"))?;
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
            js: Default::default(),
            binding: binding.cloned().map(Arc::new),
        })
    }

    async fn execute(&self, args: &Value, cx: &TurnContext) -> Result<ToolOutcome, AgentError> {
        let mut context = json!({"mode":cx.mode().label(),"planning":cx.planning(),"ask_restricted":cx.ask_restricted(),"roles":self.resources.roles});
        if let Some(timeout) = self.resources.timeout {
            context["timeout_ms"] = json!(timeout.as_millis());
        }
        let host = &Invocation {
            tool: self,
            cx,
            cancelled: Default::default(),
        };
        let request = |name: String, input: Value| async move {
            let op = self
                .operations
                .iter()
                .find(|op| op.name() == name)
                .ok_or_else(|| format!("undeclared operation {name}"))?;
            let start = std::time::Instant::now();
            let result = self
                .resources
                .workspace
                .invoke(host, *op, &input, &cx.cancellation)
                .await;
            tracing::debug!(turn_id=?cx.turn_id,call_id=?cx.call_id,operation=op.name(),
                elapsed_ms=start.elapsed().as_millis(),success=result.is_ok(),
                cancelled=cx.cancellation.is_cancelled(),"host operation finished");
            result
        };
        let (output, detail) = oven_js::tools::Tool {
            profile: &self.js,
            name: &self.name,
            source: &self.source,
            render: self.binding.as_ref().is_some_and(|b| b.custom_render),
        }
        .execute(args, &context, &cx.cancellation, request)
        .await
        .map_err(|error| {
            if cx.cancellation.is_cancelled()
                || host.cancelled.load(std::sync::atomic::Ordering::Relaxed)
            {
                AgentError::cancelled()
            } else {
                AgentError::new(error)
            }
        })?;
        Ok(ToolOutcome {
            output,
            detail,
            ..Default::default()
        })
    }

    pub(super) fn scripted(&self) -> bool {
        self.binding.as_ref().is_some_and(|b| b.execute == "script")
    }

    fn allowed(&self, settings: oven_proto::PermissionSettings, ask: bool) -> bool {
        use Operation::*;
        use oven_proto::{ApprovalMode, PermissionProfile};
        if !settings.integrations() && self.binding.is_some() {
            return false;
        }
        self.operations.iter().all(|op| match op {
            Run => settings.commands_available(crate::sandbox_status(), ask),
            // HTTP GET and memory reads both use the generic Read capability.
            // Their host checks are stricter than that of an ordinary file.
            Get => match settings.profile {
                PermissionProfile::ReadOnly
                | PermissionProfile::FilesOnly
                | PermissionProfile::Limited => false,
                PermissionProfile::Workspace => !ask && settings.approval != ApprovalMode::Never,
                PermissionProfile::Native | PermissionProfile::FullAccess => !ask,
                PermissionProfile::Legacy => true,
            },
            Skill | Browse | Recall | Find | Put | Forget => {
                settings.integrations() && (!ask || settings.profile == PermissionProfile::Legacy)
            }
            _ => true,
        })
    }

    fn inner(&self) -> &Self {
        self
    }
}

// Reuse the exact same Tool methods for the historical public constructors.
// Each wrapper only provides its constructor and an inner() accessor.
macro_rules! impl_js_tool {
    ($t:ty) => {
        #[async_trait]
        impl Tool for $t {
            fn available_in(&self, settings: oven_proto::PermissionSettings, ask: bool) -> bool {
                self.inner().allowed(settings, ask)
            }
            fn group(&self) -> String {
                if self.inner().binding.is_some() {
                    "js:profile"
                } else {
                    "builtin"
                }
                .into()
            }
            fn exposure(&self) -> &str {
                self.inner()
                    .binding
                    .as_ref()
                    .and_then(|b| b.exposure.as_deref())
                    .unwrap_or("auto")
            }
            fn keywords(&self) -> &[String] {
                self.inner()
                    .binding
                    .as_ref()
                    .map_or(&[], |b| b.keywords.as_slice())
            }
            fn name(&self) -> &str {
                &self.inner().name
            }
            fn description(&self) -> &str {
                &self.inner().definition.description
            }
            fn schema(&self) -> Arc<Value> {
                self.inner().definition.parameters.clone()
            }
            fn caps(&self) -> ToolCaps {
                self.inner().caps
            }
            fn allow_plugin_read(&self) -> bool {
                self.inner().definition.delegate.is_some()
                    && self.inner().source == self.inner().name
            }
            fn approval_at_host(&self) -> bool {
                self.inner()
                    .operations
                    .iter()
                    .any(|op| matches!(op, Operation::Run | Operation::Get))
            }
            fn view(&self, input: &Value) -> ToolView {
                if self.inner().scripted() {
                    ToolView::named(&self.inner().name)
                } else {
                    present(&self.inner().source, input, false)
                }
            }
            fn request_view(&self, input: &Value) -> ToolView {
                present(&self.inner().source, input, true)
            }
            fn effect(&self, input: &Value) -> Option<ToolEffect> {
                if self.inner().operations.contains(&Operation::Todos) {
                    TodoList::parse(input).ok().map(ToolEffect::Todos)
                } else {
                    None
                }
            }
            fn request_note(&self) -> Option<String> {
                if self.inner().definition.note.as_deref() == Some("memory.delta") {
                    self.inner().resources.memory.as_ref()?.delta()
                } else {
                    None
                }
            }
            async fn run(&self, args: &Value, cx: &TurnContext) -> Result<ToolOutcome, AgentError> {
                self.inner().execute(args, cx).await
            }
        }
    };
}
impl_js_tool!(JsTool);
pub(crate) mod compat;

/// Session reads are injected after child roles are built. The match is
/// exhaustive so a new host operation cannot be granted implicitly.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Service {
    Memory,
    Skills,
    Models,
    Reports,
}

fn profile_services(tool: &JsTool) -> Result<Vec<Service>, String> {
    use Operation::*;
    let mut required = Vec::new();
    for op in &tool.operations {
        match op {
            Read | Write | List | Stat | Snapshot | Batch | Glob | Grep | Run | Get => (),
            Browse | Recall | Find => required.push(Service::Memory),
            Skill => required.push(Service::Skills),
            Models => required.push(Service::Models),
            Reports => required.push(Service::Reports),
            Ask | Todos | Spawn | Control | Watch | Put | Forget => {
                return Err(format!(
                    "{}: unsupported profile operation {}",
                    tool.name,
                    op.name()
                ));
            }
        }
    }
    Ok(required)
}

type ToolFactory = Box<dyn Fn() -> Box<dyn Tool> + Send + Sync>;
/// Per-builder mounting plan. The declaration catalog lives in QuickJS.
#[derive(Default)]
pub struct ToolRegistry {
    tools: BTreeMap<String, ToolFactory>,
    // Resolve session services only after the router and child roles exist.
    // These tools never enter a child role's tool list.
    driver: Vec<(JsTool, Vec<Service>)>,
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
        let mut p = oven_js::profile::load(true, "").expect("default profile");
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
                && (b.execute != "script" || default.service.is_some() || default.driver_only)
            {
                return Err(format!("cannot change the operation of {}", b.name));
            }
            let mut tool = JsTool::build(&b.name, resources.clone(), Some(b))?;
            tool.js = profile.executor.clone();
            if tool.scripted()
                && tool.operations.iter().any(|op| {
                    let name = bundled::gate(op.name());
                    disabled.iter().any(|n| n == name)
                })
            {
                tools.tools.remove(&b.name);
                continue;
            }
            let services = if tool.scripted() {
                profile_services(&tool)?
            } else {
                vec![]
            };
            if !services.is_empty() {
                tools.tools.remove(&b.name);
                tools.driver.push((tool, services));
            } else {
                tools.register(&b.name, move || Box::new(tool.clone()));
            }
        }
        Ok(tools)
    }
    pub(crate) fn needs_memory(&self) -> bool {
        self.driver
            .iter()
            .any(|(_, needs)| needs.contains(&Service::Memory))
    }

    pub(crate) fn needs_skills(&self) -> bool {
        self.driver
            .iter()
            .any(|(_, needs)| needs.contains(&Service::Skills))
    }

    pub(crate) fn driver_tools(&self, resources: &Resources) -> Vec<Arc<dyn Tool>> {
        self.driver
            .iter()
            .filter(|(_, needs)| {
                needs.iter().all(|service| match service {
                    Service::Reports => resources.spawner.is_some(),
                    Service::Memory => resources.memory.is_some(),
                    Service::Skills => resources.skills.is_some(),
                    Service::Models => resources.catalog.is_some(),
                })
            })
            .map(|(t, _)| {
                let mut tool = t.clone();
                tool.resources = resources.clone();
                Arc::new(tool) as Arc<dyn Tool>
            })
            .collect()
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
                let mut tool = JsTool::build(name, resources.clone(), None)?;
                tool.js = profile.executor.clone();
                self.register(name, move || Box::new(tool.clone()));
            }
        }
        Ok(())
    }
}
