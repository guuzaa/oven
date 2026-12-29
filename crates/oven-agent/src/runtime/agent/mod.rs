//! The conversation driver.
//!
//! An `Agent` holds its tools, its history and the mode and model its next
//! step runs with. What one step does sits beside it: `request` builds the
//! provider request and streams the reply back, `loop` runs the step and the
//! tools it asked for, and `notify` times the thinking window and logs every
//! call.

use std::sync::Arc;

use oven_llm::{Client, Message, ModelId, ReasoningEffort, Router, RouterHandle};

use crate::core::history::History;
use crate::core::selection::Selection;
use crate::core::tool::Tool;
use oven_plugin::checklist::{Checklist, Decision, Phase, Policy};
use oven_proto::AgentEvent;
use oven_proto::AgentId;
use oven_proto::AgentMode;
use oven_proto::EventSink;
use oven_proto::Record;
use oven_proto::TodoList;

mod discovery;
pub use discovery::DiscoveryMode;
mod notify;
mod request;
mod step;

pub use step::{REPLY_CUT_OFF, REPLY_EMPTY};

/// A handle onto `router`, for callers that need the conversation driver and
/// the agents it spawns to share one router from the start.
pub fn router_handle(router: Router) -> RouterHandle {
    RouterHandle::new(router)
}

/// The conversation driver. Holds tools and dispatches tool calls returned by
/// the provider until the provider replies without tool calls.
pub struct Agent {
    group_scope: Option<Vec<String>>,
    discovery_mode: DiscoveryMode,
    discovery: discovery::Discovery,
    workspace: Option<std::path::PathBuf>,
    id: AgentId,
    router: RouterHandle,
    pub(crate) tools: Vec<Arc<dyn Tool>>,
    pub(crate) history: History,
    selection: Selection,
    system: Option<String>,
    builtin_count: usize,
    frontend_tool: Option<Arc<dyn Tool>>,
    todos: TodoList,
    todo_written_this_turn: bool,
    /// Plan-mode tool rounds since the last checklist write or reminder.
    todo_misses: u8,
    checklist: Option<Arc<dyn Policy>>,
    /// The checklist changed and the next request should show it once.
    pub(crate) todo_notice: bool,
}

impl Agent {
    pub fn new(router: Router, tools: Vec<Arc<dyn Tool>>) -> Self {
        Self::with_router(router_handle(router), tools)
    }

    /// Build an agent on a router it shares with whoever handed the handle
    /// over. A subagent joins the conversation driver's router rather than
    /// snapshotting it, so a `/setup` or `/model` switch reaches both.
    pub fn with_router(router: RouterHandle, tools: Vec<Arc<dyn Tool>>) -> Self {
        Self {
            group_scope: None,
            discovery_mode: Default::default(),
            discovery: Default::default(),
            workspace: None,
            id: AgentId::next(),
            router,
            builtin_count: tools.len(),
            frontend_tool: None,
            tools,
            history: History::new(),
            selection: Selection::new(AgentMode::Agent, ModelId::new("default"), None),
            system: None,
            todos: TodoList::default(),
            todo_written_this_turn: false,
            todo_misses: 0,
            checklist: None,
            todo_notice: false,
        }
    }

    /// Install the current extension snapshot between turns.
    pub fn set_extension_tools(&mut self, tools: Vec<Arc<dyn Tool>>) {
        self.discovery.active = None;
        self.tools.truncate(self.builtin_count);
        self.tools.extend(tools);
    }

    pub fn builtin_names(&self) -> impl Iterator<Item = &str> {
        self.tools[..self.builtin_count].iter().map(|t| t.name())
    }

    pub fn with_id(mut self, id: AgentId) -> Self {
        self.id = id;
        self
    }

    pub fn id(&self) -> AgentId {
        self.id
    }

    pub fn with_model(mut self, model: impl Into<ModelId>) -> Self {
        self.selection.set_model(model.into());
        self
    }

    pub fn model(&self) -> ModelId {
        self.selection.model().0
    }

    /// Preserve a child role's allowlist across remote list changes.
    pub fn with_group_scope(mut self, names: Option<Vec<String>>) -> Self {
        self.group_scope = names;
        self
    }

    /// Frontend tools belong to a controller connection, never to the shared
    /// builtin registry. An installed extension retains its name on handoff.
    pub fn with_frontend_tool(mut self, tool: Arc<dyn Tool>) -> Self {
        self.frontend_tool = Some(tool);
        self
    }

    fn refresh_frontend(&mut self) {
        let Some(tool) = &self.frontend_tool else {
            return;
        };
        let current = self.tools.iter().position(|t| t.name() == tool.name());
        match (tool.available(), current) {
            (true, None) => self.tools.push(tool.clone()),
            (false, Some(i)) if Arc::ptr_eq(&self.tools[i], tool) => {
                self.tools.remove(i);
            }
            _ => return,
        }
        self.discovery.reset();
    }

    fn refresh_groups(&mut self) {
        let mut updates = std::collections::BTreeMap::new();
        for t in &self.tools[..self.builtin_count] {
            if !t.available()
                && !updates.contains_key(&t.group())
                && let Some(next) = t.group_update()
            {
                updates.insert(t.group(), next);
            }
        }
        for (group, next) in updates {
            let mut names = std::collections::HashSet::new();
            if next.iter().any(|t| {
                t.group() != group
                    || matches!(t.name(), "tool_search" | "tool_invoke")
                    || !names.insert(t.name())
                    || self
                        .tools
                        .iter()
                        .any(|old| old.name() == t.name() && old.group() != group)
            }) {
                tracing::warn!(%group, "rejected conflicting tool listing");
                continue;
            }
            // Keep an unavailable source if the server temporarily lists no permitted tools.
            let next: Vec<_> = next
                .into_iter()
                .filter(|t| {
                    self.group_scope
                        .as_ref()
                        .is_none_or(|names| names.iter().any(|n| n == t.name()))
                })
                .collect();
            if next.is_empty() {
                continue;
            }
            self.discovery.active = None;
            let extensions = self.tools.split_off(self.builtin_count);
            self.tools.retain(|t| t.group() != group);
            self.tools.extend(next);
            self.builtin_count = self.tools.len();
            self.tools.extend(extensions);
        }
    }

    pub fn with_discovery(mut self, mode: DiscoveryMode) -> Self {
        self.discovery_mode = mode;
        self.reset_discovery();
        self
    }

    pub fn with_workspace(mut self, root: Option<std::path::PathBuf>) -> Self {
        self.workspace = root;
        self
    }

    pub(crate) fn reset_discovery(&mut self) {
        self.discovery.reset();
    }

    pub fn with_system(mut self, content: impl Into<String>) -> Self {
        self.system = Some(content.into());
        self
    }

    pub fn reasoning_effort(&self) -> Option<ReasoningEffort> {
        self.selection.model().1
    }

    pub fn set_selection(&mut self, selection: Selection) {
        self.selection = selection;
    }

    /// An independent snapshot of the selection for the next step.
    pub fn selection(&self) -> Selection {
        self.selection.clone()
    }

    /// The current client snapshot. Cheap to clone and safe to hold across
    /// `.await`. Replacing the handle does not change a snapshot already loaded.
    pub fn router(&self) -> Arc<Client> {
        self.router.load()
    }

    /// A handle to the shared router, independent of `&Agent`/`&mut Agent`.
    /// Lets a caller validate or read the router while a turn holds the
    /// agent's exclusive `&mut` borrow.
    pub fn router_handle(&self) -> RouterHandle {
        self.router.clone()
    }

    /// Swaps in a freshly built router (e.g. `/setup` registering a new
    /// provider). Replacing the snapshot rather than mutating it in place is
    /// what makes this safe while another agent shares the same handle: a
    /// reader that captured the old router finishes its request on it, and
    /// the next reader gets the new one.
    pub fn replace_router(&mut self, router: Router) {
        self.router.replace(router);
    }

    pub fn set_model(&mut self, model: impl Into<ModelId>) {
        self.selection.set_model(model.into());
    }

    pub fn set_reasoning_effort(&mut self, effort: Option<ReasoningEffort>) {
        self.selection.set_reasoning_effort(effort);
    }

    pub fn set_mode(&mut self, mode: AgentMode) {
        self.selection.set_mode(mode);
    }

    pub fn mode(&self) -> AgentMode {
        self.selection.mode()
    }

    pub fn with_checklist(mut self, policy: impl Policy + 'static) -> Self {
        self.checklist = Some(Arc::new(policy));
        self
    }

    fn checklist_decision(&self, phase: Phase, changed: bool) -> Decision<'_> {
        let Some(policy) = &self.checklist else {
            return Decision::default();
        };
        if self.todos.is_empty() && self.todo_misses == 0 {
            return Decision::default();
        }
        let mode = self.mode();
        policy.evaluate(Checklist {
            phase,
            mode: if self.selection.planning() {
                "plan"
            } else {
                mode.label()
            },
            misses: self.todo_misses,
            nonempty: !self.todos.is_empty(),
            finished: self.todos.is_finished(),
            changed,
        })
    }

    pub fn set_todos(&mut self, todos: TodoList) {
        self.todos = todos;
        self.todo_notice = !self.todos.is_empty();
    }

    pub fn todos(&self) -> &TodoList {
        &self.todos
    }

    pub fn todo_written_this_turn(&self) -> bool {
        self.todo_written_this_turn
    }

    fn dismiss_finished_todos(&mut self, sink: &mut impl EventSink) {
        if !self.checklist_decision(Phase::Begin, false).dismiss {
            return;
        }
        self.todos = TodoList::default();
        self.todo_written_this_turn = true;
        self.todo_notice = false;
        sink.emit(AgentEvent::TodosChanged {
            todos: TodoList::default(),
        });
    }

    /// Set the reasoning effort for provider calls.
    pub fn with_reasoning_effort(mut self, effort: ReasoningEffort) -> Self {
        self.selection.set_reasoning_effort(Some(effort));
        self
    }

    pub fn history(&self) -> impl ExactSizeIterator<Item = &Message> + '_ {
        self.history.messages()
    }

    /// The conversation as shared handles: a snapshot costs one refcount bump
    /// per message instead of copying every message the app layer renders.
    pub fn shared_history(&self) -> Vec<Arc<Message>> {
        self.history.shared_messages().cloned().collect()
    }

    pub fn archive(&self) -> Option<&oven_proto::ContextArchive> {
        self.history.session_meta()?.archive.as_ref()
    }

    pub fn turn_changes(&self) -> oven_proto::ChangeIndex {
        self.history.turn_changes()
    }

    pub fn task_position(&self, call: oven_proto::ToolCallId) -> Option<(usize, usize)> {
        self.history.task_position(call)
    }

    pub fn retain_tasks(&mut self, keep: impl FnMut(oven_proto::ToolCallId) -> bool) {
        self.history.retain_tasks(keep);
    }

    pub fn record_changes(&mut self, changes: oven_proto::TurnChanges) {
        self.history.record_changes(Arc::new(changes));
    }

    pub fn history_snapshot(&self) -> Arc<[oven_proto::HistoryEntry]> {
        self.history.snapshot()
    }

    pub fn history_timed(
        &self,
    ) -> impl ExactSizeIterator<Item = (&Message, u64, Option<u64>)> + '_ {
        self.history.iter_timed()
    }

    pub fn history_revision(&self) -> u64 {
        self.history.revision()
    }

    /// Install a tentative conversation while retaining the old messages for rollback.
    pub fn replace_history(&mut self, history: History) -> History {
        self.reset_discovery();
        self.todo_misses = 0;
        self.todo_notice = false;
        self.history.replace(history)
    }

    pub fn clear_history(&mut self) {
        self.reset_discovery();
        self.history.clear();
        self.todo_misses = 0;
        self.todo_notice = false;
    }

    pub(crate) fn acknowledge_request_notes(&mut self) {
        self.todo_notice = false;
        self.todo_misses = self.checklist_decision(Phase::Accepted, false).misses;
    }

    /// Replace the entire history with records loaded from a persisted
    /// session (messages plus a `TokenUsage` record after each turn's final
    /// assistant message). The cumulative total is rebuilt from the restored
    /// usage.
    pub fn restore_history(&mut self, records: Vec<Record>) {
        self.reset_discovery();
        self.history.set_messages_with_records(records);
    }

    /// Append a message to the history. Used by the App layer to preload a
    /// persisted session.
    pub fn push_history(&mut self, message: Message) {
        self.history.push(message);
    }

    /// Record the session's workspace root if it is not already known (a
    /// resumed session keeps its original root and creation time). Persisted
    /// as the first record of the session file.
    pub fn ensure_session_meta(&mut self, root: String) {
        self.history.ensure_session_meta(root);
    }

    /// The history as persistence-ready records: messages plus a `TokenUsage`
    /// record after each turn's final assistant message. The App layer
    /// persists these as JSONL lines.
    pub fn history_records(&self) -> Vec<Record> {
        self.history.records()
    }

    /// [`history_records`](Self::history_records) for the messages from index
    /// `start` onward. The App layer appends only these after each turn, so
    /// persisting never rescales with the whole conversation.
    pub fn history_records_from(&self, start: usize) -> Vec<Record> {
        self.history.records_from(start)
    }

    /// Remove the last user turn from the conversation history, returning
    /// the removed user message, or `None` when there is nothing to rewind.
    /// The removed turn's cumulative token usage is rolled back out of the
    /// running total.
    pub fn rewind_last_turn(&mut self) -> Option<Message> {
        self.reset_discovery();
        let removed = self.history.rewind_last_turn();
        if removed.is_some() {
            self.todo_misses = 0;
            self.todo_notice = false;
        }
        removed
    }
}

#[cfg(test)]
mod stub_tools;

#[cfg(test)]
#[path = "agent_test.rs"]
mod tests;

#[cfg(test)]
impl Agent {
    fn legacy_fixture(&mut self) {
        self.selection
            .set_permissions(oven_proto::PermissionSettings {
                profile: oven_proto::PermissionProfile::Legacy,
                ..Default::default()
            });
    }
}
