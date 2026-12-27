//! SQLite persistence. State survives cache rebuilds. Each blocking job owns its connection.
pub mod chat;
mod database;
pub mod desktop;
pub mod drafts;
pub mod index;
pub mod memory;
pub mod plugin;
pub mod sessions;

pub use database::{Error, Result, blocking, import, legacy, state, state_path, store_root};
pub use rusqlite::{OptionalExtension, Transaction};
