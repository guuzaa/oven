const EXPLORE_ROLE: &str = "explore";
const GENERAL_ROLE: &str = "general";
const EXPLORE_GUIDANCE: &str = "You may only read: search, read files, walk directories. You cannot \
write, edit or run anything, so report what should change instead of changing it. Name the files \
and line numbers you found.";
const GENERAL_GUIDANCE: &str = "Use the tools available to your role. Nobody can answer questions while you \
work, so make the reasonable assumption, state it in your answer, and carry on.";

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures::stream::BoxStream;
use oven_agent::{
    CancellationToken, MEMORY_PROMPT, SpawnRequest, SubagentSpawner, TOP_LEVEL_PROMPT, TurnContext,
};
use oven_llm::{
    CallOptions, ContentBlock, ModelId, ModelInfo, Provider, ProviderError, ProviderName, Request,
    Response, Role, StopReason, StreamEvent, ToolUse, Usage,
};
use oven_mem::{MemoryRoots, MemoryStore};
use oven_proto::{NullSink, TurnId};

use crate::capabilities::compat::ListModelsTool;
use crate::core::config::AppConfig;

use super::AppBuilder;

const MEMORY_ID: &str = "proxy-requires-http2";
const MEMORY_DESCRIPTION: &str = "The internal proxy only speaks HTTP/2.";
const CATALOG_ENTRY: &str =
    "- workspace/proxy-requires-http2 The internal proxy only speaks HTTP/2.";
const MEMORY_TAG: &str = "<memory>";
const SUBAGENT_MARK: &str = "You are a subagent";
const EXPLORE_MARK: &str = "# Your role: explore";
const GENERAL_MARK: &str = "# Your role: general";

fn memory_file() -> String {
    format!("---\nkind: fact\ndescription: {MEMORY_DESCRIPTION}\n---\n\nbody\n")
}

fn write_workspace_memory(root: &Path) {
    let dir = root.join(".oven").join("memory");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{MEMORY_ID}.md")), memory_file()).unwrap();
}

struct CapturedPrompt {
    driver: String,
    explore: String,
    general: String,
    driver_tools: Vec<String>,
    mounted_explore_tools: Vec<String>,
    explore_tools: Vec<String>,
    general_tools: Vec<String>,
}

#[derive(Clone)]
struct SeenCall {
    system: String,
    tools: Vec<String>,
}

struct CaptureProvider {
    calls: Arc<Mutex<Vec<SeenCall>>>,
}

#[async_trait]
impl Provider for CaptureProvider {
    async fn complete(
        &self,
        req: &Request,
        _options: &CallOptions,
    ) -> Result<Response, ProviderError> {
        self.calls.lock().unwrap().push(SeenCall {
            system: req.system.clone().unwrap_or_default(),
            tools: req.tools.iter().map(|tool| tool.name.clone()).collect(),
        });
        Ok(Response {
            id: "resp".into(),
            model: "mock".into(),
            role: Role::Assistant,
            content: vec![ContentBlock::text("ok")],
            stop_reason: Some(StopReason::EndTurn),
            usage: Some(Usage {
                input_tokens: 1,
                output_tokens: 1,
                cache_read_tokens: None,
                reasoning_tokens: 0,
            }),
        })
    }

    async fn stream(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
        Err(ProviderError::Api {
            status: 500,
            body: "stream disabled in mock".into(),
        })
    }

    fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        ModelInfo::non_streaming(&self.provider_name(), id)
    }

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom("mock".into())
    }
}

/// Memory roots the caller owns, so the developer's `~/.oven/memory` never
/// leaks into the prompt these tests assert on.
async fn isolated_app(root: &Path, config: AppConfig) -> AppBuilder {
    let mut app = AppBuilder::legacy_fixture(root).with_config(config).await;
    let store = MemoryStore::load(MemoryRoots {
        workspace: root.join(".oven").join("memory"),
        user: Some(root.join("user-memory")),
    })
    .await;
    app.set_memory(Arc::new(store));
    app
}

async fn capture(root: &Path, config: AppConfig) -> CapturedPrompt {
    capture_app(isolated_app(root, config).await).await
}

#[tokio::test]
async fn browser_follows_resolved_tool_list_only_on_the_desktop_driver() {
    let root = tempfile::tempdir().unwrap();
    for (js, tools, disabled, expected) in [
        ("", None, false, true),
        ("", None, true, false),
        (r#"oven.setTools(["file_read"])"#, None, false, false),
        ("oven.setTools([])", None, false, false),
        (r#"oven.setTools(["browser"])"#, None, false, true),
        (
            r#"oven.setTools(["browser"])"#,
            Some("file_read"),
            false,
            false,
        ),
        ("", Some("file_read"), false, false),
        ("", Some("browser"), false, true),
        ("", Some("browser"), true, false),
    ] {
        let mut config = AppConfig::default();
        config.runtime.js = Some(js.into());
        config.tools = tools.into_iter().map(String::from).collect();
        if disabled {
            config.runtime.disable_tools.push("browser".into());
        }
        let (tool, host) = crate::browser::channel();
        host.controller.send_replace(Some(1));
        let app = isolated_app(root.path(), config)
            .await
            .with_desktop_browser(tool);
        let req = capture_app(app).await;
        let contains = |names: &[String]| names.iter().any(|name| name == "browser");
        assert_eq!(
            contains(&req.driver_tools),
            expected,
            "{js} {tools:?} {disabled}"
        );
        assert!(!contains(&req.explore_tools) && !contains(&req.general_tools));
    }
}

async fn capture_app(app: AppBuilder) -> CapturedPrompt {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let mut agents = app
        .build_agent_with_provider(Box::new(CaptureProvider {
            calls: Arc::clone(&calls),
        }))
        .await
        .unwrap();
    let ctx = TurnContext::new(
        TurnId::next(),
        CancellationToken::new(),
        agents.main.selection(),
    );
    agents
        .main
        .step(&mut NullSink, &ctx, 1)
        .await
        .expect("driver step");
    for (role, prompt) in [("explore", "look"), ("general", "do")] {
        agents
            .subagents
            .spawn(SpawnRequest {
                call_id: None,
                session_id: None,
                role: role.into(),
                label: prompt.into(),
                prompt: prompt.into(),
                background: true,
                long_running: false,
                model: agents.main.model(),
                reasoning_effort: None,
                cancellation: CancellationToken::new(),
            })
            .await
            .unwrap()
            .join()
            .await
            .unwrap();
    }
    let calls = calls.lock().unwrap().clone();
    let call = |mark: &str| {
        calls
            .iter()
            .find(|call| call.system.contains(mark))
            .expect("matching request")
    };
    let driver = calls
        .iter()
        .find(|call| !call.system.contains(SUBAGENT_MARK))
        .expect("driver system");
    let explore = call(EXPLORE_MARK);
    let general = call(GENERAL_MARK);
    CapturedPrompt {
        driver: driver.system.clone(),
        explore: explore.system.clone(),
        general: general.system.clone(),
        driver_tools: driver.tools.clone(),
        mounted_explore_tools: agents.subagents.mounted_role_tools(EXPLORE_ROLE),
        explore_tools: explore.tools.clone(),
        general_tools: general.tools.clone(),
    }
}

fn base_prompt(app: &AppBuilder) -> String {
    app.system_without_memory()
}

fn memory_prompt_config() -> AppConfig {
    // Keep the general role's prompt independent of the host's sandbox probe.
    let mut config = AppConfig::default();
    config.runtime.disable_tools.push("bash".into());
    config
}

fn main_prompt(common: &str) -> String {
    format!("{}\n\n{common}", TOP_LEVEL_PROMPT.trim())
}

fn common_of_driver(driver: &str) -> &str {
    driver
        .strip_prefix(TOP_LEVEL_PROMPT.trim())
        .and_then(|rest| rest.strip_prefix("\n\n"))
        .expect("driver starts with the top-level prompt")
}

#[tokio::test]
async fn minimal_profiles_load_memory_only_when_requested() {
    let root = tempfile::tempdir().unwrap();
    for (tool, needs_memory) in [("file_read", false), ("memory_read", true)] {
        let mut config = AppConfig::default();
        config.runtime.defaults = Some(false);
        config.tools = vec![tool.into()];
        let mut app = AppBuilder::legacy_fixture(root.path())
            .with_config(config)
            .await;
        app.load_memory().await;
        assert_eq!(app.memory_store().is_some(), needs_memory, "{tool}");
    }
}

#[tokio::test]
async fn disabling_the_implicit_agent_leaves_no_mode_to_run() {
    let root = tempfile::tempdir().unwrap();
    let mut config = AppConfig::default();
    config.runtime.defaults = Some(false);
    config.runtime.disable_modes = vec!["agent".into()];
    let app = AppBuilder::legacy_fixture(root.path())
        .with_config(config)
        .await;
    assert!(matches!(app.runtime_profile(), Err(e) if e.to_string().contains("no enabled modes")));
}

#[tokio::test]
async fn headless_query_requires_a_selected_provider() {
    let dir = tempfile::tempdir().unwrap();
    let app = AppBuilder::legacy_fixture(dir.path())
        .with_config(AppConfig::empty())
        .await;
    let err = app.query("hello").await.unwrap_err();
    assert!(err.to_string().contains("no active provider configured"));
}

#[tokio::test]
async fn catalog_reaches_driver_and_role_prompts() {
    let tmp = tempdir::TempDir::new("memory-prompt").unwrap();
    write_workspace_memory(tmp.path());
    let captured = capture(tmp.path(), memory_prompt_config()).await;
    assert!(
        captured.driver.contains(&format!("\n\n{MEMORY_TAG}\n")),
        "catalog is separated by a blank line"
    );
    assert!(captured.driver.contains(CATALOG_ENTRY));
    assert!(captured.driver.contains(TOP_LEVEL_PROMPT.trim()));
    let common = common_of_driver(&captured.driver);
    assert_eq!(
        captured.explore,
        super::role_system(common, EXPLORE_ROLE, EXPLORE_GUIDANCE)
    );
    assert_eq!(
        captured.general,
        super::role_system(common, GENERAL_ROLE, GENERAL_GUIDANCE)
    );
    assert!(captured.explore.contains(CATALOG_ENTRY));
    assert!(captured.general.contains(CATALOG_ENTRY));
    assert!(!captured.explore.contains(TOP_LEVEL_PROMPT.trim()));
    assert!(!captured.general.contains(TOP_LEVEL_PROMPT.trim()));
}

#[tokio::test]
async fn only_the_general_role_needs_guidance_when_shell_is_blocked() {
    let tmp = tempfile::tempdir().unwrap();
    let captured = capture(tmp.path(), AppConfig::default()).await;
    let blocked = crate::sandbox_status().unavailable();
    let notice = "Shell commands are unavailable";
    assert!(!has_tool(&captured.explore_tools, "bash"));
    assert!(!captured.explore.contains(notice));
    assert_eq!(has_tool(&captured.general_tools, "bash"), !blocked);
    assert_eq!(captured.general.contains(notice), blocked);
}

#[tokio::test]
async fn driver_only_tools_stay_out_of_role_prompts() {
    let tmp = tempdir::TempDir::new("top-level-prompt").unwrap();
    let captured = capture(tmp.path(), AppConfig::default()).await;
    for prompt in [&captured.explore, &captured.general] {
        for tool in ["`answer`", "`todo_write`", "`task`"] {
            assert!(!prompt.contains(tool), "{tool}");
        }
    }
}

#[tokio::test]
async fn guidance_precedes_catalog() {
    let tmp = tempdir::TempDir::new("memory-guidance-order").unwrap();
    write_workspace_memory(tmp.path());
    let captured = capture(tmp.path(), AppConfig::default()).await;
    let guidance = captured
        .driver
        .find(MEMORY_PROMPT)
        .expect("memory guidance");
    let catalog = captured.driver.find(MEMORY_TAG).expect("memory catalog");
    assert!(guidance < catalog);
}

#[tokio::test]
async fn empty_store_adds_guidance_without_catalog() {
    let tmp = tempdir::TempDir::new("memory-prompt-empty").unwrap();
    let app = isolated_app(tmp.path(), memory_prompt_config()).await;
    let common = super::append_block(base_prompt(&app), MEMORY_PROMPT);
    let empty = capture_app(app).await;
    assert_eq!(empty.driver, main_prompt(&common));
    assert!(!empty.driver.contains(MEMORY_TAG));
    assert_eq!(
        empty.explore,
        super::role_system(&common, EXPLORE_ROLE, EXPLORE_GUIDANCE)
    );
    assert_eq!(
        empty.general,
        super::role_system(&common, GENERAL_ROLE, GENERAL_GUIDANCE)
    );
}

#[tokio::test]
async fn unloaded_matches_prompt_without_memory() {
    let tmp = tempdir::TempDir::new("memory-prompt-off").unwrap();
    write_workspace_memory(tmp.path());
    let app = AppBuilder::legacy_fixture(tmp.path())
        .with_config(memory_prompt_config())
        .await;
    let common = base_prompt(&app);
    let disabled = capture_app(app).await;
    assert_eq!(disabled.driver, main_prompt(&common));
    assert!(!disabled.driver.contains(MEMORY_PROMPT));
    assert!(!disabled.driver.contains(MEMORY_TAG));
    assert!(!has_tool(&disabled.driver_tools, "memory_list"));
    assert_eq!(
        disabled.explore,
        super::role_system(&common, EXPLORE_ROLE, EXPLORE_GUIDANCE)
    );
    assert_eq!(
        disabled.general,
        super::role_system(&common, GENERAL_ROLE, GENERAL_GUIDANCE)
    );
    assert!(
        !disabled
            .explore_tools
            .iter()
            .any(|name| name == "memory_read")
    );
}

#[tokio::test]
async fn memory_read_is_in_the_explore_tool_set() {
    let tmp = tempdir::TempDir::new("memory-read-explore").unwrap();
    let captured = capture(tmp.path(), AppConfig::default()).await;
    // The legacy role still mounts these readers. This direct child has no
    // controller or host grant, so its actual requests must omit them.
    for name in ["memory_search", "memory_list", "memory_read"] {
        assert!(has_tool(&captured.mounted_explore_tools, name), "{name}");
        assert!(has_tool(&captured.driver_tools, name), "{name}");
        assert!(!has_tool(&captured.explore_tools, name), "{name}");
        assert!(!has_tool(&captured.general_tools, name), "{name}");
    }
}

fn has_tool(tools: &[String], name: &str) -> bool {
    tools.iter().any(|tool| tool == name)
}

#[tokio::test]
async fn memory_writers_are_excluded_from_subagent_roles() {
    let tmp = tempdir::TempDir::new("memory-write-roles").unwrap();
    let captured = capture(tmp.path(), AppConfig::default()).await;
    assert!(has_tool(&captured.driver_tools, "memory_write"));
    assert!(!has_tool(&captured.explore_tools, "memory_write"));
    assert!(!has_tool(&captured.general_tools, "memory_write"));
    assert!(has_tool(&captured.driver_tools, "memory_forget"));
    assert!(!has_tool(&captured.explore_tools, "memory_forget"));
    assert!(!has_tool(&captured.general_tools, "memory_forget"));
}

#[tokio::test]
async fn list_models_is_mounted_for_the_driver_only() {
    let tmp = tempdir::TempDir::new("model-list-mount").unwrap();
    let captured = capture(tmp.path(), AppConfig::default()).await;
    assert!(has_tool(&captured.driver_tools, ListModelsTool::NAME));
    assert!(!has_tool(&captured.explore_tools, ListModelsTool::NAME));
    assert!(!has_tool(&captured.general_tools, ListModelsTool::NAME));

    let off = capture(
        tmp.path(),
        AppConfig {
            subagents: crate::core::config::SubagentConfig {
                enabled: false,
                ..AppConfig::default().subagents
            },
            ..AppConfig::default()
        },
    )
    .await;
    assert!(!has_tool(&off.driver_tools, ListModelsTool::NAME));
}

struct ScriptedProvider {
    systems: Arc<Mutex<Vec<String>>>,
    responses: Mutex<VecDeque<Response>>,
}

#[async_trait]
impl Provider for ScriptedProvider {
    async fn complete(
        &self,
        req: &Request,
        _options: &CallOptions,
    ) -> Result<Response, ProviderError> {
        if !self.systems.lock().unwrap().is_empty() {
            assert!(req.messages.iter().any(|m|m.content.iter().any(|b|matches!(b,ContentBlock::Text{text} if text.contains("<memory_changes>") && text.contains("brand new description")))));
        }
        self.systems
            .lock()
            .unwrap()
            .push(req.system.clone().unwrap_or_default());
        self.responses
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| ProviderError::Api {
                status: 500,
                body: "no more mock responses".into(),
            })
    }

    async fn stream(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
        Err(ProviderError::Api {
            status: 500,
            body: "stream disabled in mock".into(),
        })
    }

    fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        ModelInfo::non_streaming(&self.provider_name(), id)
    }

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom("mock".into())
    }
}

fn tool_response(name: &str, input: serde_json::Value) -> Response {
    Response {
        id: "resp".into(),
        model: "mock".into(),
        role: Role::Assistant,
        content: vec![ContentBlock::ToolUse(ToolUse::new("c1", name, input))],
        stop_reason: Some(StopReason::ToolUse),
        usage: Some(Usage {
            input_tokens: 1,
            output_tokens: 1,
            cache_read_tokens: None,
            reasoning_tokens: 0,
        }),
    }
}

fn text_response(text: &str) -> Response {
    Response {
        id: "resp".into(),
        model: "mock".into(),
        role: Role::Assistant,
        content: vec![ContentBlock::text(text)],
        stop_reason: Some(StopReason::EndTurn),
        usage: Some(Usage {
            input_tokens: 1,
            output_tokens: 1,
            cache_read_tokens: None,
            reasoning_tokens: 0,
        }),
    }
}

#[tokio::test]
async fn write_does_not_change_the_driver_system_prompt() {
    let tmp = tempdir::TempDir::new("memory-write-frozen").unwrap();
    write_workspace_memory(tmp.path());
    let systems = Arc::new(Mutex::new(Vec::new()));
    let app = isolated_app(tmp.path(), AppConfig::default()).await;
    let mut agents = app
        .build_agent_with_provider(Box::new(ScriptedProvider {
            systems: Arc::clone(&systems),
            responses: Mutex::new(VecDeque::from([
                tool_response(
                    "memory_write",
                    serde_json::json!({
                        "scope": "workspace",
                        "id": MEMORY_ID,
                        "kind": "fact",
                        "description": "brand new description",
                        "body": "updated body\n",
                    }),
                ),
                text_response("done"),
            ])),
        }))
        .await
        .unwrap();
    let ctx = TurnContext::new(
        TurnId::next(),
        CancellationToken::new(),
        agents.main.selection(),
    );
    agents.main.step(&mut NullSink, &ctx, 1).await.unwrap();
    agents.main.step(&mut NullSink, &ctx, 2).await.unwrap();
    let systems = systems.lock().unwrap().clone();
    assert_eq!(systems.len(), 2);
    assert_eq!(systems[0], systems[1]);
    assert!(systems[0].contains(CATALOG_ENTRY));
    assert!(!systems[0].contains("brand new description"));
    let raw = std::fs::read_to_string(
        tmp.path()
            .join(".oven")
            .join("memory")
            .join(format!("{MEMORY_ID}.md")),
    )
    .unwrap();
    assert!(raw.contains("brand new description"));
}

#[tokio::test]
async fn session_profile_tools_are_driver_only_and_honor_disabled_operations() {
    let root = tempfile::tempdir().unwrap();
    let mut cfg = AppConfig::default();
    cfg.runtime.js = Some(
        r#"
        oven.registerTool({name:"summary",parameters:{type:"object"},
            operations:["models.list","agent.reports"],execute:async function() { return "ok" }})
    "#
        .into(),
    );
    let allowed = capture(root.path(), cfg.clone()).await;
    assert!(has_tool(&allowed.driver_tools, "summary"));
    assert!(!has_tool(&allowed.explore_tools, "summary"));
    assert!(!has_tool(&allowed.general_tools, "summary"));
    for op in ["task_output", "list_models"] {
        cfg.runtime.disable_tools = vec![op.into()];
        assert!(!has_tool(
            &capture(root.path(), cfg.clone()).await.driver_tools,
            "summary"
        ));
    }
    cfg.runtime.disable_tools.clear();
    cfg.subagents.enabled = false;
    assert!(!has_tool(
        &capture(root.path(), cfg).await.driver_tools,
        "summary"
    ));
}

#[tokio::test]
async fn restricted_boot_never_connects_or_injects_ambient_context() {
    use crate::capabilities::mcp::{McpConnector, McpRegistry, McpTool};
    struct ForbiddenConnector;
    #[async_trait]
    impl McpConnector for ForbiddenConnector {
        async fn connect(&self, _: &McpRegistry, _: &Path) -> Result<Vec<McpTool>, String> {
            panic!("restricted boot reached MCP connector")
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write_workspace_memory(root);
    std::fs::write(root.join("AGENTS.md"), "IMPLICIT_FIXTURE").unwrap();
    std::fs::create_dir_all(root.join(".oven/skills/unsafe")).unwrap();
    std::fs::write(
        root.join(".oven/skills/unsafe/SKILL.md"),
        "---\ndescription: IMPLICIT_FIXTURE\n---\nbody",
    )
    .unwrap();
    let cfg=toml::from_str("[permissions]\nprofile='workspace'\n[mcps.fixture]\ncommand='must-not-run'\n[runtime]\njs='invalid javascript!'").unwrap();
    let (browser, host) = crate::browser::channel();
    host.controller.send_replace(Some(1));
    let mut builder = AppBuilder::new(root)
        .with_mcp_connector(Arc::new(ForbiddenConnector))
        .with_desktop_browser(browser)
        .with_config(cfg)
        .await;
    builder.load_memory().await;
    assert!(builder.memory_store().is_none());
    assert!(builder.instructions.is_empty() && builder.skills().ids().is_empty());
    assert!(builder.mcps().is_empty());
    let request = capture_app(builder).await;
    for prompt in [request.driver, request.explore, request.general] {
        assert!(!prompt.contains("IMPLICIT_FIXTURE") && !prompt.contains(MEMORY_DESCRIPTION));
    }
    assert!(request.driver_tools.iter().any(|s| s == "file_read"));
    assert!(
        !request
            .driver_tools
            .iter()
            .any(|s| s == "browser" || s.starts_with("memory_"))
    );
}
