//! Subagent supervision: one registry, one concurrency cap, one task each.
//!
//! A subagent runs its own turn in its own task, so it never enters the
//! runtime's phase: it is spawned, watched and cancelled through here. The
//! registry is the single place that knows what subagents exist and how they
//! are doing — published state mirrors it, `/agents` reads it, and
//! `task_output` reads it — so the three can never disagree.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Instant;

use async_trait::async_trait;
use oven_agent::{
    Agent, CancellationToken, FollowUp, NodeHandle, NodeOutcome, NodeReport, RoleSpec,
    RouterHandle, RunPolicy, SpawnRequest, SubagentSpawner, Tool, TurnContext,
};
use oven_host::{as_ms, now_ms};
use oven_llm::{ModelId, Usage};
use oven_proto::{
    AGENT_TARGET, AgentError, AgentEvent, AgentId, EventSink, NodeDialog, NodeExchange, NodeInfo,
    NodeStatus, ToolCallId, ToolEvent, TurnEvent, TurnId,
};
use tokio::sync::{Semaphore, mpsc, oneshot};

use crate::capabilities::report::{MAX_REPORT_BYTES, clamp, render_notice};
use crate::core::event::{BusSink, EventBus};
use crate::runtime::scheduler::Scheduler;

/// Finished subagents kept for `/agents` and `task_output` before the oldest
/// are dropped. Running ones are never pruned.
const MAX_FINISHED: usize = 8;
const MAX_EXCHANGES: usize = 8;

/// A role a subagent can run as: the tools it may use and what it is told.
pub(crate) struct Role {
    pub(crate) discovery: oven_agent::DiscoveryMode,
    pub(crate) group_scope: Option<Vec<String>>,
    pub(crate) workspace: Option<std::path::PathBuf>,
    pub(crate) spec: RoleSpec,
    tools: Vec<Arc<dyn Tool>>,
    system: String,
}

impl Role {
    pub(crate) fn new(spec: RoleSpec, tools: Vec<Arc<dyn Tool>>, system: String) -> Self {
        Self {
            discovery: Default::default(),
            group_scope: None,
            workspace: None,
            spec,
            tools,
            system,
        }
    }

    pub(crate) fn name(&self) -> &str {
        &self.spec.name
    }
}

pub(crate) struct SubagentParts {
    pub(crate) parent: AgentId,
    pub(crate) router: RouterHandle,
    pub(crate) roles: Vec<Role>,
    pub(crate) max_concurrent: usize,
    pub(crate) max_iters: usize,
    pub(crate) long_max_iters: usize,
    pub(crate) events: EventBus,
    pub(crate) wake: mpsc::Sender<()>,
    /// Where a finished subagent tells the turn that is waiting on it.
    pub(crate) inbox: Arc<Scheduler>,
}

pub(crate) struct Subagents {
    /// Its own weak handle, so a spawned task can own the supervisor without
    /// the spawner having to be handed one.
    me: Weak<Subagents>,
    registry: Mutex<Registry>,
    /// Permits bound how many subagents run at once; a spawn without one
    /// waits in `Pending` rather than being refused.
    slots: Semaphore,
    parent: AgentId,
    router: RouterHandle,
    roles: Vec<Role>,
    max_iters: usize,
    long_max_iters: usize,
    events: EventBus,
    wake: mpsc::Sender<()>,
    inbox: Arc<Scheduler>,
    /// Cancelled when the app shuts down, which stops every subagent.
    root: CancellationToken,
}

impl Subagents {
    pub(crate) fn new(parts: SubagentParts) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            me: me.clone(),
            registry: Mutex::new(Registry::default()),
            slots: Semaphore::new(parts.max_concurrent.max(1)),
            parent: parts.parent,
            router: parts.router,
            roles: parts.roles,
            max_iters: parts.max_iters,
            long_max_iters: parts.long_max_iters,
            events: parts.events,
            wake: parts.wake,
            inbox: parts.inbox,
            root: CancellationToken::new(),
        })
    }

    pub(crate) fn role_specs(&self) -> Vec<RoleSpec> {
        self.roles.iter().map(|role| role.spec.clone()).collect()
    }

    #[cfg(test)]
    pub(crate) fn mounted_role_tools(&self, name: &str) -> Vec<String> {
        self.roles
            .iter()
            .filter(|role| role.name() == name)
            .flat_map(|role| role.tools.iter().map(|tool| tool.name().to_owned()))
            .collect()
    }

    /// A snapshot of every subagent, in spawn order.
    pub(crate) fn snapshot(&self) -> Vec<NodeInfo> {
        self.lock()
            .entries
            .iter()
            .map(|entry| entry.info.clone())
            .collect()
    }

    pub(crate) fn sync_positions(&self, agent: &mut Agent) -> bool {
        let mut registry = self.lock();
        agent.retain_tasks(|call| {
            registry
                .entries
                .iter()
                .any(|e| e.info.dialog.spawn_call == Some(call))
        });
        let mut changed = false;
        for entry in &mut registry.entries {
            let dialog = &mut entry.info.dialog;
            let position = dialog.spawn_call.and_then(|id| agent.task_position(id));
            if dialog.spawn_position != position {
                Arc::make_mut(dialog).spawn_position = position;
                changed = true;
            }
        }
        if changed {
            registry.revision += 1;
        }
        changed
    }

    /// How many times the registry has changed. A reader that only wants to
    /// know whether it is out of date reads this instead of the list, so a
    /// signal that carries no change costs nothing to check.
    pub(crate) fn revision(&self) -> u64 {
        self.lock().revision
    }

    pub(crate) fn active(&self) -> usize {
        self.lock()
            .entries
            .iter()
            .filter(|entry| entry.info.status.is_active())
            .count()
    }

    /// Cancels one subagent, reporting whether there was one to cancel so a
    /// command can say so instead of silently doing nothing.
    pub(crate) fn cancel(&self, id: AgentId) -> bool {
        let mut registry = self.lock();
        let Some(entry) = registry
            .entries
            .iter_mut()
            .find(|e| e.info.id == id && e.info.status.is_active())
        else {
            return false;
        };
        entry.stop();
        true
    }

    // Use the registry lock for both parent changes and child admission. A
    // pending follow-up cannot slip through with a stale policy after a stop.
    pub(crate) fn set_parent(&self, next: &oven_agent::Selection) {
        let mut registry = self.lock();
        if registry.parent.as_ref().is_some_and(|old| {
            old.epoch() != next.epoch()
                && (old.permissions().restricted()
                    || next.permissions().restricted()
                    || old.ask() != next.ask())
        }) {
            for entry in &mut registry.entries {
                entry.stop();
            }
        }
        registry.parent = Some(next.clone());
    }

    pub(crate) fn cancel_all(&self) {
        for entry in &mut self.lock().entries {
            entry.stop();
        }
    }

    pub(crate) fn forget(&self, id: AgentId) -> bool {
        let removed = self.lock().remove(id);
        if removed {
            self.notify();
        }
        removed
    }

    /// Drops every subagent, stopping the running ones first. `/clear` starts
    /// a new session, and work delegated by the old one has no place in it.
    pub(crate) fn clear(&self) {
        {
            let mut registry = self.lock();
            for entry in &mut registry.entries {
                entry.stop();
            }
            registry.entries.clear();
            registry.revision += 1;
        }
        self.notify();
    }

    /// The app is going away: nothing may outlive it.
    pub(crate) fn shutdown(&self) {
        self.root.cancel();
        self.cancel_all();
    }

    /// Resolves an address the user typed: a name (`explore#2`) or the
    /// 1-based position in the listing.
    pub(crate) fn resolve(&self, key: &str) -> Result<AgentId, String> {
        let registry = self.lock();
        let index = registry.resolve(key)?;
        Ok(registry.entries[index].info.id)
    }

    #[cfg(test)]
    /// A supervisor with no roles, for tests that need one but spawn nothing.
    pub(crate) fn bare(parent: AgentId, router: RouterHandle) -> Arc<Self> {
        let (wake, _) = mpsc::channel(1);
        Self::new(SubagentParts {
            parent,
            router,
            roles: Vec::new(),
            max_concurrent: 1,
            max_iters: 1,
            long_max_iters: 1,
            events: EventBus::new(),
            wake,
            inbox: Arc::new(Scheduler::default()),
        })
    }

    fn update(&self, id: AgentId, f: impl FnOnce(&mut Entry)) {
        let mut registry = self.lock();
        if let Some(entry) = registry.entries.iter_mut().find(|e| e.info.id == id) {
            f(entry);
            registry.revision += 1;
            drop(registry);
            self.notify();
        }
    }

    // Publish the result and transfer ownership of the conversation under the
    // same lock. A follow-up racing completion either queues or takes the idle agent.
    fn settle(
        &self,
        id: AgentId,
        status: NodeStatus,
        report: String,
        usage: Usage,
        agent: Option<Box<Agent>>,
    ) -> Option<(Box<Agent>, ChildTurn)> {
        let mut registry = self.lock();
        let entry = registry.entries.iter_mut().find(|e| e.info.id == id)?;
        entry.info.status = status.clone();
        entry.info.usage = usage;
        entry.info.finished_at = Some(now_ms());
        if let Some(exchange) = Arc::make_mut(&mut entry.info.dialog).exchanges.last_mut() {
            exchange.status = status.clone();
            exchange.answer = clamp(&report, MAX_REPORT_BYTES).into();
        }
        if entry.info.background && !(status == NodeStatus::Cancelled && !entry.queue.is_empty()) {
            self.inbox.push_notice(
                render_notice(&entry.info, &report, now_ms()),
                status != NodeStatus::Cancelled,
            );
        }
        entry.report = Some(report);
        entry.idle = agent;
        let next = entry.queue.pop_front().map(|turn| entry.begin(turn));
        registry.revision += 1;
        registry.prune();
        drop(registry);
        self.notify();
        next
    }

    #[cfg(test)]
    fn finish(&self, id: AgentId, status: NodeStatus, report: String, usage: Usage) {
        self.settle(id, status, report, usage, None);
    }

    /// The model a subagent runs on, qualified and checked against the same
    /// router that will serve it: a bad `model` fails here, naming `list_models`,
    /// instead of deep inside the subagent's first request.
    fn resolve_model(&self, model: &ModelId) -> Result<ModelId, AgentError> {
        let router = self.router.load();
        let qualified = router.qualify(model);
        router.provider(&qualified).map_err(|_| {
            AgentError::from(format!(
                "unknown model '{}'; use list_models to see the available models",
                qualified
            ))
        })?;
        Ok(qualified)
    }

    fn notify(&self) {
        // The registry and inbox hold the data. One outstanding signal is
        // enough for the driver to inspect both, even during a long turn.
        let _ = self.wake.try_send(());
    }

    fn lock(&self) -> MutexGuard<'_, Registry> {
        self.registry.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn owner(&self) -> Result<Arc<Self>, AgentError> {
        self.me
            .upgrade()
            .ok_or_else(|| AgentError::from("subagents are shutting down"))
    }

    pub(crate) fn ask(
        &self,
        id: AgentId,
        prompt: String,
        interrupt: bool,
        cx: &TurnContext,
    ) -> Result<(), AgentError> {
        let request = FollowUp {
            prompt,
            interrupt,
            ..Default::default()
        };
        self.enqueue(Target::User(id), request, cx).map(drop)
    }

    fn enqueue(
        &self,
        target: Target<'_>,
        mut request: FollowUp,
        cx: &TurnContext,
    ) -> Result<NodeHandle, AgentError> {
        if request.prompt.trim().is_empty() {
            return Err(AgentError::from("empty subagent follow-up"));
        }
        let owner = self.owner()?;
        if let Some(model) = &request.model {
            request.model = Some(self.resolve_model(model)?);
        }
        let mut registry = self.lock();
        if self.root.is_cancelled() || cx.cancellation.is_cancelled() {
            return Err(AgentError::cancelled());
        }
        let index = match target {
            Target::Driver(name) => registry.resolve(name).map_err(AgentError::from)?,
            Target::User(id) => registry
                .entries
                .iter()
                .position(|e| e.info.id == id)
                .ok_or_else(|| AgentError::from("subagent no longer available"))?,
        };
        let parent = registry.parent.clone();
        let entry = &mut registry.entries[index];
        let read_only = self
            .roles
            .iter()
            .any(|role| role.name() == entry.info.role && role.spec.read_only);
        if parent.as_ref().is_some_and(|s| {
            s.ask()
                || ((s.planning()
                    || s.permissions().profile == oven_proto::PermissionProfile::ReadOnly)
                    && !read_only)
        }) {
            return Err("subagent role exceeds parent permissions".into());
        }
        if cx.planning() && !read_only {
            return Err(AgentError::from("role not allowed in plan mode"));
        }
        let id = entry.info.id;
        let (done, outcome) = oneshot::channel();
        let handle = NodeHandle::new(id, entry.info.name.clone(), outcome);
        if request.interrupt {
            entry.stop();
        }
        let turn = ChildTurn {
            id: handle.turn_id,
            parent,
            read_only,
            request,
            from_user: matches!(target, Target::User(_)),
            session_id: cx.session_id.clone(),
            call_id: cx.call_id,
            cancel: cx.cancellation.child_token(),
            done,
        };
        let start = if entry.info.status.is_active() {
            entry.queue.push_back(turn);
            Arc::make_mut(&mut entry.info.dialog).queued = entry.queue.len();
            None
        } else {
            Some(entry.begin(turn))
        };
        registry.revision += 1;
        drop(registry);
        if let Some((agent, turn)) = start {
            tokio::spawn(run_subagent(owner, agent, turn));
        }
        self.notify();
        Ok(handle)
    }
}

enum Target<'a> {
    Driver(&'a str),
    User(AgentId),
}

#[async_trait]
impl SubagentSpawner for Subagents {
    async fn spawn(&self, request: SpawnRequest) -> Result<NodeHandle, AgentError> {
        let role = self
            .roles
            .iter()
            .find(|role| role.name() == request.role)
            .ok_or_else(|| AgentError::from(format!("unknown role '{}'", request.role)))?;
        let owner = self.owner()?;
        let model = self.resolve_model(&request.model)?;
        let mut agent = Agent::with_router(self.router.clone(), role.tools.clone())
            .with_discovery(role.discovery)
            .with_group_scope(role.group_scope.clone())
            .with_workspace(role.workspace.clone())
            .with_system(role.system.clone())
            .with_model(model);
        agent.set_reasoning_effort(request.reasoning_effort);
        let id = agent.id();
        let mut registry = self.lock();
        if self.root.is_cancelled() || request.cancellation.is_cancelled() {
            return Err(AgentError::cancelled());
        }
        let parent = registry.parent.clone();
        if parent.as_ref().is_some_and(|s| {
            s.ask()
                || ((s.planning()
                    || s.permissions().profile == oven_proto::PermissionProfile::ReadOnly)
                    && !role.spec.read_only)
        }) {
            return Err("subagent role exceeds parent permissions".into());
        }
        let name = registry.next_name(&request.role);
        let (done, outcome) = oneshot::channel();
        let handle = NodeHandle::new(id, name.clone(), outcome);
        let turn = ChildTurn {
            id: handle.turn_id,
            parent,
            read_only: role.spec.read_only,
            request: FollowUp {
                prompt: request.prompt,
                background: request.background,
                long_running: request.long_running,
                ..Default::default()
            },
            from_user: false,
            session_id: request.session_id,
            call_id: request.call_id,
            cancel: request.cancellation.child_token(),
            done,
        };
        let mut entry = Entry {
            info: NodeInfo {
                dialog: Arc::new(NodeDialog {
                    spawn_call: request.call_id,
                    ..Default::default()
                }),
                id,
                name,
                role: request.role,
                label: request.label,
                background: request.background,
                parent: self.parent,
                status: NodeStatus::Pending,
                usage: Usage::default(),
                tool_calls: 0,
                steps: 0,
                started_at: now_ms(),
                finished_at: None,
            },
            turn_id: turn.id,
            cancel: turn.cancel.clone(),
            report: None,
            idle: Some(Box::new(agent)),
            queue: VecDeque::new(),
        };
        let (agent, turn) = entry.begin(turn);
        registry.entries.push(entry);
        drop(registry);
        self.notify();
        tokio::spawn(run_subagent(owner, agent, turn));
        Ok(handle)
    }

    fn interrupt(&self, name: &str) -> Result<String, AgentError> {
        let mut registry = self.lock();
        let index = registry.resolve(name).map_err(AgentError::from)?;
        let entry = &mut registry.entries[index];
        if !entry.info.status.is_active() {
            return Err(AgentError::from(format!(
                "{} is already {}",
                entry.info.name,
                entry.info.status.label()
            )));
        }
        entry.stop();
        Ok(entry.info.name.clone())
    }

    fn follow_up(
        &self,
        name: &str,
        request: FollowUp,
        cx: &TurnContext,
    ) -> Result<NodeHandle, AgentError> {
        self.enqueue(Target::Driver(name), request, cx)
    }

    fn detach(&self, id: AgentId) -> bool {
        let turn = self
            .lock()
            .entries
            .iter()
            .find(|e| e.info.id == id)
            .map(|e| e.turn_id);
        turn.is_some_and(|turn| self.detach_turn(id, turn))
    }

    fn detach_turn(&self, id: AgentId, turn: TurnId) -> bool {
        let mut registry = self.lock();
        let Some(entry) = registry
            .entries
            .iter_mut()
            .find(|e| e.info.id == id && e.info.status.is_active())
        else {
            return false;
        };
        if entry.turn_id == turn {
            entry.info.background = true;
        } else if let Some(next) = entry.queue.iter_mut().find(|t| t.id == turn) {
            next.request.background = true;
        } else {
            return false;
        }
        registry.revision += 1;
        drop(registry);
        self.notify();
        true
    }

    fn reports(&self, name: Option<&str>) -> Result<Vec<NodeReport>, AgentError> {
        let registry = self.lock();
        let report = |entry: &Entry| NodeReport {
            info: entry.info.clone(),
            report: entry.report.clone(),
        };
        match name {
            None => Ok(registry.entries.iter().map(report).collect()),
            Some(name) => {
                let index = registry.resolve(name).map_err(AgentError::from)?;
                Ok(vec![report(&registry.entries[index])])
            }
        }
    }
}

#[derive(Default)]
struct Registry {
    parent: Option<oven_agent::Selection>,
    counters: BTreeMap<String, u32>,
    entries: Vec<Entry>,
    /// Bumped on every change, including a status or counter update.
    revision: u64,
}

impl Registry {
    fn next_name(&mut self, role: &str) -> String {
        let counter = self.counters.entry(role.to_string()).or_default();
        *counter += 1;
        self.revision += 1;
        format!("{role}#{counter}")
    }

    /// The position of the subagent addressed by `key`: its name, or the
    /// 1-based position in the listing.
    fn resolve(&self, key: &str) -> Result<usize, String> {
        if let Some(index) = self.entries.iter().position(|e| e.info.name == key) {
            return Ok(index);
        }
        match key.parse::<usize>().ok().and_then(|i| i.checked_sub(1)) {
            Some(index) if index < self.entries.len() => Ok(index),
            _ => Err(format!("unknown subagent '{key}'; {}", self.listing())),
        }
    }

    fn listing(&self) -> String {
        match self.entries.is_empty() {
            true => "no subagents have run in this session".to_string(),
            false => format!(
                "known: {}",
                self.entries
                    .iter()
                    .map(|entry| entry.info.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }

    fn remove(&mut self, id: AgentId) -> bool {
        let before = self.entries.len();
        self.entries.retain_mut(|entry| {
            if entry.info.id == id {
                entry.stop();
                false
            } else {
                true
            }
        });
        let removed = self.entries.len() != before;
        self.revision += u64::from(removed);
        removed
    }

    /// Drops the oldest finished subagents, keeping recent ones for `/agents`.
    fn prune(&mut self) {
        let finished = self
            .entries
            .iter()
            .filter(|entry| !entry.info.status.is_active())
            .count();
        for _ in 0..finished.saturating_sub(MAX_FINISHED) {
            let Some(index) = self
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| !entry.info.status.is_active())
                .min_by_key(|(_, entry)| entry.info.finished_at)
                .map(|(index, _)| index)
            else {
                break;
            };
            self.entries.remove(index);
        }
    }
}

struct Entry {
    info: NodeInfo,
    cancel: CancellationToken,
    turn_id: TurnId,
    report: Option<String>,
    idle: Option<Box<Agent>>,
    queue: VecDeque<ChildTurn>,
}

struct ChildTurn {
    parent: Option<oven_agent::Selection>,
    read_only: bool,
    id: TurnId,
    request: FollowUp,
    from_user: bool,
    session_id: Option<String>,
    call_id: Option<ToolCallId>,
    cancel: CancellationToken,
    done: oneshot::Sender<NodeOutcome>,
}

impl Entry {
    fn stop(&mut self) {
        self.cancel.cancel();
        for turn in self.queue.drain(..) {
            let _ = turn.done.send(NodeOutcome {
                status: NodeStatus::Cancelled,
                report: String::new(),
                tool_calls: 0,
                steps: 0,
                usage: Usage::default(),
                duration_ms: 0,
            });
        }
        Arc::make_mut(&mut self.info.dialog).queued = 0;
    }

    fn begin(&mut self, mut turn: ChildTurn) -> (Box<Agent>, ChildTurn) {
        let mut agent = self
            .idle
            .take()
            .expect("only an idle agent can start a turn");
        if let Some(parent) = &turn.parent {
            let mut selection = agent.selection();
            selection.restrict_child(parent, turn.read_only);
            agent.set_selection(selection);
        }
        if let Some(model) = turn.request.model.take() {
            agent.set_model(model);
        }
        if let Some(effort) = turn.request.reasoning_effort {
            agent.set_reasoning_effort(Some(effort));
        }
        self.turn_id = turn.id;
        self.cancel = turn.cancel.clone();
        self.report = None;
        let info = &mut self.info;
        info.background = turn.request.background;
        info.status = NodeStatus::Pending;
        info.started_at = now_ms();
        info.finished_at = None;
        info.usage = Usage::default();
        info.tool_calls = 0;
        info.steps = 0;
        let dialog = Arc::make_mut(&mut info.dialog);
        dialog.queued = self.queue.len();
        dialog.model = agent.model().to_string();
        dialog.reasoning_effort = agent.selection().model().1;
        if dialog.exchanges.len() >= MAX_EXCHANGES {
            dialog.exchanges.remove(0);
        }
        dialog.exchanges.push(NodeExchange {
            prompt: clamp(&turn.request.prompt, MAX_REPORT_BYTES).into(),
            from_user: turn.from_user,
            answer: Arc::default(),
            status: NodeStatus::Pending,
        });
        (agent, turn)
    }
}

async fn run_subagent(owner: Arc<Subagents>, mut agent: Box<Agent>, mut turn: ChildTurn) {
    let id = agent.id();
    loop {
        let turn_id = turn.id;
        owner.events.emit_agent(
            id,
            turn_id,
            AgentEvent::Turn(TurnEvent::Context {
                session_id: turn.session_id,
                model: agent.model().to_string(),
                parent: turn.call_id.map(|call| (owner.parent, call)),
            }),
        );
        let prompt = turn.request.prompt;
        owner.events.emit_agent(
            id,
            turn_id,
            AgentEvent::Turn(TurnEvent::Prompt {
                text: prompt.clone(),
            }),
        );
        let budget = if turn.request.long_running {
            owner.long_max_iters
        } else {
            owner.max_iters
        };
        let ctx = TurnContext::new(turn_id, turn.cancel, agent.selection())
            .with_principal(oven_proto::Principal::Subagent)
            .with_policy(RunPolicy::default().with_max_iters(budget));
        let permit = tokio::select! {
            biased;
            () = ctx.cancellation.cancelled() => None,
            permit = owner.slots.acquire() => permit.ok(),
        };
        let mut sink = CountingSink::new(
            BusSink::new(owner.events.clone(), id, turn_id),
            Arc::clone(&owner),
            id,
        );
        let started = Instant::now();
        let (result, usage) = if let Some(_permit) = permit {
            owner.update(id, |entry| {
                entry.info.status = NodeStatus::Running { turn_id };
                if let Some(exchange) = Arc::make_mut(&mut entry.info.dialog).exchanges.last_mut() {
                    exchange.status = entry.info.status.clone();
                }
            });
            let result = agent.run(prompt, &ctx, &mut sink).await;
            (result, agent.last_turn_usage())
        } else {
            sink.emit(AgentEvent::Turn(TurnEvent::Started));
            sink.emit(AgentEvent::Turn(TurnEvent::Cancelled { duration_ms: 0 }));
            (Err(AgentError::cancelled()), Usage::default())
        };
        let duration_ms = as_ms(started.elapsed());
        let (status, report) = match result {
            Ok(output) => (NodeStatus::Completed, output.text()),
            Err(error) if error.is_cancelled() => (NodeStatus::Cancelled, String::new()),
            Err(error) => (
                NodeStatus::Failed {
                    error: error.message,
                },
                String::new(),
            ),
        };
        let (tool_calls, steps) = owner
            .lock()
            .entries
            .iter()
            .find(|entry| entry.info.id == id)
            .map_or((0, 0), |entry| (entry.info.tool_calls, entry.info.steps));
        tracing::info!(target: AGENT_TARGET, subagent = ?id, ?turn_id, status = status.label(), duration_ms, tool_calls, steps, "subagent finished");
        let next = owner.settle(id, status.clone(), report.clone(), usage, Some(agent));
        let _ = turn.done.send(NodeOutcome {
            status,
            report,
            tool_calls,
            steps,
            usage,
            duration_ms,
        });
        let Some(next) = next else { break };
        (agent, turn) = next;
    }
}

/// Counts what a subagent is doing as its events stream past, so the registry
/// stays the one place that knows.
struct CountingSink {
    inner: BusSink,
    owner: Arc<Subagents>,
    id: AgentId,
}

impl CountingSink {
    fn new(inner: BusSink, owner: Arc<Subagents>, id: AgentId) -> Self {
        Self { inner, owner, id }
    }
}

impl EventSink for CountingSink {
    fn emit(&mut self, event: AgentEvent) {
        self.count(&event);
        self.inner.emit(event);
    }

    fn emit_at(&mut self, elapsed_ms: u64, event: AgentEvent) {
        self.count(&event);
        self.inner.emit_at(elapsed_ms, event);
    }
}

impl CountingSink {
    /// Counts what the event says about the subagent's work.
    fn count(&mut self, event: &AgentEvent) {
        match event {
            // Started is also emitted for a refusal, which never ran. The
            // count is invocations: a success or a failure from the tool.
            AgentEvent::Tool(ToolEvent::Finished { result, .. }) if result.executed() => {
                self.owner.update(self.id, |entry| {
                    entry.info.tool_calls += 1;
                });
            }
            AgentEvent::Turn(TurnEvent::StepStarted { index, .. }) => {
                let index = *index as u32;
                self.owner.update(self.id, |entry| entry.info.steps = index);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oven_agent::{Agent, PendingInbox, PendingInput};
    use oven_llm::Router;
    use oven_proto::{ToolCallId, ToolResult, ToolView};

    fn bare() -> Arc<Subagents> {
        let agent = Agent::new(Router::new(), Vec::new());
        Subagents::bare(agent.id(), agent.router_handle())
    }

    #[test]
    fn the_revision_counts_only_what_it_mirrors() {
        let subagents = bare();
        assert_eq!(subagents.revision(), 0);

        assert!(!subagents.forget(AgentId::next()), "nothing to drop");
        assert!(!subagents.cancel(AgentId::next()), "nothing to stop");
        assert_eq!(
            subagents.revision(),
            0,
            "a lookup that found nothing changed nothing a reader would mirror"
        );

        subagents.clear();
        assert_eq!(
            subagents.revision(),
            1,
            "dropping every subagent is a change an empty registry still has"
        );
    }

    #[tokio::test]
    async fn unknown_roles_leave_no_pending_task() {
        let agents = bare();
        let result = agents
            .spawn(SpawnRequest {
                call_id: None,
                session_id: None,
                role: "missing".into(),
                label: "lookup".into(),
                prompt: "read".into(),
                background: false,
                long_running: false,
                model: ModelId::from("default"),
                reasoning_effort: None,
                cancellation: CancellationToken::new(),
            })
            .await;
        assert!(matches!(result, Err(e) if e.message.contains("unknown role 'missing'")));
        assert!(agents.snapshot().is_empty());
    }

    #[test]
    fn an_unavailable_model_points_at_list_models() {
        let subagents = bare();
        let err = subagents
            .resolve_model(&ModelId::from("nope/model"))
            .unwrap_err();
        assert!(err.message.contains("nope/model"), "{}", err.message);
        assert!(err.message.contains("list_models"), "{}", err.message);
    }

    /// A supervisor the test can read the notices of.
    fn noticed() -> (Arc<Subagents>, Arc<Scheduler>) {
        let agent = Agent::new(Router::new(), Vec::new());
        let inbox = Arc::new(Scheduler::default());
        let (wake, _) = mpsc::channel(1);
        let subagents = Subagents::new(SubagentParts {
            parent: agent.id(),
            router: agent.router_handle(),
            roles: Vec::new(),
            max_concurrent: 1,
            max_iters: 1,
            long_max_iters: 1,
            events: EventBus::new(),
            wake,
            inbox: Arc::clone(&inbox),
        });
        (subagents, inbox)
    }

    fn registered(subagents: &Subagents, background: bool) -> AgentId {
        let id = AgentId::next();
        subagents.lock().entries.push(Entry {
            info: NodeInfo {
                dialog: Default::default(),
                id,
                name: "explore#1".into(),
                role: "explore".into(),
                label: "read note.txt".into(),
                background,
                parent: AgentId::next(),
                status: NodeStatus::Pending,
                usage: Usage::default(),
                tool_calls: 3,
                steps: 2,
                started_at: 0,
                finished_at: Some(1_000),
            },
            cancel: CancellationToken::new(),
            turn_id: TurnId::next(),
            idle: None,
            queue: VecDeque::new(),
            report: None,
        });
        id
    }

    #[test]
    fn simultaneous_background_completions_leave_one_notice_each() {
        let (subagents, inbox) = noticed();
        let barrier = std::sync::Barrier::new(3);
        std::thread::scope(|scope| {
            for report in ["first report", "second report", "third report"] {
                let id = registered(&subagents, true);
                let barrier = &barrier;
                let registry = &subagents;
                scope.spawn(move || {
                    barrier.wait();
                    registry.finish(id, NodeStatus::Completed, report.into(), Usage::default());
                });
            }
        });
        assert!(inbox.wants_wake());
        let notices = inbox.take();
        assert_eq!(notices.len(), 3);
        for report in ["first report", "second report", "third report"] {
            assert!(
                notices.iter().any(
                    |item| matches!(item,PendingInput::Notice {text} if text.contains(report))
                )
            );
        }
        assert!(!inbox.wants_wake());
        assert!(inbox.take().is_empty());
    }

    #[test]
    fn a_finished_background_subagent_tells_the_turn_waiting_on_it() {
        let (subagents, inbox) = noticed();
        let id = registered(&subagents, true);

        subagents.finish(
            id,
            NodeStatus::Completed,
            "the file says hello".into(),
            Usage::default(),
        );

        let taken = inbox.take();
        assert!(
            matches!(taken.as_slice(), [PendingInput::Notice { text }]
                if text.contains("explore#1") && text.contains("done")),
            "{taken:?}"
        );
    }

    #[test]
    fn a_detached_subagent_reports_through_the_inbox_with_its_report() {
        const REPORT: &str = "the file says hello";
        let (subagents, inbox) = noticed();
        let id = registered(&subagents, false);

        assert!(subagents.detach(id));
        subagents.finish(id, NodeStatus::Completed, REPORT.into(), Usage::default());

        assert!(inbox.wants_wake(), "an idle driver is woken for it");
        let taken = inbox.take();
        assert!(
            matches!(taken.as_slice(), [PendingInput::Notice { text }]
                if text.starts_with("explore#1: done") && text.ends_with(REPORT)),
            "{taken:?}"
        );
    }

    #[test]
    fn a_finished_subagent_cannot_be_detached() {
        let (subagents, inbox) = noticed();
        let id = registered(&subagents, false);
        subagents.finish(
            id,
            NodeStatus::Completed,
            "the file says hello".into(),
            Usage::default(),
        );

        assert!(
            !subagents.detach(id),
            "its outcome is already on the way to the caller"
        );
        assert!(inbox.take().is_empty(), "so it is not told twice");
    }

    #[test]
    fn a_stopped_background_subagent_wakes_nobody() {
        let (subagents, inbox) = noticed();
        let id = registered(&subagents, true);
        subagents.finish(id, NodeStatus::Cancelled, String::new(), Usage::default());

        assert!(!inbox.wants_wake());
        assert_eq!(inbox.take().len(), 1, "the next turn still hears of it");
    }

    #[test]
    fn commands_resolve_by_name_and_position_and_cancel_only_the_target() {
        use crate::commands::{CommandOutcome, SlashRegistry};
        let (agents, _) = noticed();
        let commands = SlashRegistry::default();
        let run = |args| {
            commands
                .run_shared(&agents, "agents", args)
                .unwrap()
                .unwrap()
        };
        assert!(agents.resolve("1").unwrap_err().contains("no subagents"));
        let first = registered(&agents, false);
        let second = registered(&agents, true);
        agents.lock().entries[1].info.name = "explore#2".into();
        assert!(matches!(run("explore#2"), CommandOutcome::FocusSubagent { id } if id == second));
        for invalid in ["0", "3", "absent"] {
            assert!(
                agents
                    .resolve(invalid)
                    .unwrap_err()
                    .contains("explore#1, explore#2")
            );
        }
        assert!(matches!(run("stop 1"), CommandOutcome::Reply(s) if s == "stopping 1"));
        assert!(agents.lock().entries[0].cancel.is_cancelled());
        assert!(!agents.lock().entries[1].cancel.is_cancelled());
        agents.finish(
            first,
            NodeStatus::Completed,
            "done".into(),
            Usage::default(),
        );
        assert_eq!(
            agents.reports(Some("1")).unwrap()[0].report.as_deref(),
            Some("done")
        );
        assert!(matches!(run("stop all"), CommandOutcome::Reply(s) if s == "stopped 1 subagents"));
        assert!(agents.lock().entries[1].cancel.is_cancelled());
        assert!(matches!(run("forget 1"), CommandOutcome::Reply(s) if s == "dropped 1"));
        assert_eq!(agents.resolve("1").unwrap(), second);
    }

    #[test]
    fn pruning_finished_agents_preserves_older_active_work() {
        let (agents, _) = noticed();
        let active = registered(&agents, false);
        for _ in 0..=MAX_FINISHED {
            let id = registered(&agents, false);
            agents.finish(id, NodeStatus::Completed, String::new(), Usage::default());
        }
        assert_eq!(agents.resolve("1").unwrap(), active);
        assert_eq!(agents.snapshot().len(), MAX_FINISHED + 1);
    }

    #[test]
    fn a_finished_foreground_subagent_says_nothing_extra() {
        let (subagents, inbox) = noticed();
        let id = registered(&subagents, false);

        subagents.finish(
            id,
            NodeStatus::Completed,
            "the file says hello".into(),
            Usage::default(),
        );

        assert!(
            inbox.take().is_empty(),
            "the `task` call awaiting it reads the outcome itself"
        );
    }

    #[test]
    fn tool_calls_count_invocations_not_refusals() {
        let subagents = bare();
        let id = AgentId::next();
        subagents.lock().entries.push(Entry {
            info: NodeInfo {
                dialog: Default::default(),
                id,
                name: "explore#1".into(),
                role: "explore".into(),
                label: String::new(),
                background: false,
                parent: AgentId::next(),
                status: NodeStatus::Pending,
                usage: Usage::default(),
                tool_calls: 0,
                steps: 0,
                started_at: 0,
                finished_at: None,
            },
            cancel: CancellationToken::new(),
            turn_id: TurnId::next(),
            idle: None,
            queue: VecDeque::new(),
            report: None,
        });
        let mut sink = CountingSink::new(
            BusSink::new(EventBus::new(), id, TurnId::next()),
            Arc::clone(&subagents),
            id,
        );
        let started = |call_id| {
            AgentEvent::Tool(ToolEvent::Started {
                call_id,
                name: "write".into(),
                view: ToolView::named("write"),
            })
        };
        let finished = |call_id: ToolCallId, result: ToolResult| {
            let duration_ms = if result.executed() { 1 } else { 0 };
            AgentEvent::Tool(ToolEvent::Finished {
                call_id,
                name: "write".into(),
                result,
                detail: None,
                duration_ms,
            })
        };

        let refused = ToolCallId::next();
        sink.emit_at(oven_host::monotonic_ms(), started(refused));
        sink.emit(finished(
            refused,
            ToolResult::Rejected {
                reason: "unknown tool: write".into(),
            },
        ));
        sink.emit(finished(
            ToolCallId::next(),
            ToolResult::Rejected {
                reason: "tool 'file_write' is unavailable in Ask mode".into(),
            },
        ));
        sink.emit(finished(ToolCallId::next(), ToolResult::Cancelled));
        assert_eq!(subagents.snapshot()[0].tool_calls, 0);

        sink.emit(finished(
            ToolCallId::next(),
            ToolResult::Success {
                output: "ok".into(),
            },
        ));
        sink.emit(finished(
            ToolCallId::next(),
            ToolResult::Failed {
                error: "boom".into(),
                output: Some("boom".into()),
            },
        ));
        assert_eq!(subagents.snapshot()[0].tool_calls, 2);
    }
}
