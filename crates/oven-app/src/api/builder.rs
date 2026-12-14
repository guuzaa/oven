use std::path::{Path, PathBuf};
use std::sync::Arc;

use oven_agent::{
    Agent, InstructionDoc, MEMORY_PROMPT, RoleSpec, SubagentSpawner, TOP_LEVEL_PROMPT, Tool,
    load_instructions, router_handle, subagent_preamble,
};
#[cfg(test)]
use oven_llm::Provider;
use oven_llm::{Role, Router};
use oven_mem::MemoryStore;
use oven_proto::{AgentId, Record, ToolPermission};
use tokio::sync::mpsc;
use tracing::Instrument;

use crate::App;
use crate::ToolRegistry;
use crate::capabilities::mcp::McpRegistry;
use crate::capabilities::mcp::client::{DefaultMcpConnector, McpConnector};
use crate::capabilities::memory::{
    MemoryForgetTool, MemoryListTool, MemoryReadTool, MemorySearchTool, MemoryWriteTool,
};
use crate::capabilities::skills::{Skill, SkillRegistry};
use crate::capabilities::subagent::{Role as SubagentRole, SubagentParts, Subagents};
use crate::capabilities::tools::{
    AnswerTool, ListModelsTool, SkillReadTool, TaskOutputTool, TaskTool, TodoWriteTool,
};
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
use oven_proto::AppId;

/// Tools a subagent never mounts: the ones that speak to the user, manage
/// the caller's plan, or would nest delegation.
const CHILD_TOOLS_EXCLUDED: &[&str] = &[
    AnswerTool::NAME,
    TodoWriteTool::NAME,
    TaskTool::NAME,
    TaskOutputTool::NAME,
    MemoryWriteTool::NAME,
    MemoryForgetTool::NAME,
];

const EXPLORE_ROLE: &str = "explore";
const GENERAL_ROLE: &str = "general";
const EXPLORE_GUIDANCE: &str = "You may only read: search, read files, walk directories. You cannot \
write, edit or run anything, so report what should change instead of changing it. Name the files \
and line numbers you found.";
const GENERAL_GUIDANCE: &str = "You have the full tool set. Nobody can answer questions while you \
work, so make the reasonable assumption, state it in your answer, and carry on.";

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

fn append_memory(mut system: String, store: &MemoryStore) -> String {
    system = append_block(system, MEMORY_PROMPT);
    match store.freeze_catalog() {
        Some(catalog) => append_block(system, &catalog.text),
        None => system,
    }
}

#[cfg(test)]
impl AppBuilder {
    fn system_without_memory(&self) -> String {
        oven_agent::system_prompt(
            &self.root,
            &self.instructions,
            self.skills.merged_system_prompt(),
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
    config: AppConfig,
    skills: SkillRegistry,
    tools: ToolRegistry,
    mcps: McpRegistry,
    instructions: Vec<InstructionDoc>,
    memory: Option<Arc<MemoryStore>>,
    plugin_runtime: Arc<dyn oven_plugin::Runtime>,
    mcp_connector: Arc<dyn McpConnector>,
    /// What the trace beside the workspace keeps: the agent's events, one
    /// per line, in a file of their own.
    trace_mode: TraceMode,
}

impl AppBuilder {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            root: root.clone(),
            config: AppConfig::default(),
            skills: SkillRegistry::new(),
            tools: ToolRegistry::from_config(root, &[]),
            mcps: McpRegistry::new(),
            instructions: Vec::new(),
            memory: None,
            mcp_connector: Arc::new(DefaultMcpConnector),
            plugin_runtime: Arc::new(oven_lua::LuaRuntime),
            trace_mode: TraceMode::Skeleton,
        }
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

    /// What the trace beside the workspace keeps.
    ///
    /// Every run but a quiet one writes a trace of its own, so a session
    /// that is resumed leaves a second trace rather than a longer one. The
    /// trace keeps the shape of the run; `TraceMode::Full` keeps every
    /// word of it, and `TraceMode::Quiet` writes no trace at all.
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
    /// (see [`crate::capabilities::tools::ToolRegistry`]).
    pub fn register_skill(&mut self, skill: Box<dyn Skill>) {
        self.skills.register(skill);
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
        let cfg = AppConfig::load(user.as_deref(), Some(&project)).await?;
        self.apply_config(cfg).await;
        Ok(())
    }

    /// Use an explicit, already-loaded config (e.g. for tests).
    pub async fn with_config(mut self, config: AppConfig) -> Self {
        self.apply_config(config).await;
        self
    }

    async fn apply_config(&mut self, config: AppConfig) {
        self.tools = ToolRegistry::from_config(&self.root, &config.tools);
        self.mcps = McpRegistry::new();
        self.skills = SkillRegistry::new();
        self.skills
            .load_from_dirs(&dirs::skill_dirs(&self.root))
            .await;
        self.instructions = load_instructions(dirs::config_home().as_deref(), &self.root).await;

        for (id, server) in &config.mcps {
            let _ = self.mcps.register(id.clone(), server.clone());
        }
        let sources = Arc::new(
            self.skills
                .sources()
                .into_iter()
                .collect::<std::collections::BTreeMap<_, _>>(),
        );
        self.tools.register("read_skill", move || {
            Box::new(SkillReadTool::new(sources.clone()))
        });
        self.config = config;
    }

    /// Share this session's store with a frontend that edits notes.
    pub fn memory_store(&self) -> Option<Arc<MemoryStore>> {
        self.memory.clone()
    }

    /// Load durable memory from the workspace and user roots. Without it the
    /// builder mounts no memory tools and adds nothing to the system prompt.
    pub async fn load_memory(&mut self) {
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
            .ok_or_else(|| AppError::Provider("no active provider configured".into()))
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

    /// Compose one app's agents: the conversation driver, the subagents it
    /// may spawn, and the bus they report on. Building them together is what
    /// lets a subagent share the driver's router and publish while the
    /// runtime is busy with a turn of its own.
    pub(crate) async fn build_agent_with_router(
        &self,
        router: Router,
        sessions: Option<SessionStore>,
    ) -> Result<AppAgents, AppError> {
        let mut base = self.tools.merged_tools();
        let mcp_tools = self
            .mcp_connector
            .connect(&self.mcps, &self.root)
            .await
            .map_err(AppError::Mcp)?;
        base.extend(mcp_tools.into_iter().map(|t| Arc::new(t) as Arc<dyn Tool>));
        if let Some(store) = &self.memory {
            base.push(Arc::new(MemoryListTool(Arc::clone(store))));
            base.push(Arc::new(MemorySearchTool(Arc::clone(store))));
            base.push(Arc::new(MemoryReadTool::new(Arc::clone(store))));
            base.push(Arc::new(MemoryWriteTool::new(
                Arc::clone(store),
                sessions.clone(),
            )));
            base.push(Arc::new(MemoryForgetTool::new(Arc::clone(store))));
        }

        let mut child_system = oven_agent::system_prompt(
            &self.root,
            &self.instructions,
            self.skills.merged_system_prompt(),
        );
        if let Some(store) = &self.memory {
            child_system = append_memory(child_system, store);
        }
        let main_system = format!("{}\n\n{child_system}", TOP_LEVEL_PROMPT.trim());
        let events = EventBus::new().with_trace(TraceSettings {
            mode: self.trace_mode,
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
            roles: Self::build_roles(&base, &child_system),
            max_concurrent: self.config.subagents.max_concurrent,
            max_iters: self.config.subagents.max_iters,
            events: events.clone(),
            wake,
            inbox: Arc::clone(&inbox),
        });

        let mut tools = base;
        if self.config.subagents.enabled {
            let spawner: Arc<dyn SubagentSpawner> = subagents.clone();
            tools.push(Arc::new(TaskTool::new(
                spawner.clone(),
                subagents.role_specs(),
            )));
            tools.push(Arc::new(TaskOutputTool::new(spawner)));
            tools.push(Arc::new(ListModelsTool::new(Arc::new(RouterCatalog::new(
                router.clone(),
            )))));
        }
        let mut main = Agent::with_router(router, tools)
            .with_id(main_id)
            .with_system(main_system);
        if let Some(effort) = self
            .config
            .active_provider_config()
            .and_then(|provider| provider.reasoning_effort)
        {
            main.set_reasoning_effort(Some(effort));
        }
        Ok(AppAgents {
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

    /// The roles a subagent may run as. Tools are partitioned by what they
    /// may do rather than listed by hand, so a tool that joins the read-only
    /// set reaches `explore` without touching this.
    fn build_roles(base: &[Arc<dyn Tool>], system: &str) -> Vec<SubagentRole> {
        let child_tools = |keep: fn(&Arc<dyn Tool>) -> bool| -> Vec<Arc<dyn Tool>> {
            base.iter()
                .filter(|tool| !CHILD_TOOLS_EXCLUDED.contains(&tool.name()) && keep(tool))
                .cloned()
                .collect()
        };
        vec![
            SubagentRole::new(
                RoleSpec {
                    name: EXPLORE_ROLE.into(),
                    description: "read-only search and reading; it cannot change anything".into(),
                    read_only: true,
                },
                child_tools(|tool| tool.caps().permission == ToolPermission::Read),
                role_system(system, EXPLORE_ROLE, EXPLORE_GUIDANCE),
            ),
            SubagentRole::new(
                RoleSpec {
                    name: GENERAL_ROLE.into(),
                    description: "every tool, including writes and shell commands".into(),
                    read_only: false,
                },
                child_tools(|_| true),
                role_system(system, GENERAL_ROLE, GENERAL_GUIDANCE),
            ),
        ]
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
        let app = self.open().await?;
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
    /// caller never has to provide.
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
        let session = Session::resolve(sessions_dir, session_id)
            .await?
            .lock_writer()
            .await?;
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
            let mut agents = self.build_interactive_agent(Some(sessions)).await?;
            let records: Vec<_> = prior
                .iter()
                .filter(
                    |r| !matches!(r, Record::Message { message, .. } if message.role == Role::System),
                )
                .cloned()
                .collect();
            agents.main.restore_history(records);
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
            root = %self.root.display(),
            model = %agent.model(),
            tool_count = self.tools.len(),
            mcp_count = self.mcps.len(),
            "app opened"
        );
    }
}
