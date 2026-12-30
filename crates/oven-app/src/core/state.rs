//! How the app publishes its state.
//!
//! The state shape belongs to `oven-proto`; what stays here is the rule that
//! reads it off the agent and the router.

use std::sync::Arc;

use oven_agent::Agent;
use oven_llm::{ModelId, Router};
use oven_proto::{AppLevels, AppPhase, AppState, ProviderView, SessionState};

/// The state an app starts with: the levels the agent and the provider
/// report, plus the conversation it already holds.
pub(crate) fn app_state(
    agent: &Agent,
    provider: ProviderView,
    configured_providers: Vec<String>,
    mut session: SessionState,
) -> AppState {
    session.archive = agent.archive().cloned();
    let mut modes = agent.selection().modes();
    let ptc_isolation = if modes.contains(&oven_proto::AgentMode::Ptc) {
        crate::ptc::isolation()
    } else {
        None
    };
    if ptc_isolation.is_none() {
        modes.retain(|mode| *mode != oven_proto::AgentMode::Ptc);
    }
    AppState {
        modes: Arc::new(modes),
        plugins: Default::default(),
        bundled_commands: Default::default(),
        plugin_review: None,
        plugin_notice: None,
        plugin_status: Default::default(),
        plugin_progress: Default::default(),
        revision: 0,
        pending_request: None,
        queued_inputs: Default::default(),
        levels: AppLevels {
            ptc_isolation,
            permissions: oven_proto::PermissionState {
                settings: agent.selection().permissions(),
                ..Default::default()
            },
            phase: AppPhase::Idle,
            agent_id: agent.id(),
            subagents: Arc::new(Vec::new()),
            watches: Arc::default(),
            last_manual_watch: None,
            watch_available: true,
            mode: agent.mode(),
            planning: agent.selection().planning(),
            ask_restricted: agent.selection().ask(),
            model: agent.model().to_string(),
            reasoning_effort: agent.reasoning_effort(),
            provider,
            configured_providers,
            provider_settings: Default::default(),
            todos: agent.todos().clone(),
            last_turn_usage: agent.last_turn_usage(),
            context_breakdown: agent.context_breakdown(),
            context_tokens: context_tokens(agent),
            context_window: context_window(agent),
            session,
            models: Vec::new(),
        },
        deferred_history: Default::default(),
        turn_changes: agent.turn_changes(),
        history: agent.history_snapshot(),
    }
}

/// Tokens the last response in the current turn leaves in the context: the
/// input it sent (cache reads included) plus the output it added to the
/// history.
pub(crate) fn context_tokens(agent: &Agent) -> u32 {
    let usage = agent.last_turn_usage();
    usage.input_tokens.saturating_add(usage.output_tokens)
}

/// Context window of `model`, when the router knows it.
pub(crate) fn context_window_of(router: &Router, model: &str) -> Option<u32> {
    router
        .resolve_model(&ModelId::from(model))
        .map(|info| info.context_window)
        .filter(|window| *window > 0)
}

/// Context window of the agent's active model, when the router knows it.
pub(crate) fn context_window(agent: &Agent) -> Option<u32> {
    context_window_of(&agent.router(), agent.model().as_str())
}
