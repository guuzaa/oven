//! One isolated Lua state per plugin instance. Only owned data crosses the queue.
pub use oven_plugin::{Manifest, Registration, Result};
mod host;
mod package;
mod vm;
mod worker;

pub use worker::{CallPath, LuaRuntime, PluginHandle};
