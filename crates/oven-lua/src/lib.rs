//! One isolated Lua state per plugin instance. Only owned data crosses the queue.
pub use oven_plugin::{Manifest, Registration, Result};
pub mod bundled;
mod execute;
pub use execute::execute;
mod host;
mod package;
mod vm;
mod worker;

pub use worker::{CallPath, LuaRuntime, PluginHandle};
pub mod commands;
pub mod profile;

#[cfg(test)]
mod contracts;
