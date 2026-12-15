//! End-to-end behavior of the embedded Lua tools using the public compatibility
//! constructors as well as the session adapters.
use super::{
    compat::*,
    lua::{LuaTool, ToolRegistry},
    report::MAX_REPORT_BYTES,
    services::Resources,
};
use crate::core::session::SessionStore;
use async_trait::async_trait;
use oven_agent::{
    CancellationToken, ModelCatalog, NodeOutcome, NodeReport, RoleSpec, Selection, SpawnRequest,
    SubagentSpawner, Tool, ToolOutcome, TurnContext,
};
use oven_llm::{ModelId, ModelInfo};
use oven_mem::MemoryStore;
use oven_proto::{AgentError, AgentMode, AnswerResponse, Question, ToolPermission, TurnId};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
fn notes(name: &str, store: Arc<MemoryStore>, sessions: Option<SessionStore>) -> LuaTool {
    LuaTool::bundled(
        name,
        Resources {
            memory: Some(store),
            sessions,
            ..Resources::new(".")
        },
    )
}
fn note(name: &str, store: Arc<MemoryStore>) -> LuaTool {
    notes(name, store, None)
}
fn test_context() -> TurnContext {
    test_context_in(AgentMode::Agent)
}
fn test_context_in(mode: AgentMode) -> TurnContext {
    TurnContext::new(
        TurnId::next(),
        CancellationToken::new(),
        Selection::new(mode, ModelId::new("default"), None),
    )
}
mod answer;
mod bash;
mod file_edit;
mod file_read;
mod file_write;
mod glob;
mod grep;
mod list_models;
mod memory_forget;
mod memory_list;
mod memory_read;
mod memory_search;
mod memory_view;
mod memory_write;
mod operations;
mod registry;
mod skill_read;
mod task;
mod web_fetch;
