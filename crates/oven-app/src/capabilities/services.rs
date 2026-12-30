//! Adapt session-owned resources to the host. Only the driver owns approval
//! channels, model routing, user questions and child lifetimes.
use super::{
    js::{JsTool, permission},
    report::{MAX_REPORT_BYTES, clamp, one_line},
};
use crate::core::session::SessionStore;
use crate::runtime::watches::Watches;
use async_trait::async_trait;
use oven_agent::{
    FollowUp, ModelCatalog, NodeHandle, RoleSpec, SpawnRequest, SubagentSpawner, TurnContext,
};
use oven_host::{Operation, Services, Workspace};
use oven_llm::{ModelId, ReasoningEffort};
use oven_mem::MemoryStore;
use oven_proto::{
    AgentError, PermissionDecision, PermissionProfile, Principal, ResolvedAction, TodoList,
    ToolView,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Clone)]
pub(crate) struct Resources {
    pub workspace: Workspace,
    pub roles: Value,
    pub spawner: Option<Arc<dyn SubagentSpawner>>,
    pub watches: Option<Arc<Watches>>,
    pub catalog: Option<Arc<dyn ModelCatalog>>,
    pub memory: Option<Arc<MemoryStore>>,
    pub sessions: Option<SessionStore>,
    pub skills: Option<Arc<BTreeMap<String, PathBuf>>>,
    pub timeout: Option<Duration>,
}
impl Resources {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            workspace: Workspace::new(root),
            roles: json!([]),
            spawner: None,
            watches: None,
            catalog: None,
            memory: None,
            sessions: None,
            skills: None,
            timeout: None,
        }
    }
    pub fn agents(spawner: Arc<dyn SubagentSpawner>, roles: Vec<RoleSpec>) -> Self {
        let mut resources = Self::new(".");
        resources.bind_agents(spawner, roles);
        resources
    }

    pub fn bind_agents(&mut self, spawner: Arc<dyn SubagentSpawner>, roles: Vec<RoleSpec>) {
        self.spawner = Some(spawner);
        self.roles = Value::Array(roles.into_iter().map(|role| {
            json!({"name":role.name, "description":role.description, "read_only":role.read_only})
        }).collect());
    }
}

pub(super) struct Invocation<'a> {
    pub tool: &'a JsTool,
    pub cx: &'a TurnContext,
    pub cancelled: AtomicBool,
}

impl Invocation<'_> {
    // The JS host boundary carries strings. Preserve a dropped question or
    // approval channel separately from text supplied by a script.
    fn host_error(&self, error: AgentError) -> String {
        if error.is_cancelled() {
            self.cancelled.store(true, Ordering::Relaxed);
        }
        error.message
    }
}

#[async_trait]
impl Services for Invocation<'_> {
    fn public_get_only(&self) -> bool {
        self.cx.permissions().profile == PermissionProfile::Workspace
    }

    async fn authorize(&self, op: Operation, args: &Value) -> Result<oven_host::Execution, String> {
        if !self.tool.operations.contains(&op) {
            return Err(format!("undeclared operation {}", op.name()));
        }
        let mut cx = self.cx.clone();
        let name = &self.tool.name;
        let permission = permission(op.access());
        cx.check_operation(name, permission)?;
        // Custom executors can transform arguments. Gate the actual arguments,
        // even if the outer tool name or its arguments look benign.
        if (self.tool.scripted() || self.tool.source != *name)
            && let Some(hooks) = &cx.hooks
        {
            let gate = if self.tool.scripted() {
                oven_js::bundled::gate(op.name())
            } else {
                &self.tool.source
            };
            hooks.before_tool(&cx, gate, args).await?;
        }
        cx.check_operation(name, permission)?;
        let settings = cx.permissions();
        if matches!(
            settings.profile,
            PermissionProfile::FullAccess | PermissionProfile::Native
        ) && !self.tool.resources.workspace.unchanged_root()
        {
            return Err("workspace changed, host access refused".into());
        }
        if settings != self.cx.permissions() {
            return Err("permission settings changed".into());
        }
        let principal = if self.tool.scripted() || self.tool.source != *name {
            Principal::Plugin
        } else {
            cx.principal()
        };
        use Operation::*;
        let mut execution = if settings.restricted() {
            oven_host::Execution::Restricted
        } else {
            oven_host::Execution::Direct
        };
        let action = match op {
            Read | List | Stat | Snapshot | Glob | Grep | Batch | Ask | Models | Watch => {
                ResolvedAction::Read
            }
            Write | Todos => ResolvedAction::Write,
            Run if settings.profile == PermissionProfile::Limited => {
                if name != "bash"
                    || principal != Principal::Agent
                    || !cx.has_user()
                    || cx.ask_restricted()
                    || cx.planning()
                    || !self.tool.resources.workspace.unchanged_root()
                {
                    return Err("host command review unavailable".into());
                }
                ResolvedAction::Process
            }
            Run if settings.profile == PermissionProfile::Workspace => {
                let epoch = cx.ptc_epoch();
                let probe = oven_host::probe_mxc().await;
                cx.check_operation(name, permission)?;
                if epoch != cx.ptc_epoch() {
                    return Err("permission expired during sandbox probe".into());
                }
                match probe {
                    Ok(()) => ResolvedAction::OfflineProcess,
                    Err(_)
                        if settings.allow_host_exception
                            && !cx.ask_restricted()
                            && principal == Principal::Agent
                            && cx.has_user() =>
                    {
                        tracing::warn!("MXC unavailable before launch; requesting host review");
                        execution = oven_host::Execution::Direct;
                        ResolvedAction::Process
                    }
                    Err(_) => return Err("sandbox_unavailable: MXC isolation check failed before launch. File tools still work. Review command options in /permissions.".into()),
                }
            }
            Run => ResolvedAction::Process,
            Spawn | Control => ResolvedAction::Delegate,
            Reports => ResolvedAction::Read,
            Get if self.public_get_only() && name == "web_fetch" => ResolvedAction::PublicGet {
                origin: oven_host::public_get_origin(args["url"].as_str().ok_or("missing url")?)?,
            },
            Get | Skill | Browse | Recall | Find | Put | Forget => ResolvedAction::Unmanaged,
        };
        let decision = settings.decide(principal, action, cx.ask_restricted(), cx.has_user());
        tracing::debug!(?principal, operation=op.name(), tool=%name, policy_epoch=cx.ptc_epoch(), decision=match &decision {PermissionDecision::Allow=>"allow",PermissionDecision::Ask(_)=>"ask",PermissionDecision::Deny(reason)=>*reason}, "host authorization");
        match decision {
            PermissionDecision::Allow => {}
            PermissionDecision::Deny(reason) => return Err(format!("permission denied: {reason}")),
            PermissionDecision::Ask(scope) => {
                let view = match op {
                    Run => {
                        let command = args["command"].as_str().ok_or("missing command")?;
                        if command.chars().any(|ch| (ch.is_control() && ch != '\n' && ch != '\t') || matches!(ch,'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')) {
                            return Err("unsafe control character in host command".into());
                        }
                        let shell = if cfg!(windows) {
                            "powershell.exe -Command"
                        } else {
                            "bash -c (fallback sh -c)"
                        };
                        let mut view = ToolView::named(format!("run {command}"));
                        let location = if settings.profile == PermissionProfile::Native {
                            "Native · runs as you with access to files, credentials and network · "
                        } else if settings.profile == PermissionProfile::Workspace
                            && cx.ask_restricted()
                        {
                            "Sandbox · offline · "
                        } else {
                            ""
                        };
                        view.detail = Some(format!(
                            "{location}{shell} · cwd {:?} · timeout {} ms",
                            self.tool.resources.workspace.root(),
                            args["timeout_ms"]
                        ));
                        view
                    }
                    Get => ToolView::named(format!(
                        "GET {}",
                        args["url"].as_str().ok_or("missing url")?
                    )),
                    _ => return Err("unsupported approval".into()),
                };
                let epoch = cx.ptc_epoch();
                cx.approve_operation(name, view, principal, scope)
                    .await
                    .map_err(|e| self.host_error(e))?;
                cx.check_operation(name, permission)?;
                if epoch != cx.ptc_epoch() {
                    return Err("permission expired".into());
                }
                if op == Run && settings.profile == PermissionProfile::Limited {
                    if !self.tool.resources.workspace.unchanged_root() {
                        return Err("workspace changed, host access refused".into());
                    }
                    execution = oven_host::Execution::Direct;
                }
            }
        }
        Ok(execution)
    }

    async fn session(&self, op: Operation, args: &Value) -> Result<Value, String> {
        use Operation::*;
        let r = &self.tool.resources;
        let mut cx = self.cx.clone();
        cx.check_operation(&self.tool.name, permission(op.access()))?;
        match op {
            Ask => {
                let question = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
                Ok(json!(
                    cx.ask(question).await.map_err(|e| self.host_error(e))?
                ))
            }
            Todos => Ok(json!(TodoList::parse(args)?.items)),
            Skill => {
                let id = args["id"].as_str().ok_or("missing skill id")?;
                let path = r
                    .skills
                    .as_ref()
                    .and_then(|s| s.get(id))
                    .ok_or_else(|| format!("unknown skill: {id}"))?;
                tokio::fs::read_to_string(path)
                    .await
                    .map(Value::String)
                    .map_err(|e| format!("read {}: {e}", oven_host::display_path(path)))
            }
            Models => {
                let models = r.catalog.as_ref().ok_or("missing catalog")?.models();
                Ok(Value::Array(models.iter().map(|m|{
                    json!({"slug":m.slug(),"context":m.context_window,"output":m.max_output_tokens})
                }).collect()))
            }
            Spawn => spawn(r, &cx, args).await,
            Watch => r
                .watches
                .as_ref()
                .ok_or("missing watch service")?
                .tool(args, &cx)
                .await
                .map(Value::String),
            Control => control(r, &cx, args).await,
            Reports => {
                let reports = r
                    .spawner
                    .as_ref()
                    .ok_or("missing spawner")?
                    .reports(args["name"].as_str())
                    .map_err(|e| format!("{}: {}", self.tool.name, e.message))?;
                Ok(Value::Array(reports.iter().map(|report|{
                    let mut row=json!({"name":report.info.name,"progress":report.info.progress(oven_host::now_ms())});
                    if let Some(body)=report.report.as_deref().map(str::trim).filter(|s|!s.is_empty()){
                        row["report"]=json!(clamp(body,MAX_REPORT_BYTES));
                    }
                    row
                }).collect()))
            }
            Browse | Recall | Put | Forget | Find => {
                super::notes::invoke(r, &cx, op, args, &self.tool.name).await
            }
            _ => Err("unknown session request".into()),
        }
    }
}

fn effort(args: &Value) -> Result<Option<ReasoningEffort>, String> {
    args.get("reasoning_effort")
        .map(|value| serde_json::from_value(value.clone()).map_err(|e| e.to_string()))
        .transpose()
}

async fn spawn(r: &Resources, cx: &TurnContext, args: &Value) -> Result<Value, String> {
    let spawner = r.spawner.as_ref().ok_or("missing spawner")?;
    let role = r
        .roles
        .as_array()
        .and_then(|roles| roles.iter().find(|role| role["name"] == args["role"]))
        .ok_or("unknown role")?;
    if cx.permissions().profile == PermissionProfile::ReadOnly && role["read_only"] != true {
        return Err("read-only sessions require a read-only role".into());
    }
    if cx.planning() && role["read_only"] != true {
        return Err("role not allowed in plan mode".into());
    }
    let (model, reasoning_effort) = cx.model();
    let long_running = args["long_running"] == true;
    let background = long_running || args["background"] == true;
    let request = SpawnRequest {
        call_id: cx.call_id,
        session_id: cx.session_id.clone(),
        cancellation: cx.cancellation.clone(),
        model: args["model"].as_str().map(ModelId::from).unwrap_or(model),
        reasoning_effort: effort(args)?.or(reasoning_effort),
        background,
        long_running,
        role: args["role"].as_str().ok_or("missing role")?.into(),
        label: args["label"].as_str().ok_or("missing label")?.into(),
        prompt: args["prompt"].as_str().ok_or("missing prompt")?.into(),
    };
    let handle = spawner.spawn(request).await.map_err(|e| e.message)?;
    deliver(spawner.as_ref(), cx, handle, background).await
}

async fn control(r: &Resources, cx: &TurnContext, args: &Value) -> Result<Value, String> {
    let spawner = r.spawner.as_deref().ok_or("missing spawner")?;
    let name = args["name"].as_str().ok_or("missing name")?;
    let interrupt = args["interrupt"] == true;
    if interrupt && args["prompt"].is_null() {
        let name = spawner.interrupt(name).map_err(|e| e.message)?;
        return Ok(json!({"name":name, "stopping":true}));
    }
    let prompt = args["prompt"].as_str().ok_or("missing prompt")?;
    let long_running = args["long_running"] == true;
    let background = long_running || args["background"] == true;
    let request = FollowUp {
        prompt: prompt.into(),
        interrupt,
        background,
        long_running,
        model: args["model"].as_str().map(ModelId::from),
        reasoning_effort: effort(args)?,
    };
    let handle = spawner
        .follow_up(name, request, cx)
        .map_err(|e| e.message)?;
    deliver(spawner, cx, handle, background).await
}

async fn deliver(
    spawner: &dyn SubagentSpawner,
    cx: &TurnContext,
    handle: NodeHandle,
    background: bool,
) -> Result<Value, String> {
    let (id, turn, name) = (handle.id, handle.turn_id, handle.name.clone());
    if background {
        return Ok(json!({"name":name,"background":true}));
    }
    let join = handle.join();
    tokio::pin!(join);
    let outcome = tokio::select! {
        biased;
        outcome=&mut join=>outcome,
        ()=cx.user_waiting()=>{
            if spawner.detach_turn(id, turn){return Ok(json!({"name":name,"background":true,"detached":true}))}
            join.await
        }
    }
    .map_err(|e| e.message)?;
    let mut response = json!({"name":name, "progress":outcome.progress()});
    match &outcome.status {
        oven_proto::NodeStatus::Failed { error } => response["error"] = json!(one_line(error)),
        _ => response["report"] = json!(clamp(outcome.report.trim(), MAX_REPORT_BYTES)),
    }
    Ok(response)
}
