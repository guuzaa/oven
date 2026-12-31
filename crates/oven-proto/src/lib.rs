//! The protocol layer: the vocabulary a frontend and the app runtime share.
//!
//! Everything a frontend can observe or request is named here — the events
//! that report what happened, the state that says what the system is now,
//! and the commands that ask for something to be done. It uses `oven-llm` for
//! messages and tokens, `oven-errors` for reports and serde and rkyv
//! for the wire format. No runtime, no filesystem, no clock.
//!
//! That is the point. A frontend that speaks this crate — a terminal, a web
//! page, a remote client — can be written without the agent runtime in its
//! dependency tree, and the app runtime can be written without knowing how
//! any of them render what it reports.

mod app_event;
mod changes;
pub use changes::{ChangeIndex, ChangeKind, ChangedFile, Incomplete, TurnChanges};
mod command;
mod error;
mod event;
mod id;
mod input;
mod interaction;
mod mode;
mod permission;
mod record;
mod sink;
mod state;
mod subagent;
mod todo;
mod view;

pub use app_event::{
    AppEvent, AppEventKind, AppId, COMPACTION_CANCELLED, CompactionEvent, ShellEvent, SubagentEvent,
};
pub use command::{Command, CommandResult};
pub use error::{AgentError, MAX_ITERS_EXCEEDED};
pub use event::{
    AGENT_TARGET, AgentEvent, AgentEventEnvelope, CallOutcome, DecisionSource, StepStop,
    StreamEvent, ToolEvent, ToolOutputStream, ToolResult, TurnEvent,
};
pub use id::{AgentId, InputId, ToolCallId, TurnId, UserRequestId};
pub use input::{Delivery, Input, QueuedInput, QueuedInputView, read_attachment};
pub use interaction::{
    AnswerResponse, ApprovalDecision, LoopLimitDecision, Question, QuestionOption, UserResponse,
};
pub use mode::{APPLY_EDITS, AgentMode, PTC_TOOL, ToolAccess};
pub use oven_errors::{Code, Report};
pub use permission::*;
pub use record::{
    ContextArchive, Record, SESSION_FORMAT_VERSION, SESSION_FORMAT_WITHOUT_VERSION, SessionMeta,
};
pub use sink::{EventSink, NullSink, VecEventSink};
pub use state::{
    AppLevels, AppPhase, AppState, HistoryChangeReason, HistoryEntry, ModelChoice, ModelSettings,
    PluginInfo, PluginProgress, PluginReview, ProviderSettings, ProviderView, PtcIsolation,
    SessionState, WatchEvent, WatchInfo, workflow_label,
};
pub use subagent::{NodeDialog, NodeExchange, NodeInfo, NodeStatus, progress};
pub use todo::{TodoItem, TodoList, TodoStatus};
pub use view::ToolView;

pub mod browser;
pub mod codec;
pub mod local;
pub mod schedule;

#[cfg(test)]
#[track_caller]
fn assert_wire_round_trip<T>(value: &T) -> String
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let json = serde_json::to_string(value).unwrap();
    let decoded = serde_json::from_str::<T>(&json).unwrap();
    assert_eq!(&decoded, value, "the wire form must round-trip");
    json
}
