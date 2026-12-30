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
    #[serde(default)]
    pub subcommands: Vec<(String, String)>,
    #[serde(default)]
    pub command_only: bool,
    #[serde(default)]
    pub panel: Option<String>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub enum Kv {
    Get(String),
    Set(String, Value),
    Delete(String),
    Increment(String, i64),
    Keys,
    Clear,
}

/// The string form keeps existing status callbacks wire-compatible.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Status {
    Label(String),
    Progress {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        current: u32,
        total: u32,
    },
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub enum Request {
    Get(String),
    Set(String, Value),
    Delete(String),
    Increment(String, i64),
    Keys,
    Clear,
    GlobalKv(Kv),
    Emit(String, Value),
    Status(Option<Status>),
    Tool(String, Value),
    Read(String, Value),
}

// Preserve the existing workspace request variants for native plugin hosts.
impl From<Kv> for Request {
    fn from(op: Kv) -> Self {
        match op {
            Kv::Get(k) => Self::Get(k),
            Kv::Set(k, v) => Self::Set(k, v),
            Kv::Delete(k) => Self::Delete(k),
            Kv::Increment(k, delta) => Self::Increment(k, delta),
            Kv::Keys => Self::Keys,
            Kv::Clear => Self::Clear,
        }
    }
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
