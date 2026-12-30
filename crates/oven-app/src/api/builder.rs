use std::path::{Path, PathBuf};
use std::sync::Arc;

use oven_agent::{
    Agent, InstructionDoc, ModeSpec, RoleSpec, Tool, load_instructions, router_handle,
    subagent_preamble,
};
use oven_errors::{Code, Report};
use oven_js::profile::{self, Profile};
#[cfg(test)]
use oven_llm::Provider;
use oven_llm::Router;
use oven_mem::MemoryStore;
use oven_proto::{APPLY_EDITS, AgentId, PTC_TOOL, ToolPermission};
use tokio::sync::mpsc;
use tracing::Instrument;

use crate::App;
use crate::ToolRegistry;
use crate::capabilities::mcp::McpRegistry;
use crate::capabilities::mcp::client::{DefaultMcpConnector, McpConnector};
use crate::capabilities::ptc::Program;
use crate::capabilities::services::Resources;
use crate::capabilities::skills::{Skill, SkillRegistry};
use crate::capabilities::subagent::{Role as SubagentRole, SubagentParts, Subagents};
use crate::core::config::AppConfig;
use crate::core::config::ProviderConfig;
use crate::core::error::AppError;
use crate::core::event::EventBus;
use crate::core::provider::RouterCatalog;
use crate::core::session::{
    Session, SessionStore, canonical_root, session_format_version, session_span, working_dir_notice,
};
use crate::platform::dirs;
use crate::platform::trace::{TraceMode, TraceSettings};
use crate::runtime::scheduler::Scheduler;
use crate::runtime::{AppAgents, hydrate_session, spawn_runtime};
use crate::trust::Environment;
use oven_js::bundled::DEFINITIONS;
use oven_proto::AppId;

mod access;

#[cfg(test)]
#[path = "builder_test.rs"]
mod builder_test;

fn append_block(mut system: String, block: &str) -> String {
    if !system.ends_with('\n') {
        system.push('\n');
    }
    system.push('\n');
    system.push_str(block);
    system
}

fn append_memory(mut system: String, store: &MemoryStore, guidance: &str) -> String {
    system = append_block(system, guidance);
    match store.freeze_catalog() {
        Some(catalog) => append_block(system, &catalog.text),
        None => system,
    }
}

#[cfg(test)]
impl AppBuilder {
    fn system_without_memory(&self) -> String {
        oven_agent::static_prompt(
            &self.instructions,
            self.skills.merged_system_prompt(),
            &self.runtime_profile().unwrap().prompt.system,
            true,
        )
    }

    pub(crate) fn set_memory(&mut self, store: Arc<MemoryStore>) {
        self.memory = Some(store);
    }
}

fn role_system(system: &str, role: &str, guidance: &str) -> String {
    format!("{system}\n\n{}", subagent_preamble(role, guidance))
}

pub struct AppBuilder {
    root: PathBuf,
    access: access::Access,
    config: AppConfig,
    #[cfg(test)]
    legacy_fixture: bool,
    skills: SkillRegistry,
    tools: ToolRegistry,
    desktop_browser: Option<Arc<crate::browser::BrowserTool>>,
    mcps: McpRegistry,
    instructions: Vec<InstructionDoc>,
    memory: Option<Arc<MemoryStore>>,
    profile: Result<Arc<Profile>, String>,
    plugin_runtime: Arc<dyn oven_plugin::Runtime>,
    mcp_connector: Arc<dyn McpConnector>,
    /// Detail level for execution history.
    trace_mode: TraceMode,
}

impl AppBuilder {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self::with_environment(root.into(), None)
    }

    /// The client can set a lower ceiling. Native requires an independent
    /// local decision for this exact project.
    pub fn interactive(root: impl Into<PathBuf>, environment: Environment) -> Self {
        Self::with_environment(root.into(), Some(environment))
    }

    fn with_environment(root: PathBuf, requested: Option<Environment>) -> Self {
        Self {
            root: root.clone(),
            access: access::Access::capture(&root, requested),
            config: AppConfig::default(),
            #[cfg(test)]
            legacy_fixture: false,
            skills: SkillRegistry::new(),
            desktop_browser: None,
            tools: ToolRegistry::from_config(root, &[]),
            mcps: McpRegistry::new(),
            instructions: Vec::new(),
            memory: None,
            mcp_connector: Arc::new(DefaultMcpConnector),
            profile: profile::load(true, ""),
            plugin_runtime: Arc::new(oven_js::JsRuntime),
            trace_mode: TraceMode::Skeleton,
        }
    }

    /// Exercise pre-upgrade sessions and extension internals in unit tests only.
    #[cfg(test)]
    pub(crate) fn legacy_fixture(root: impl Into<PathBuf>) -> Self {
        Self {
            legacy_fixture: true,
            ..Self::new(root)
        }
    }

    fn startup(&self, config: &AppConfig) -> oven_proto::PermissionSettings {
        #[cfg(test)]
        if self.legacy_fixture && config.permissions.is_none() {
            return oven_proto::PermissionSettings {
                profile: oven_proto::PermissionProfile::Legacy,
                ..Default::default()
            };
        }
        self.access.settings(config)
    }

    /// Replace the embedded plugin backend for apps built by this builder.
    pub fn with_plugin_runtime(mut self, backend: Arc<dyn oven_plugin::Runtime>) -> Self {
        self.plugin_runtime = backend;
        self
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    /// Detail level for execution history.
    pub fn with_trace_mode(mut self, mode: TraceMode) -> Self {
        self.trace_mode = mode;
        self
    }

    pub fn skills(&self) -> &SkillRegistry {
        &self.skills
    }

    /// Register a skill module from code. Filesystem skills are discovered
    /// automatically when config is applied; this is for programmatic skills.
    /// Skills contribute system-prompt guidance only; they never mount tools
    /// (see [`crate::ToolRegistry`]).
    pub fn register_skill(&mut self, skill: Box<dyn Skill>) {
        self.skills.register(skill);
    }

    pub fn with_desktop_browser(mut self, browser: crate::browser::BrowserTool) -> Self {
        self.desktop_browser = Some(Arc::new(browser));
        self
    }

    fn browser_tool(&self, profile: &Profile) -> Option<Arc<dyn Tool>> {
        let browser = self.desktop_browser.as_ref()?;
        let named = |name: &String| name == browser.name();
        let allowed = profile.default_tools || profile.tools.iter().any(named);
        if allowed && !self.config.runtime.disable_tools.iter().any(named) {
            Some(browser.clone())
        } else {
            None
        }
    }

    pub fn tools(&self) -> &ToolRegistry {
        &self.tools
    }

    pub fn mcps(&self) -> &McpRegistry {
        &self.mcps
    }

    /// Override how MCP servers are connected (used by tests).
    pub fn with_mcp_connector(mut self, connector: Arc<dyn McpConnector>) -> Self {
        self.mcp_connector = connector;
        self
    }

    /// Load config from the bundled default locations: user-level
    /// (`~/.oven/config.toml`, created as a template on first
    /// run) then project-level (`.oven.toml` in the workspace root). After
    /// loading, tools requested in `tools:` are mounted, MCP servers declared
    /// under `mcps:` are registered, and skills are discovered from the
    /// filesystem.
    pub async fn load_config(&mut self) -> Result<(), AppError> {
        AppConfig::ensure_user_config().await?;
        let user = AppConfig::default_user_config_path();
        let project = AppConfig::default_project_config_path(&self.root);
        let (cfg, inputs) = AppConfig::load_with_inputs(user.as_deref(), Some(&project)).await?;
        self.access.inputs = Some(inputs);
        self.apply_config(cfg).await;
        self.runtime_profile()?;
        Ok(())
    }

    /// Use an explicit, already-loaded config (e.g. for tests).
    pub async fn with_config(mut self, config: AppConfig) -> Self {
        self.access.inputs = None;
        self.apply_config(config).await;
        self
    }

    fn runtime_profile(&self) -> Result<&Profile, AppError> {
        self.profile
            .as_deref()
            .map_err(|e| AppError::Runtime(e.clone()))
    }

    async fn apply_config(&mut self, config: AppConfig) {
        if !self.access.guard.current() {
            self.profile = Err("Project access changed. Reopen the project.".into());
            return;
        }
        let restricted = self.startup(&config).restricted();
        if restricted {
            self.memory = None;
        }
        let runtime = &config.runtime;
        let disabled = oven_host::environment::var("OVEN_NO_PLUGINS")
            .ok()
            .is_some();
        let defaults = runtime.defaults.unwrap_or(true);
        self.tools = ToolRegistry::new();
        let source = if disabled || restricted {
            String::new()
        } else {
            runtime.js.clone().unwrap_or_default()
        };
        let loaded = tokio::task::spawn_blocking(move || profile::load(defaults, &source))
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
        self.profile = loaded.and_then(|mut profile| {
            if !config.tools.is_empty() {
                let p = Arc::make_mut(&mut profile);
                p.default_tools = false;
                let tools = &mut p.tools;
                tools.retain(|name| {
                    name != "browser" && DEFINITIONS.get(name).is_none_or(|d| d.service.is_some())
                });
                tools.extend(config.tools.iter().cloned());
            }
            if !runtime.disable_modes.is_empty() || !runtime.disable_tools.is_empty() {
                let p = Arc::make_mut(&mut profile);
                let declared_modes = !p.modes.is_empty();
                p.modes.retain(|m| !runtime.disable_modes.contains(&m.name));
                if p.modes.is_empty()
                    && (declared_modes || runtime.disable_modes.iter().any(|m| m == "agent"))
                {
                    return Err("no enabled modes".into());
                }
                p.tools.retain(|t| !runtime.disable_tools.contains(t));
            }
            self.tools = ToolRegistry::for_profile(&self.root, &profile, &runtime.disable_tools)?;
            Ok(profile)
        });
        self.mcps = McpRegistry::new();
        self.skills = SkillRegistry::new();
        self.instructions.clear();
        if restricted {
            self.config = config;
            return;
        }
        if let Ok(profile) = &self.profile {
            if profile.prompt.context {
                let dirs = dirs::skill_dirs(&self.root);
                let home = dirs::config_home();
                let (_, instructions) = tokio::join!(
                    self.skills.load_from_dirs(&dirs),
                    load_instructions(home.as_deref(), &self.root),
                );
                self.instructions = instructions;
            } else if self.tools.needs_skills()
                || profile.tools.iter().any(|n| {
                    DEFINITIONS
                        .get(n)
                        .is_some_and(|d| d.service.as_deref() == Some("skills"))
                })
            {
                self.skills
                    .load_from_dirs(&dirs::skill_dirs(&self.root))
                    .await;
            }
        }

        for (id, server) in &config.mcps {
            let _ = self.mcps.register(id.clone(), server.clone());
        }
        let sources = Arc::new(
            self.skills
                .sources()
                .into_iter()
                .collect::<std::collections::BTreeMap<_, _>>(),
        );
        if let Ok(profile) = &self.profile
            && let Err(e) = self.tools.mount(
                profile,
                Some("skills"),
                Resources {
                    skills: Some(sources),
                    ..Resources::new(&self.root)
                },
            )
        {
            self.profile = Err(e);
        }
        self.config = config;
    }

    /// Share this session's store with a frontend that edits notes.
    pub fn memory_store(&self) -> Option<Arc<MemoryStore>> {
        self.memory.clone()
    }

    /// Load durable memory from the workspace and user roots. Without it the
    /// builder mounts no memory tools and adds nothing to the system prompt.
    pub async fn load_memory(&mut self) {
        if !self.access.guard.current()
            || self.startup(&self.config).restricted()
            || !self.profile.as_ref().is_ok_and(|p| {
                self.tools.needs_memory()
                    || !p.prompt.memory.is_empty()
                    || p.tools.iter().any(|n| {
                        DEFINITIONS
                            .get(n)
                            .is_some_and(|d| d.service.as_deref() == Some("memory"))
                    })
            })
        {
            self.memory = None;
            return;
        }
        self.memory = Some(Arc::new(
            MemoryStore::load(dirs::memory_roots(&self.root)).await,
        ));
    }

    fn build_router(&self) -> Result<Router, AppError> {
        crate::core::provider::build_router(&self.config)
    }

    pub(crate) async fn build_agent(&self) -> Result<AppAgents, AppError> {
        let model = self.active_model()?;
        let mut agents = self
            .build_agent_with_router(self.build_router()?, None)
            .await?;
        agents.main.set_model(model);
        Ok(agents)
    }

    pub(crate) async fn build_interactive_agent(
        &self,
        sessions: Option<SessionStore>,
    ) -> Result<AppAgents, AppError> {
        let model = self.active_model()?;
        let mut agents = self
            .build_agent_with_router(
                crate::core::provider::build_interactive_router(&self.config)?,
                sessions,
            )
            .await?;
        agents.main.set_model(model);
        Ok(agents)
    }

    fn active_model(&self) -> Result<String, AppError> {
        self.config
            .active_provider_config()
            .map(ProviderConfig::effective_model)
            .ok_or_else(|| {
                Report::new(Code::ModelUnavailable, "no active provider configured").into()
            })
    }

    #[cfg(test)]
    pub(crate) async fn build_agent_with_provider(
        &self,
        provider: Box<dyn Provider>,
    ) -> Result<AppAgents, AppError> {
        self.build_agent_with_provider_session(provider, None).await
    }

    #[cfg(test)]
    pub(crate) async fn build_agent_with_provider_session(
        &self,
        provider: Box<dyn Provider>,
        sessions: Option<SessionStore>,
    ) -> Result<AppAgents, AppError> {
        let mut router = Router::new();
        router.register(provider);
        self.build_agent_with_router(router, sessions).await
    }

    async fn add_integrations(
        &self,
        base: &mut Vec<Arc<dyn Tool>>,
        profile: &Profile,
        sessions: Option<&SessionStore>,
    ) -> Result<(), AppError> {
        let mcp_tools = self
            .mcp_connector
            .connect(&self.mcps, &self.root)
            .await
            .map_err(AppError::Mcp)?;
        base.extend(mcp_tools.into_iter().map(|t| Arc::new(t) as Arc<dyn Tool>));
        if let Some(store) = &self.memory {
            let mut registry = ToolRegistry::new();
            registry
                .mount(
                    profile,
                    Some("memory"),
                    Resources {
                        memory: Some(store.clone()),
                        sessions: sessions.cloned(),
                        ..Resources::new(&self.root)
                    },
                )
                .map_err(AppError::Runtime)?;
            base.extend(registry.merged_tools());
        }
        Ok(())
    }

    /// Compose one app's agents: the conversation driver, the subagents it
    /// may spawn, and the bus they report on. Building them together is what
    /// lets a subagent share the driver's router and publish while the
    /// runtime is busy with a turn of its own.
    pub(crate) async fn build_agent_with_router(
        &self,
        router: Router,
        sessions: Option<SessionStore>,
    ) -> Result<AppAgents, AppError> {
        if !self.access.guard.current() {
            return Err(AppError::Runtime(
                "Project access changed. Reopen the project.".into(),
            ));
        }
        let profile = self.runtime_profile()?;
        let mut base = self.tools.merged_tools();
        let settings = self.startup(&self.config);
        let restricted = settings.restricted();
        if !restricted {
            self.add_integrations(&mut base, profile, sessions.as_ref())
                .await?;
        }
        let prompt = &profile.prompt;
        let mut child_system = oven_agent::static_prompt(
            &self.instructions,
            (!restricted)
                .then(|| self.skills.merged_system_prompt())
                .flatten(),
            &prompt.system,
            prompt.context,
        );
        if !restricted
            && let Some(store) = &self.memory
            && !prompt.memory.is_empty()
        {
            child_system = append_memory(child_system, store, &prompt.memory);
        }
        let main_system = [prompt.main.trim(), child_system.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        let events = EventBus::new().with_trace(TraceSettings {
            mode: if restricted && matches!(self.trace_mode, TraceMode::Full) {
                TraceMode::Skeleton
            } else {
                self.trace_mode
            },
            keep: self.config.trace_keep,
            max_mb: self.config.trace_max_mb,
        });
        let (wake, wake_rx) = mpsc::channel(1);
        // `wake` goes to the supervisor, which keeps the channel open; the
        // runtime only ever listens on it.
        let router = router_handle(router);
        let main_id = AgentId::next();
        // The supervisor and the running turn share it: a finished
        // subagent reaches the turn that is waiting on it through here.
        let inbox = Arc::new(Scheduler::default());
        let subagents = Subagents::new(SubagentParts {
            parent: main_id,
            router: router.clone(),
            roles: self.build_roles(profile, &base, &child_system),
            max_concurrent: self.config.subagents.max_concurrent,
            max_iters: self.config.subagents.max_iters,
            long_max_iters: self.config.subagents.long_budget(),
            events: events.clone(),
            wake,
            inbox: Arc::clone(&inbox),
        });

        let mut tools = base;
        let mut resources = Resources::new(&self.root);
        if profile.tools.iter().any(|name| name == "watch") {
            let mut registry = ToolRegistry::new();
            let mut watches = resources.clone();
            watches.watches = Some(Arc::clone(&inbox.watches));
            registry
                .mount(profile, Some("watches"), watches)
                .map_err(AppError::Runtime)?;
            tools.extend(registry.merged_tools());
        }
        if self.config.subagents.enabled && !profile.agents.is_empty() {
            resources.bind_agents(subagents.clone(), subagents.role_specs());
        }
        resources.catalog = Some(Arc::new(RouterCatalog::new(router.clone())));
        if resources.spawner.is_some() {
            let mut registry = ToolRegistry::new();
            registry
                .mount(profile, Some("agents"), resources.clone())
                .map_err(AppError::Runtime)?;
            tools.extend(registry.merged_tools());
        }
        resources.memory = self.memory.clone();
        if self.tools.needs_skills() {
            resources.skills = Some(Arc::new(self.skills.sources().into_iter().collect()));
        }
        tools.extend(self.tools.driver_tools(&resources));
        let ptc = self.mount_ptc(profile, &mut tools);
        let mut names = std::collections::HashSet::new();
        for tool in &tools {
            if matches!(tool.name(), "tool_search" | "tool_invoke") || !names.insert(tool.name()) {
                return Err(AppError::Runtime(format!("duplicate tool {}", tool.name())));
            }
        }
        let can_plan = tools
            .iter()
            .any(|t| t.name() == "todo_write" && t.caps().plan_only);
        let mut main = Agent::with_router(router, tools)
            .with_id(main_id)
            .with_discovery(self.config.runtime.discovery.unwrap_or_default())
            .with_workspace((prompt.context && !restricted).then(|| self.root.clone()));
        if !restricted && let Some(browser) = self.browser_tool(profile) {
            main = main.with_frontend_tool(browser);
        }
        if !main_system.is_empty() {
            main = main.with_system(main_system);
        }
        let modes = Self::mode_specs(profile, ptc)?;
        let mut selection = main
            .selection()
            .with_modes(modes)
            .with_planning(can_plan)
            .with_project(self.access.guard.clone());
        selection.set_permissions(settings);
        main.set_selection(selection);
        if let Some(checklist) = &profile.checklist {
            main = main.with_checklist(checklist.clone());
        }
        if let Some(effort) = self
            .config
            .active_provider_config()
            .and_then(|provider| provider.reasoning_effort)
        {
            main.set_reasoning_effort(Some(effort));
        }
        Ok(AppAgents {
            permission_source: self.access.description(&self.config),
            legacy_context: !restricted
                && (!self.config.mcps.is_empty()
                    || self.config.runtime.js.is_some()
                    || !self.instructions.is_empty()
                    || !self.skills.ids().is_empty()
                    || matches!(self.trace_mode, TraceMode::Full)
                    || self
                        .memory
                        .as_ref()
                        .is_some_and(|m| m.freeze_catalog().is_some())),
            bundled_commands: if restricted {
                Vec::new()
            } else {
                profile.commands.clone()
            },
            plugin_runtime: self.plugin_runtime.clone(),
            main,
            subagents,
            events,
            wake_rx,
            inbox,
            memory: self.memory.clone(),
            session: sessions,
        })
    }

    fn mount_ptc(&self, profile: &Profile, tools: &mut Vec<Arc<dyn Tool>>) -> bool {
        let disabled = |name: &str| self.config.runtime.disable_tools.iter().any(|n| n == name);
        if disabled(PTC_TOOL) || !profile.modes.iter().any(|m| m.name == "ptc") {
            return false;
        }
        if !oven_js::ptc::SUPPORTED
            && self
                .config
                .ptc
                .is_some_and(|p| p.isolation != oven_js::ptc::Isolation::Process)
        {
            return false;
        }
        let Some(program) = Program::new(&self.root, tools, !disabled(APPLY_EDITS)) else {
            return false;
        };
        tools.push(Arc::new(program));
        true
    }

    fn mode_specs(profile: &Profile, ptc: bool) -> Result<Vec<ModeSpec>, AppError> {
        let mut modes = profile
            .modes
            .iter()
            .filter(|mode| mode.name != "ptc" || ptc)
            .map(|mode| {
                Ok(ModeSpec {
                    mode: mode.name.clone().try_into().map_err(AppError::Runtime)?,
                    instructions: if mode.name == "ptc" {
                        include_str!("../../../../runtime/prompts/ptc.md").into()
                    } else {
                        mode.instructions.clone()
                    },
                    offer_plan_tools: profile
                        .checklist
                        .as_ref()
                        .is_some_and(|p| p.mode == mode.name)
                        || mode.tools.as_ref().is_some_and(|names| {
                            names
                                .iter()
                                .any(|n| DEFINITIONS.get(n).is_some_and(|d| d.plan_only))
                        }),
                    tools: mode.tools.clone(),
                })
            })
            .collect::<Result<Vec<_>, AppError>>()?;
        if modes.is_empty() && !profile.modes.is_empty() {
            return Err(AppError::Runtime(
                "no enabled modes: PTC requires sandbox support and workspace reads".into(),
            ));
        }
        if modes.is_empty() {
            // Only profiles with no mode declarations reach this fallback.
            modes.push(ModeSpec {
                mode: oven_proto::AgentMode::Agent,
                instructions: String::new(),
                offer_plan_tools: false,
                tools: None,
            });
        }
        Ok(modes)
    }

    fn build_roles(
        &self,
        profile: &Profile,
        base: &[Arc<dyn Tool>],
        system: &str,
    ) -> Vec<SubagentRole> {
        let native = self.startup(&self.config).profile == oven_proto::PermissionProfile::Native;
        profile
            .agents
            .iter()
            .map(|role| {
                let tools = base
                    .iter()
                    .filter(|t| {
                        (!native
                            || (t.group() == "builtin"
                                && DEFINITIONS
                                    .get(t.name())
                                    .is_some_and(|d| d.service.is_none())))
                            && !DEFINITIONS.get(t.name()).is_some_and(|d| d.driver_only)
                            && (!role.read_only || t.caps().permission == ToolPermission::Read)
                            && role
                                .tools
                                .as_ref()
                                .is_none_or(|names| names.iter().any(|n| n == t.name()))
                    })
                    .cloned()
                    .collect();
                let prompt = if profile.prompt.context {
                    role_system(system, &role.name, &role.instructions)
                } else {
                    [system, &role.instructions]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n\n")
                };
                let mut child = SubagentRole::new(
                    RoleSpec {
                        name: role.name.clone(),
                        description: role.description.clone(),
                        read_only: role.read_only,
                    },
                    tools,
                    prompt,
                );
                child.discovery = self.config.runtime.discovery.unwrap_or_default();
                child.workspace = (profile.prompt.context
                    && !self.startup(&self.config).restricted())
                .then(|| self.root.clone());
                child.group_scope = role.tools.clone();
                child
            })
            .collect()
    }

    /// Start a long-lived app task with no session persistence.
    pub async fn open(&self) -> Result<App, AppError> {
        let agents = self.build_agent().await?;
        self.log_open(&agents.main);
        spawn_runtime(
            AppId::next(),
            agents,
            None,
            self.root.clone(),
            self.config.clone(),
            AppConfig::default_user_config_path(),
        )
        .ready()
        .await
    }

    /// Open without a session, run one prompt and shut down.
    pub async fn query(&self, prompt: impl Into<String>) -> Result<String, AppError> {
        let prompt = prompt.into();
        if self.startup(&self.config).profile == oven_proto::PermissionProfile::Native {
            let mut limited = Self::new(&self.root).with_config(self.config.clone()).await;
            limited.access.inputs = self.access.inputs;
            return limited.query_once(prompt).await;
        }
        self.query_once(prompt).await
    }

    async fn query_once(&self, prompt: String) -> Result<String, AppError> {
        if prompt.trim() == "/permissions"
            && self.startup(&self.config).profile == oven_proto::PermissionProfile::Workspace
        {
            let _ = oven_host::probe_mxc().await;
        }
        let app = match prompt.split_whitespace().next() {
            Some("/plugins" | "/usage" | "/permissions") if self.config.needs_setup() => {
                self.open_interactive().await?
            }
            _ => self.open().await?,
        };
        let out = app.prompt(prompt).await;
        app.shutdown().await;
        out
    }

    /// Open an interactive workspace without creating session files or
    /// updating the recent-session index. Allows setup before a provider is ready.
    pub async fn open_interactive(&self) -> Result<App, AppError> {
        let agents = self.build_interactive_agent(None).await?;
        self.log_open(&agents.main);
        spawn_runtime(
            AppId::next(),
            agents,
            None,
            self.root.clone(),
            self.config.clone(),
            AppConfig::default_user_config_path(),
        )
        .ready()
        .await
    }

    /// Start with a persisted session under the platform data dir. `Some(id)`
    /// resumes that session when its file exists; otherwise (or for `None`) a
    /// new session is started with an auto-generated uuid v7 id that the
    /// caller never has to provide. An existing session held by another
    /// writer opens as a read-only view of its persisted history.
    pub async fn open_session(&self, session_id: Option<&str>) -> Result<App, AppError> {
        let Some(dir) = dirs::sessions_dir() else {
            return self.open_interactive().await;
        };
        self.open_session_in(&dir, session_id).await
    }

    /// Same as [`AppBuilder::open_session`] with an explicit sessions directory.
    pub(crate) async fn open_session_in(
        &self,
        sessions_dir: &Path,
        session_id: Option<&str>,
    ) -> Result<App, AppError> {
        let candidate = Session::resolve(sessions_dir, session_id).await?;
        let session = match candidate.clone().lock_writer().await {
            Ok(writer) => writer,
            Err(crate::core::session::SessionError::Busy(_))
                if session_id == Some(candidate.id()) =>
            {
                return App::open_reader(candidate, self.root.clone(), &self.config).await;
            }
            Err(error) => return Err(error.into()),
        };
        self.open_locked_session(session).await
    }

    /// Retry a reader's writer lock without creating a new session or a
    /// second reader if the original was deleted or is still busy.
    pub async fn try_resume_writer(&self, id: &str) -> Result<Option<App>, AppError> {
        let Some(dir) = dirs::sessions_dir() else {
            return Ok(None);
        };
        let session = Session::open(&dir, id).await?;
        let session = match session.lock_writer().await {
            Ok(writer) => writer,
            Err(crate::core::session::SessionError::Busy(_)) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        if !session.path().is_file() {
            return Ok(None);
        }
        self.open_locked_session(session).await.map(Some)
    }

    async fn open_locked_session(&self, session: Session) -> Result<App, AppError> {
        let span = session_span(Some(session.id()));
        async {
            let prior = session.load_records().await?;
            session.collect_unused_images(&prior).await;
            let notice = working_dir_notice(&prior, &self.root);
            if let Some(notice) = &notice {
                tracing::warn!(notice = %notice, "session resumed in another directory");
            }
            let sessions = SessionStore::new(
                session.clone(),
                &self.root,
                false,
                session_format_version(&prior),
            );
            sessions.set_title(crate::session::session_title(&prior));
            let mut agents = self.build_interactive_agent(Some(sessions)).await?;
            hydrate_session(&mut agents.main, &prior);
            agents.main.ensure_session_meta(canonical_root(&self.root));
            self.log_open(&agents.main);
            let mut app = spawn_runtime(
                AppId::next(),
                agents,
                Some(session),
                self.root.clone(),
                self.config.clone(),
                AppConfig::default_user_config_path(),
            );
            app.set_startup_notice(notice);
            app.ready().await
        }
        .instrument(span)
        .await
    }

    fn log_open(&self, agent: &Agent) {
        tracing::info!(
            root = %oven_host::display_path(&self.root),
            model = %agent.model(),
            tool_count = self.tools.len(),
            mcp_count = self.mcps.len(),
            "app opened"
        );
    }
}
