//! Subagent supervision: one registry, one concurrency cap, one task each.
//!
//! A subagent runs its own turn in its own task, so it never enters the
//! runtime's phase: it is spawned, watched and cancelled through here. The
//! registry is the single place that knows what subagents exist and how they
//! are doing — published state mirrors it, `/agents` reads it, and
//! `task_output` reads it — so the three can never disagree.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Instant;

use async_trait::async_trait;
use oven_agent::{
    Agent, CancellationToken, NodeHandle, NodeOutcome, NodeReport, RoleSpec, RouterHandle,
    RunPolicy, SpawnRequest, SubagentSpawner, Tool, TurnContext,
};
use oven_host::{as_ms, now_ms};
use oven_llm::{ModelId, Usage};
use oven_proto::{
    AGENT_TARGET, AgentError, AgentEvent, AgentId, EventSink, NodeInfo, NodeStatus, ToolEvent,
    TurnEvent, TurnId,
};
use tokio::sync::{Semaphore, mpsc, oneshot};

use crate::capabilities::report::render_notice;
use crate::core::event::{BusSink, EventBus};
use crate::runtime::scheduler::Scheduler;
use tokio::task::JoinHandle;

/// Finished subagents kept for `/agents` and `task_output` before the oldest
/// are dropped. Running ones are never pruned.
const MAX_FINISHED: usize = 8;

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
            events: parts.events,
            wake: parts.wake,
            inbox: parts.inbox,
            root: CancellationToken::new(),
        })
    }

    pub(crate) fn role_specs(&self) -> Vec<RoleSpec> {
        self.roles.iter().map(|role| role.spec.clone()).collect()
    }

    /// A snapshot of every subagent, in spawn order.
    pub(crate) fn snapshot(&self) -> Vec<NodeInfo> {
        self.lock()
            .entries
            .iter()
            .map(|entry| entry.info.clone())
            .collect()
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
        let cancel = self
            .lock()
            .entries
            .iter()
            .find(|entry| entry.info.id == id)
            .map(|entry| entry.cancel.clone());
        match cancel {
            Some(cancel) => {
                cancel.cancel();
                true
            }
            None => false,
        }
    }

    pub(crate) fn cancel_all(&self) {
        for token in self.cancel_tokens() {
            token.cancel();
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
            for entry in &registry.entries {
                entry.cancel.cancel();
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
            events: EventBus::new(),
            wake,
            inbox: Arc::new(Scheduler::default()),
        })
    }

    fn cancel_tokens(&self) -> Vec<CancellationToken> {
        self.lock()
            .entries
            .iter()
            .map(|entry| entry.cancel.clone())
            .collect()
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

    /// Records the terminal state and prunes the oldest finished subagents.
    fn finish(&self, id: AgentId, status: NodeStatus, report: String, usage: Usage) {
        let cancelled = status == NodeStatus::Cancelled;
        let notice = {
            let mut registry = self.lock();
            let Some(entry) = registry.entries.iter_mut().find(|e| e.info.id == id) else {
                return;
            };
            entry.info.status = status;
            entry.info.usage = usage;
            entry.info.finished_at = Some(now_ms());
            // A foreground subagent is being awaited by the `task` call that
            // spawned it, whose result says all of this already. The notice is
            // rendered once the lock is released: the state mirror reads the
            // registry too.
            let notice = entry
                .info
                .background
                .then(|| (entry.info.clone(), report.clone()));
            entry.report = Some(report);
            registry.revision += 1;
            registry.prune();
            notice
        };
        if let Some((info, report)) = notice {
            // A subagent that was stopped, by the user or with the turn
            // that spawned it, has nothing the agent should get up for.
            self.inbox
                .push_notice(render_notice(&info, &report, now_ms()), !cancelled);
        }
        self.notify();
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

    /// A token for one subagent: cancelled when it is stopped by name, when
    /// the turn that spawned it is cancelled, or when the app shuts down.
    fn scoped_token(&self, parent: &CancellationToken) -> (CancellationToken, JoinHandle<()>) {
        let token = CancellationToken::new();
        let linked = token.clone();
        let root = self.root.clone();
        let parent = parent.clone();
        let link = tokio::spawn(async move {
            tokio::select! {
                biased;
                () = root.cancelled() => {}
                () = parent.cancelled() => {}
            }
            linked.cancel();
        });
        (token, link)
    }
}

#[async_trait]
impl SubagentSpawner for Subagents {
    async fn spawn(&self, request: SpawnRequest) -> Result<NodeHandle, AgentError> {
        let role = self
            .roles
            .iter()
            .find(|role| role.name() == request.role)
            .ok_or_else(|| AgentError::from(format!("unknown role '{}'", request.role)))?;
        // Nothing is registered or started until the task that will own the
        // subagent exists, so a spawn during shutdown leaves no orphan behind.
        let owner = self
            .me
            .upgrade()
            .ok_or_else(|| AgentError::from("subagents are shutting down"))?;
        let (cancel, link) = self.scoped_token(&request.cancellation);
        let model = self.resolve_model(&request.model)?;
        let id = AgentId::next();
        let turn_id = TurnId::next();
        let name = {
            let mut registry = self.lock();
            let name = registry.next_name(&request.role);
            registry.entries.push(Entry {
                info: NodeInfo {
                    id,
                    name: name.clone(),
                    role: request.role.clone(),
                    label: request.label.clone(),
                    background: request.background,
                    parent: self.parent,
                    status: NodeStatus::Pending,
                    usage: Usage::default(),
                    tool_calls: 0,
                    steps: 0,
                    started_at: now_ms(),
                    finished_at: None,
                },
                cancel: cancel.clone(),
                report: None,
            });
            name
        };
        self.notify();
        self.events.emit_agent(
            id,
            turn_id,
            AgentEvent::Turn(TurnEvent::Context {
                session_id: request.session_id.clone(),
                model: model.to_string(),
                parent: request.call_id.map(|call| (self.parent, call)),
            }),
        );
        // The task is the subagent's first user message, and the only one the
        // frontend cannot read from the agent: the loop is handed the prompt,
        // it never reports it. Raising it here puts it ahead of everything
        // the subagent says, so its transcript opens with the question.
        self.events.emit_agent(
            id,
            turn_id,
            AgentEvent::Turn(TurnEvent::Prompt {
                text: request.prompt.clone(),
            }),
        );

        let mut agent = Agent::with_router(self.router.clone(), role.tools.clone())
            .with_id(id)
            .with_discovery(role.discovery)
            .with_group_scope(role.group_scope.clone())
            .with_workspace(role.workspace.clone())
            .with_system(role.system.clone())
            .with_model(model);
        agent.set_reasoning_effort(request.reasoning_effort);
        let ctx = TurnContext::new(turn_id, cancel, agent.selection())
            .with_policy(RunPolicy::default().with_max_iters(self.max_iters));

        let (done, outcome) = oneshot::channel();
        tokio::spawn(run_subagent(
            owner,
            Child {
                id,
                name: name.clone(),
                agent,
                ctx,
                prompt: request.prompt,
                link,
            },
            done,
        ));
        Ok(NodeHandle::new(id, name, outcome))
    }

    fn detach(&self, id: AgentId) -> bool {
        // `finish` reads `background` under the same lock, so a subagent
        // either reports to its caller or through the inbox, never both.
        let detached = {
            let mut registry = self.lock();
            let entry = registry
                .entries
                .iter_mut()
                .find(|entry| entry.info.id == id && entry.info.status.is_active());
            let name = entry.map(|entry| {
                entry.info.background = true;
                entry.info.name.clone()
            });
            registry.revision += u64::from(name.is_some());
            name
        };
        let Some(name) = detached else {
            return false;
        };
        tracing::info!(target: AGENT_TARGET, subagent = %name, "subagent moved to the background");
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
        self.entries.retain(|entry| entry.info.id != id);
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
                .position(|entry| !entry.info.status.is_active())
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
    report: Option<String>,
}

struct Child {
    id: AgentId,
    name: String,
    agent: Agent,
    ctx: TurnContext,
    prompt: String,
    link: JoinHandle<()>,
}

async fn run_subagent(owner: Arc<Subagents>, mut child: Child, done: oneshot::Sender<NodeOutcome>) {
    let turn_id = child.ctx.turn_id;
    // Waiting for a slot is cancellable too: a subagent stopped while it is
    // still queued must stop rather than hold its place in line forever.
    let permit = tokio::select! {
        biased;
        () = child.ctx.cancellation.cancelled() => None,
        permit = owner.slots.acquire() => permit.ok(),
    };
    let (result, duration_ms) = match permit {
        None => (Err(AgentError::cancelled()), 0),
        Some(_permit) => {
            owner.update(child.id, |entry| {
                entry.info.status = NodeStatus::Running { turn_id };
            });
            let mut sink = CountingSink::new(
                BusSink::new(owner.events.clone(), child.id, turn_id),
                Arc::clone(&owner),
                child.id,
            );
            let started = Instant::now();
            let result = child.agent.run(child.prompt, &child.ctx, &mut sink).await;
            (result, as_ms(started.elapsed()))
        }
    };
    let usage = child.agent.last_turn_usage();
    let (status, report) = match result {
        Ok(output) => (NodeStatus::Completed, output.text()),
        Err(error) if error.is_cancelled() => (NodeStatus::Cancelled, String::new()),
        Err(error) => (
            NodeStatus::Failed {
                error: error.message.clone(),
            },
            String::new(),
        ),
    };
    let (tool_calls, steps) = owner
        .lock()
        .entries
        .iter()
        .find(|entry| entry.info.id == child.id)
        .map_or((0, 0), |entry| (entry.info.tool_calls, entry.info.steps));
    tracing::info!(
        target: AGENT_TARGET,
        subagent = %child.name,
        status = status.label(),
        duration_ms,
        tool_calls,
        steps,
        "subagent finished"
    );
    owner.finish(child.id, status.clone(), report.clone(), usage);
    child.link.abort();
    let _ = done.send(NodeOutcome {
        status,
        report,
        tool_calls,
        steps,
        usage,
        duration_ms,
    });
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
