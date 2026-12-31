//! `[mcps.<id>]` config shape: which MCP servers the user declared. The
//! registry that keeps them alive lives in the capabilities layer.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct McpServerConfig {
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// Streamable HTTP endpoint. When set, `command`/`args`/`env` are ignored.
    pub url: Option<String>,
    /// Extra headers for HTTP servers (e.g. `Authorization`).
    pub headers: BTreeMap<String, String>,
}

impl McpServerConfig {
    /// A nonblank endpoint selects HTTP. Otherwise use the spawned process.
    pub(crate) fn http_url(&self) -> Option<&str> {
        self.url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
    }

    /// Overlay `incoming` on this one: the incoming fields win, the ones it
    /// leaves unset keep what was stored. A server that changes transport
    /// replaces the other transport's disjoint fields, which a field-wise merge
    /// cannot express.
    pub fn merge_fields(&mut self, incoming: &McpServerConfig) {
        if incoming.http_url().is_some() != self.http_url().is_some() {
            *self = incoming.clone();
            return;
        }
        if !incoming.command.is_empty() {
            self.command.clone_from(&incoming.command);
        }
        if !incoming.args.is_empty() {
            self.args.clone_from(&incoming.args);
        }
        if incoming.url.is_some() {
            self.url.clone_from(&incoming.url);
        }
        for (key, value) in &incoming.env {
            self.env.insert(key.clone(), value.clone());
        }
        for (key, value) in &incoming.headers {
            self.headers.insert(key.clone(), value.clone());
        }
    }
}
