mod live;

pub(crate) use live::{apply_without_driver, queued_notice};

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use super::snapshot::Publisher;
use crate::commands::SlashRegistry;
use oven_agent::{Agent, CancellationToken, RouterHandle};
use oven_errors::{Code, Report};
use oven_llm::{EffortSupport, ModelId, ReasoningEffort, Router};

use crate::capabilities::subagent::Subagents;
use crate::core::event::EventBus;
use crate::core::session::SessionStore;
use crate::runtime::scheduler::Scheduler;

/// Published snapshots and the services shared with frontend handles.
pub(crate) struct Shared {
    pub(crate) project: oven_agent::ProjectGuard,
    // Frontend handles must not keep a writer lock alive after shutdown.
    pub(super) session: std::sync::Weak<crate::session::SessionStore>,
    pub(super) disabled: Vec<String>,
    pub(crate) plugins_ready: tokio::sync::watch::Receiver<bool>,
    pub(super) plugin_switches: std::sync::Mutex<Vec<std::sync::Weak<super::plugins::Active>>>,
    pub(crate) state: Publisher,
    pub(crate) slash: SlashRegistry,
    pub(crate) events: EventBus,
    pub(crate) subagents: Arc<Subagents>,
    /// Asked to stop: the runtime ends the turn it is driving, then exits.
    pub(crate) shutdown: CancellationToken,
    /// Independent of `&mut Agent`, so `/model` can be validated and
    /// applied while a turn holds the agent's exclusive borrow.
    pub(super) router: RouterHandle,
    pub(super) user_config_path: Option<PathBuf>,
    /// What reached the running turn. The turn takes it when it uploads
    /// tool results; anything still here when the turn ends reaches the
    /// next one.
    inbox: Arc<Scheduler>,
}

impl fmt::Debug for Shared {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Shared").finish_non_exhaustive()
    }
}

impl Shared {
    pub(crate) async fn rename_session(
        &self,
        id: &str,
        title: Option<String>,
    ) -> Result<(), crate::session::SessionError> {
        let store = self
            .session
            .upgrade()
            .ok_or(crate::session::SessionError::ReadOnly)?;
        store.rename(id, title).await?;
        self.publish_title(id, &store);
        Ok(())
    }

    pub(super) fn publish_title(&self, id: &str, store: &SessionStore) {
        self.state.send_if_modified(|state| {
            let session = store.state();
            if state.levels.session.id.as_deref() != Some(id) || session.id.as_deref() != Some(id) {
                return false;
            }
            state.levels.session.title = session.title;
            true
        });
    }

    pub(crate) fn new(
        state: Publisher,
        events: EventBus,
        subagents: Arc<Subagents>,
        agent: &Agent,
        user_config_path: Option<PathBuf>,
        inbox: Arc<Scheduler>,
        plugins_ready: tokio::sync::watch::Receiver<bool>,
    ) -> Self {
        Self {
            project: agent.selection().project().clone(),
            session: Default::default(),
            disabled: vec![],
            plugins_ready,
            plugin_switches: Default::default(),
            state,
            slash: SlashRegistry::with_builtin(),
            events,
            subagents,
            shutdown: CancellationToken::new(),
            router: agent.router_handle(),
            user_config_path,
            inbox,
        }
    }

    pub(crate) fn check_vision(&self) -> Result<(), Report> {
        if self
            .router
            .load()
            .resolve_model(&ModelId::from(self.state.borrow().levels.model.as_str()))
            .is_some_and(|m| !m.capabilities.supports_vision)
        {
            return Err(Report::new(
                Code::VisionUnavailable,
                "This model does not support images. Select a vision model.",
            ));
        }
        Ok(())
    }

    /// What the running turn reads while it works.
    pub(crate) fn inbox(&self) -> Arc<Scheduler> {
        Arc::clone(&self.inbox)
    }

    pub(super) fn watches(&self) -> &Arc<super::watches::Watches> {
        &self.inbox.watches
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
    let id = router.qualify(&ModelId::from(model));
    let support = router.effort_support(&id);
    let resolved = support.resolve(id.as_str(), effort);
    let requested = resolved.requested?;
    if resolved.effective == Some(requested) {
        return None;
    }
    Some(match (&support, resolved.effective) {
        (EffortSupport::Unsupported, _) => format!("{model} does not reason"),
        (EffortSupport::Fixed, _) => format!("{model} thinks at a fixed depth"),
        (EffortSupport::Toggle, Some(ReasoningEffort::On)) => {
            format!("{model} only has a reasoning switch, using on for {requested}")
        }
        (_, Some(level)) => format!("{model} maps {requested} to {level}"),
        (_, None) => format!("{model} does not support {requested}, using the provider default"),
    })
}

impl Shared {
    pub(crate) fn writer_id(&self) -> Option<String> {
        self.session
            .upgrade()
            .map(|store| store.current().id().to_owned())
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
        for level in [
            ReasoningEffort::Off,
            ReasoningEffort::On,
            ReasoningEffort::Default,
        ] {
            assert!(effort_warning(&router, "glm-5.3", Some(level)).is_none());
        }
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
        assert!(warning.contains("high"), "{warning}");
    }
}
