//! What an agent can reach: bundled tools, skills, subagents and MCP servers.

pub(crate) use js::compat;
pub(crate) mod js;
pub mod mcp;
mod notes;
pub(crate) mod ptc;
pub(crate) mod report;
pub(crate) mod services;
pub mod skills;
pub mod subagent;
#[cfg(test)]
mod tests;
pub mod view;
