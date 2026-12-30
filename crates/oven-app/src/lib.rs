//! Service composition behind the `App` facade.
//!
//! Layers, top to bottom; a layer reaches only into the ones below it:
//!
//! 1. `api` — the `App` handle a frontend talks to, and its builder
//! 2. `runtime` — the conversation loop and the state shared with it
//! 3. `commands` — slash commands
//! 4. `capabilities` — tools, subagents, MCP servers
//! 5. `core` — config, state, events, persistence
//! 6. `platform` — paths, logging, the local shell envelope
//!
//! One edge moves the other way: the runtime also assembles the `App`
//! handle the facade hands out.
//!
//! Below all of them sits `oven-proto`: the events, state and commands a
//! frontend shares with the runtime. This crate speaks it; it does not own it.

mod api;
mod capabilities;
mod client;
mod commands;
mod core;
mod platform;
mod runtime;
#[cfg(test)]
mod test_support;

pub use api::app::bridge::Bridge;
pub use api::{App, AppBuilder};
pub mod browser;
pub mod errors;
pub mod keybindings;
pub mod ptc;
#[cfg(feature = "skill-market")]
pub mod skill_market;
pub use capabilities::compat::{
    AnswerTool, BUILTIN_TOOLS, BashTool, BuiltinTool, FileEditTool, FileReadTool, FileWriteTool,
    GlobTool, GrepTool, ListModelsTool, SkillReadTool, TaskOutputTool, TaskTool, TodoWriteTool,
    WebFetchTool,
};
pub use capabilities::js::ToolRegistry;
pub use capabilities::mcp;
pub use capabilities::skills::{SKILL_FILE, Skill, SkillRegistry};
pub use capabilities::view::present_tool;
pub use client::Headless;
pub use commands::parse_provider_setup;
pub use core::config::McpServerConfig;
pub use core::error::AppError;
pub use core::event::SessionEvent;
pub use core::mention::FileMentions;
pub use core::provider::{provider_catalog, provider_models, verify};
pub use core::session;
pub use core::{complete, config};
pub use oven_agent::{
    CancellationToken, NOTICE_MARK, RoleSpec, WATCH_MARK, notice_body, sandbox_status,
};
pub use oven_js::{init_plugin_processes, ptc::SUPPORTED as PTC_SUPPORTED};
pub use oven_plugin as plugin;
pub use oven_proto::{
    APPLY_EDITS, AgentError, AgentEvent, AgentEventEnvelope, AgentId, AgentMode, AnswerResponse,
    AppEvent, AppEventKind, AppId, AppLevels, AppPhase, AppState, ApprovalDecision, ApprovalMode,
    ApprovalScope, ApprovalSpec, COMPACTION_CANCELLED, CallOutcome, ChangeIndex, ChangeKind,
    ChangedFile, Command, CommandResult, CompactionEvent, ContextArchive, Delivery,
    HistoryChangeReason, HistoryEntry, Incomplete, Input, InputId, LoopLimitDecision, ModelChoice,
    ModelSettings, NodeInfo, NodeStatus, PTC_TOOL, PermissionProfile, PermissionReceipt,
    PermissionSettings, PermissionState, PluginInfo, PluginProgress, PluginReview, Principal,
    ProviderSettings, ProviderView, PtcIsolation, Question, QuestionOption, QueuedInput,
    QueuedInputView, SandboxIssue, SandboxStatus, SessionState, ShellEvent, StepStop, StreamEvent,
    SubagentEvent, TodoItem, TodoList, TodoStatus, ToolCallId, ToolEvent, ToolOutputStream,
    ToolResult, ToolView, TurnChanges, TurnEvent, TurnId, UserRequestId, UserResponse, WatchEvent,
    WatchInfo, workflow_label,
};
pub use platform::shell::{LocalShell, ShellInput, display_shell_line};
pub use platform::{dirs, log, trace};
pub use runtime::watches::valid_watch_args;

pub mod images;
pub mod memory;
pub mod trust;
