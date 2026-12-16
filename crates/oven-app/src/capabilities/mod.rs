//! What an agent can reach: bundled tools, skills, subagents and MCP servers.

pub(crate) use lua::compat;
pub(crate) mod lua;
pub mod mcp;
mod notes;
pub(crate) mod report;
pub(crate) mod services;
pub mod skills;
pub mod subagent;
#[cfg(test)]
mod tests;
pub mod view;
