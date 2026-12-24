//! Local, ordered session protocol. A connection is bound to one session
//! or a server operation. Requests are answered in order.
use crate::{
    AgentEvent, AgentEventEnvelope, AppEventKind, AppState, Command, CommandResult, TurnEvent,
    TurnId,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const VERSION: u32 = 2;

#[derive(Serialize, Deserialize)]
pub enum Open {
    /// Environment followed by a ready acknowledgement. Stays open until Desktop exits.
    Desktop,
    Stop,
    Schedules(crate::schedule::Operation),
    Directory,
    Session {
        root: PathBuf,
        id: Option<String>,
        amnesia: bool,
        #[serde(default)]
        paged: bool,
        #[serde(default)]
        desktop: bool,
    },
}

#[derive(Serialize, Deserialize)]
pub enum Action {
    Apply(Command),
    Rename {
        id: String,
        title: Option<String>,
    },
    DesktopBrowser(bool),
    BrowserReply(u64, crate::browser::BrowserResult),
    /// Read-only viewport hint, handled by the connection writer.
    HistoryPage(usize),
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
    /// Hidden composers use the settled history length to distinguish a
    /// rejected request from a failure after committed tool steps.
    #[serde(default)]
    pub message_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<TurnEnd>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TurnEnd {
    Completed(TurnId),
    Failed(TurnId),
    Cancelled(TurnId),
}

impl TurnEnd {
    pub fn from_event(event: &AgentEventEnvelope) -> Option<Self> {
        let AgentEvent::Turn(turn) = &event.event else {
            return None;
        };
        match turn {
            TurnEvent::Completed { .. } => Some(Self::Completed(event.turn_id)),
            TurnEvent::Failed { .. } => Some(Self::Failed(event.turn_id)),
            TurnEvent::Cancelled { .. } => Some(Self::Cancelled(event.turn_id)),
            _ => None,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub enum Update {
    Directory(Vec<Summary>),
    NeedEnvironment,
    Ready {
        /// A missing field disables browser actions for this connection.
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
    /// Replace only rows entering or leaving the reading window.
    HistoryPage {
        indices: Vec<usize>,
        history: std::sync::Arc<[crate::HistoryEntry]>,
        deferred: std::sync::Arc<[usize]>,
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
