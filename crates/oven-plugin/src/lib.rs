//! Language-independent protocol between the application and a plugin runtime.
mod manifest;
use async_trait::async_trait;
pub use manifest::{HOOKS, Manifest, valid_name};
use serde_json::Value;
use std::sync::Arc;

/// Applies to each profile tool execution or plugin callback.
pub const MAX_HOST_REQUESTS: usize = 32;

pub type Result<T> = std::result::Result<T, String>;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Registration {
    pub exposure: String,
    pub keywords: Vec<String>,
    pub kind: String,
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub enum Request {
    Get(String),
    Set(String, Value),
    Delete(String),
    Emit(String, Value),
    Status(Option<String>),
    Tool(String, Value),
    Read(String, Value),
}

/// Only valid during the invocation. Dropping the invocation cancels outstanding work.
#[async_trait]
pub trait Host: Send + Sync {
    async fn request(&self, request: Request) -> Result<Value>;
}

#[async_trait]
pub trait Instance: Send + Sync + std::fmt::Debug {
    fn manifest(&self) -> &Manifest;
    fn registrations(&self) -> &[Registration];
    fn active(&self) -> bool;
    fn disable(&self);
    fn release_turn(&self);
    async fn invoke(&self, key: &str, ctx: Value, args: Value, host: &dyn Host) -> Result<Value>;
}

#[async_trait]
pub trait Runtime: Send + Sync {
    /// Stable namespace for approvals and stored data. The built-in runtime owns "js".
    fn id(&self) -> &'static str;
    /// Discovery may read source files, but must never execute plugin code.
    fn supports(&self, path: &std::path::Path) -> bool;
    fn snapshot(&self, path: &std::path::Path) -> Result<(Manifest, String)>;
    /// Execute only the approved snapshot, without reopening its source.
    async fn load(
        &self,
        source: String,
        notify: Box<dyn Fn(String) + Send>,
    ) -> Result<Arc<dyn Instance>>;
}
pub mod checklist;
