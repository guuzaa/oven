mod live;

pub(crate) use live::{apply_without_driver, queued_notice};

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use oven_agent::{Agent, CancellationToken, RouterHandle};
use oven_llm::{EffortSupport, ModelId, ReasoningEffort, Router, clamp_level};
use oven_proto::{AgentEvent, TurnId};
use tokio::sync::watch;

use crate::capabilities::subagent::Subagents;
use crate::core::event::EventBus;
use crate::runtime::pending::TurnInbox;
use oven_proto::{AppPhase, AppState};

/// Published snapshots and the services shared with frontend handles.
pub(crate) struct Shared {
    pub(crate) state: watch::Sender<AppState>,
    pub(crate) events: EventBus,
    pub(crate) subagents: Arc<Subagents>,
    /// Asked to stop: the runtime ends the turn it is driving, then exits.
    pub(crate) shutdown: CancellationToken,
    pub(super) pending: watch::Sender<Option<(TurnId, AgentEvent)>>,
    /// Independent of `&mut Agent`, so `/model` can be validated and
    /// applied while a turn holds the agent's exclusive borrow.
    router: RouterHandle,
    pub(crate) compaction: watch::Sender<Option<TurnId>>,
    pub(super) user_config_path: Option<PathBuf>,
    /// What reached the running turn. The turn takes it when it uploads
    /// tool results; anything still here when the turn ends reaches the
    /// next one.
    inbox: Arc<TurnInbox>,
}

impl fmt::Debug for Shared {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Shared").finish_non_exhaustive()
    }
}

impl Shared {
    pub(crate) fn new(
        state: watch::Sender<AppState>,
        events: EventBus,
        subagents: Arc<Subagents>,
        agent: &Agent,
        user_config_path: Option<PathBuf>,
        inbox: Arc<TurnInbox>,
    ) -> Self {
        Self {
            state,
            events,
            subagents,
            shutdown: CancellationToken::new(),
            pending: watch::channel(None).0,
            router: agent.router_handle(),
            compaction: watch::channel(None).0,
            user_config_path,
            inbox,
        }
    }

    pub(crate) fn check_vision(&self) -> Result<(), String> {
        if self
            .router
            .load()
            .resolve_model(&ModelId::from(self.state.borrow().levels.model.as_str()))
            .is_some_and(|m| !m.capabilities.supports_vision)
        {
            return Err("This model does not support images. Select a vision model.".into());
        }
        Ok(())
    }

    pub(crate) fn push_prompt(&self, text: String) {
        self.inbox.push_chat(text);
    }

    /// Drops one parked chat equal to `text`, preferring the latest.
    /// `false` when the running turn already took it.
    pub(crate) fn claim_prompt(&self, text: &str) -> bool {
        self.inbox.claim_chat(text)
    }

    /// What the running turn reads while it works.
    pub(crate) fn inbox(&self) -> Arc<TurnInbox> {
        Arc::clone(&self.inbox)
    }

    pub(crate) fn pending_request(&self) -> Option<(TurnId, AgentEvent)> {
        self.pending.borrow().clone()
    }

    pub(crate) fn set_phase(&self, phase: AppPhase) {
        self.state.send_modify(|state| state.levels.phase = phase);
    }

    pub(super) fn move_phase(&self, from: AppPhase, to: AppPhase) {
        self.state.send_if_modified(|state| {
            let moves = state.levels.phase == from;
            if moves {
                state.levels.phase = to;
            }
            moves
        });
    }
}

/// Says so when the effort the user picked is not one the model takes.
///
/// The request path degrades silently, so the switch and the startup are the
/// only places where the difference can still be said out loud.
pub(crate) fn effort_warning(
    router: &Router,
    model: &str,
    effort: Option<ReasoningEffort>,
) -> Option<String> {
    let effort = effort?;
    let support = &router.resolve_model(&ModelId::from(model))?.effort_support;
    match support {
        EffortSupport::Unknown => None,
        EffortSupport::Unsupported => Some(format!(
            "{model} does not reason; the request carries no reasoning field"
        )),
        EffortSupport::Fixed => Some(format!(
            "{model} thinks at a fixed depth; the request carries no reasoning field"
        )),
        EffortSupport::Toggle => Some(format!(
            "{model} only has a reasoning switch; {effort} will be treated as on"
        )),
        EffortSupport::Levels(levels) => {
            if levels.contains(&effort) {
                return None;
            }
            match clamp_level(effort, levels) {
                Some(level) => Some(format!(
                    "{model} does not take {effort}; {level} will be used"
                )),
                None => Some(format!("{model} does not take {effort}")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use oven_llm::{CompletionsProvider, Provider, Router};

    fn router_with(provider: Box<dyn Provider>) -> Router {
        let mut router = Router::new();
        router.register(provider);
        router
    }

    #[test]
    fn a_switch_to_a_switch_only_model_says_so() {
        let router = router_with(Box::new(CompletionsProvider::zhipu(String::from("k"))));
        let warning = effort_warning(&router, "glm-5.3", Some(ReasoningEffort::High)).unwrap();
        assert!(warning.contains("only has a reasoning switch"), "{warning}");
    }

    #[test]
    fn a_switch_to_a_model_that_takes_the_level_says_nothing() {
        let router = router_with(Box::new(CompletionsProvider::deepseek(String::from("k"))));
        assert!(
            effort_warning(&router, "deepseek-v4-flash", Some(ReasoningEffort::High)).is_none()
        );
    }

    #[test]
    fn a_switch_names_the_level_the_model_will_use() {
        let router = router_with(Box::new(CompletionsProvider::deepseek(String::from("k"))));
        let warning =
            effort_warning(&router, "deepseek-v4-flash", Some(ReasoningEffort::Medium)).unwrap();
        assert!(warning.contains("low"), "{warning}");
    }
}
