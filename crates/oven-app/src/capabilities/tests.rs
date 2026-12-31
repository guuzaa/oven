//! End-to-end behavior of the embedded QuickJS tools using the public compatibility
//! constructors as well as the session adapters.
use super::{
    compat::*,
    js::{JsTool, ToolRegistry},
    report::MAX_REPORT_BYTES,
    services::Resources,
};
use crate::core::session::SessionStore;
use crate::test_support::write_fixture;
use async_trait::async_trait;
use oven_agent::{
    CancellationToken, ModelCatalog, NodeOutcome, NodeReport, RoleSpec, Selection, SpawnRequest,
    SubagentSpawner, Tool, ToolOutcome, TurnContext,
};
use oven_llm::{ModelId, ModelInfo};
use oven_mem::{MemoryRoots, MemoryStore};
use oven_proto::{AgentError, AgentMode, AnswerResponse, Question, ToolPermission, TurnId};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
async fn memory_store(tmp: &tempdir::TempDir, user: bool) -> Arc<MemoryStore> {
    Arc::new(
        MemoryStore::load(MemoryRoots {
            workspace: tmp.path().join("workspace"),
            user: user.then(|| tmp.path().join("user")),
        })
        .await,
    )
}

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

fn tmp_dir() -> tempdir::TempDir {
    tempdir::TempDir::new("oven-test").unwrap()
}

fn with_files(files: &[(&str, &str)]) -> tempdir::TempDir {
    let tmp = tmp_dir();
    for (name, contents) in files {
        write_fixture(tmp.path(), name, contents);
    }
    tmp
}

trait TestTool: Tool {
    async fn output(&self, input: &Value) -> String {
        self.run_ok(input).await.output
    }

    async fn assert_error(&self, input: &Value, expected: &str) {
        let err = self.run_err(input).await;
        assert!(err.message.contains(expected), "{input}: {}", err.message);
    }

    async fn run_ok(&self, input: &Value) -> ToolOutcome {
        self.run(input, &test_context()).await.unwrap()
    }

    async fn run_err(&self, input: &Value) -> AgentError {
        self.run(input, &test_context()).await.unwrap_err()
    }
}

impl<T: Tool + ?Sized> TestTool for T {}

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
