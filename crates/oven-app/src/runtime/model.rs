//! The runtime serializes model changes, including during a provider call.
//! Only the selected pair crosses into the running agent.
use super::control::Control;
use super::shared::{Shared, effort_warning};
use crate::commands::{Model, ModelDirective};
use crate::core::config::{AppConfig, ProviderConfig};

use oven_errors::{Code, Report};
use oven_llm::{ModelId, ReasoningEffort, Router};
use oven_proto::ProviderView;
use std::fmt::Write;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};

struct OverlayWrite {
    overlay: ProviderConfig,
    activate: bool,
    done: Option<oneshot::Sender<Option<PathBuf>>>,
}

/// All overlays update the same file by read-modify-write. Keep one FIFO
/// per runtime, including changes from /setup and idle slash commands.
pub(super) struct OverlayWriter {
    tx: mpsc::UnboundedSender<OverlayWrite>,
    task: tokio::task::JoinHandle<()>,
}

impl OverlayWriter {
    fn new(shared: Arc<Shared>) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<OverlayWrite>();
        let task = tokio::spawn(async move {
            while let Some(write) = rx.recv().await {
                let saved = shared
                    .save_provider_overlay(&write.overlay, write.activate)
                    .await;
                if let Some(done) = write.done {
                    let _ = done.send(saved);
                }
            }
        });
        Self { tx, task }
    }

    pub(super) async fn finish(self) {
        drop(self.tx);
        let _ = self.task.await;
    }
}

impl Control {
    fn enqueue_overlay(&mut self, write: OverlayWrite) {
        if self.shared.user_config_path.is_none() {
            return;
        }
        let writer = self
            .writer
            .get_or_insert_with(|| OverlayWriter::new(self.shared.clone()));
        if writer.tx.send(write).is_err() {
            self.shared.events.emit_report(Report::new(
                Code::ConfigSaveFailed,
                "provider config writer stopped",
            ));
        }
    }

    /// Idle slash replies include the path only once the write succeeds.
    pub(super) async fn save_overlay(
        &mut self,
        overlay: ProviderConfig,
        activate: bool,
    ) -> Option<PathBuf> {
        let (done, receipt) = oneshot::channel();
        self.enqueue_overlay(OverlayWrite {
            overlay,
            activate,
            done: Some(done),
        });
        self.drive(receipt).await.ok().flatten()
    }

    pub(super) fn reload_model_metadata(&self) {
        if let Ok(router) = crate::core::provider::build_router(&self.config) {
            self.shared.router.replace(router);
        }
    }

    pub(super) fn model_command(&mut self, args: &str) {
        let (model, current_effort) = self.selection().model();
        match Model::resolve(&self.shared.router_snapshot(), args) {
            Ok(ModelDirective::Query) => {
                self.shared.notify(Model::describe(
                    &self.shared.router_snapshot(),
                    model.as_str(),
                    current_effort,
                ));
            }
            Ok(ModelDirective::Switch {
                model,
                reasoning_effort,
            }) => {
                let (text, overlay) = self.switch_model(model, reasoning_effort);
                self.shared.notify(text);
                self.enqueue_overlay(OverlayWrite {
                    overlay,
                    activate: true,
                    done: None,
                });
            }
            Err(error) => self
                .shared
                .events
                .emit_report(crate::errors::report(&error, Code::RequestFailed)),
        }
    }

    pub(super) fn switch_model(
        &mut self,
        model: String,
        reasoning_effort: Option<ReasoningEffort>,
    ) -> (String, ProviderConfig) {
        let router = self.shared.router_snapshot();
        let outcome = resolve_model_switch(&router, &mut self.config, model, reasoning_effort);
        let id = ModelId::from(outcome.model.as_str());
        // Provider discovery can return models that were not active when
        // the router was built. Apply their limits on first selection.
        if router.resolve_model(&id).is_none()
            && let Some(vendor) = id.vendor()
            && (oven_models::snapshot()
                .metadata(vendor, id.wire_id())
                .is_some()
                || self
                    .config
                    .active_provider_config()
                    .is_some_and(|p| p.metadata.reasoning.is_some()))
        {
            self.reload_model_metadata();
        }
        let router = self.shared.router_snapshot();
        let support = router.effort_support(&id);
        let supports_vision = router
            .resolve_model(&id)
            .map(|m| m.capabilities.supports_vision);
        let effective = support
            .resolve(id.as_str(), outcome.reasoning_effort)
            .effective;
        let mut next = self.selection();
        next.switch_model(id, outcome.reasoning_effort);
        self.update_selection(next, |levels| {
            if levels.provider == outcome.provider {
                return false;
            }
            let slug = ModelId::without_variant(&outcome.model);
            if let Some(choice) = levels.models.iter_mut().find(|choice| choice.id == slug) {
                choice.effort_support = support;
                choice.supports_vision = supports_vision;
            } else if let Some(name) = &outcome.provider.name {
                levels.models.push(oven_proto::ModelChoice {
                    supports_vision,
                    id: slug.to_owned(),
                    provider: oven_llm::ProviderName::from(name.as_str()).to_string(),
                    effort_support: support,
                });
            }
            levels.provider = outcome.provider.clone();
            true
        });
        let mut text = format_model_switched(&outcome.model, effective);
        if let Some(warning) = effort_warning(&router, &outcome.model, outcome.reasoning_effort) {
            let _ = write!(text, "\n{warning}");
        }
        let overlay = ProviderConfig {
            name: outcome.provider.name,
            model: outcome.provider.model,
            reasoning_effort: outcome.reasoning_effort.or(reasoning_effort),
            ..Default::default()
        };
        (text, overlay)
    }
}

struct ModelSwitchOutcome {
    model: String,
    reasoning_effort: Option<ReasoningEffort>,
    provider: ProviderView,
}

/// Resolves a `/model` switch against `router`/`config` without touching
/// the agent, so it runs whether or not a turn holds it.
fn resolve_model_switch(
    router: &Router,
    config: &mut AppConfig,
    model: String,
    reasoning_effort: Option<ReasoningEffort>,
) -> ModelSwitchOutcome {
    let id = ModelId::from(model.as_str());
    let name = id
        .vendor()
        .map(oven_llm::canonical_vendor)
        .or_else(|| {
            router
                .provider(&id)
                .ok()
                .map(|p| p.provider_name().slug().to_string())
        })
        .unwrap_or_else(|| config.active_provider.name.clone());
    let provider = config.providers.entry(name.clone()).or_insert_with(|| {
        let mut provider = ProviderConfig {
            name: Some(name.clone()),
            ..Default::default()
        };
        provider.apply_name_presets();
        provider
    });
    let mut selection = ProviderConfig {
        name: Some(name.clone()),
        model: Some(model.clone()),
        reasoning_effort,
        ..Default::default()
    };
    selection.normalize();
    provider.merge_fields(&selection);
    let reasoning_effort = provider.reasoning_effort;
    let provider = provider.view();
    config.active_provider.name = name;
    ModelSwitchOutcome {
        model,
        reasoning_effort,
        provider,
    }
}

fn format_model_switched(model: &str, reasoning_effort: Option<ReasoningEffort>) -> String {
    match reasoning_effort {
        Some(e) => format!("model switched to {model} (effort: {e})"),
        None => format!("model switched to {model}"),
    }
}

#[cfg(test)]
mod tests {
    use super::{AppConfig, Router, resolve_model_switch};
    use crate::test_support::MockProvider;

    #[test]
    fn unqualified_model_prefers_a_matching_provider_then_the_active_one() {
        let mut config = AppConfig::default();
        let original = config.active_provider.name.clone();
        let mut router = Router::new();
        let fallback = resolve_model_switch(&router, &mut config, "local".into(), None);
        assert_eq!(fallback.provider.name.as_ref(), Some(&original));
        router.register(Box::new(MockProvider::new(vec![])));
        let routed = resolve_model_switch(&router, &mut config, "local".into(), None);
        assert_eq!(routed.provider.name.as_deref(), Some("mock"));
        assert_eq!(config.active_provider.name, "mock");
    }
}
