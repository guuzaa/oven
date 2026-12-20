//! Local, ordered session protocol. A connection is bound to one session
//! or the lightweight directory stream. Requests are answered in order.
use crate::{AppEventKind, AppState, Command, CommandResult};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
pub enum Open {
    Directory,
    Session {
        root: PathBuf,
        id: Option<String>,
        amnesia: bool,
    },
}

#[derive(Serialize, Deserialize)]
pub enum Action {
    Apply(Command),
    Rename { id: String, title: Option<String> },
    DesktopBrowser(bool),
    BrowserReply(u64, crate::browser::BrowserResult),
    Detach,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub root: PathBuf,
    pub id: String,
    pub title: Option<String>,
    /// A fresh runtime has an ID before it has anything to list on disk.
    pub persisted: bool,
    pub active: bool,
    pub waiting: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub enum Update {
    Directory(Vec<Summary>),
    NeedEnvironment,
    Ready {
        /// Older v1 servers omit this field and cannot decode browser actions.
        #[serde(default)]
        supports_browser: bool,
        live: Vec<AppEventKind>,
        state: Box<AppState>,
        notice: Option<String>,
        slash: Vec<(String, String)>,
        seq: u64,
    },
    State {
        state: Box<AppState>,
        same_history: bool,
    },
    Event {
        seq: u64,
        event: AppEventKind,
    },
    Echo(crate::QueuedInput),
    Reply(Result<CommandResult, String>),
    Error(String),
    Browser(u64, crate::browser::BrowserAction),
    CancelBrowser(u64),
    Closed,
}
