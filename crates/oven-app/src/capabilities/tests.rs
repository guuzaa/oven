//! End-to-end behavior of the embedded QuickJS tools using the public compatibility
//! constructors as well as the session adapters.
use super::{
    compat::*,
    js::{JsTool, ToolRegistry},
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
fn notes(name: &str, store: Arc<MemoryStore>, sessions: Option<SessionStore>) -> JsTool {
    JsTool::bundled(
        name,
        Resources {
            memory: Some(store),
            sessions,
            ..Resources::new(".")
        },
    )
}
fn note(name: &str, store: Arc<MemoryStore>) -> JsTool {
    notes(name, store, None)
}
fn test_context() -> TurnContext {
    test_context_in(AgentMode::Agent)
}
fn test_context_in(mode: AgentMode) -> TurnContext {
    test_context_with_model(mode, "default")
}
fn test_context_with_model(mode: AgentMode, model: &str) -> TurnContext {
    TurnContext::new(TurnId::next(), CancellationToken::new(), {
        // This suite exercises the standalone, direct service adapters.
        let mut selection = Selection::new(mode, ModelId::new(model), None);
        selection.set_permissions(oven_proto::PermissionSettings {
            profile: oven_proto::PermissionProfile::Legacy,
            ..Default::default()
        });
        selection
    })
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
