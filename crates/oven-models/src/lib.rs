//! Application catalog. Lookups read an immutable snapshot and never perform I/O.
mod billing;
mod cache;
mod directory;
mod metadata;
mod models_dev;

pub use billing::{Billing, CONNECTION_PRESETS, ConnectionPreset, billing, connection_preset};
pub use directory::{Connection, ProviderPreset};

pub use cache::{load_cache, refresh};
pub use metadata::{ModelMetadata, ReasoningConfigValue};
use oven_llm::{ModelInfo, ProviderName, canonical_vendor};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};
use tokio::sync::watch;

pub const DEFAULT_CONTEXT_WINDOW: u32 = 1_000_000;

type Models = BTreeMap<String, ModelMetadata>;

#[derive(Default, Serialize, Deserialize)]
pub struct Catalog {
    #[serde(skip)]
    modified: Option<std::time::SystemTime>,
    models: BTreeMap<String, Models>,
    providers: BTreeMap<String, ProviderPreset>,
}

static CURRENT: LazyLock<watch::Sender<Arc<Catalog>>> =
    LazyLock::new(|| watch::channel(Arc::default()).0);

/// Each session can update its router without disturbing requests in flight.
pub fn subscribe() -> watch::Receiver<Arc<Catalog>> {
    CURRENT.subscribe()
}

pub fn snapshot() -> Arc<Catalog> {
    CURRENT.borrow().clone()
}

impl Catalog {
    pub fn providers(&self) -> impl Iterator<Item = (&str, &ProviderPreset)> {
        self.providers.iter().map(|(id, p)| (id.as_str(), p))
    }

    pub fn provider(&self, slug: &str) -> Option<&ProviderPreset> {
        self.providers.get(slug)
    }

    fn models(&self, provider: &str) -> Option<&Models> {
        let slug = canonical_vendor(provider.trim());
        let key = match slug.as_str() {
            "moonshot" => "moonshotai",
            "zhipu" => "zhipuai",
            "mimo" | "xiaomi-mimo" => "xiaomi",
            "qwen" | "dashscope" => "alibaba",
            other => other,
        };
        self.models.get(&slug).or_else(|| self.models.get(key))
    }

    pub fn metadata(&self, provider: &str, id: &str) -> Option<&ModelMetadata> {
        self.models(provider)?.get(id)
    }

    /// Keep the protocol defaults first and reserve colons for reasoning variants.
    pub fn suggestions(&self, provider: &ProviderName, query: &str) -> Vec<String> {
        let mut ids: Vec<_> = provider.known_models().into_iter().map(|m| m.id).collect();
        if let Some(models) = self.models(provider.slug()) {
            let query = query.trim().to_ascii_lowercase();
            for id in models.keys() {
                if ids.len() >= 12 {
                    break;
                }
                if !id.contains([':', '='])
                    && !ids.contains(id)
                    && id.to_ascii_lowercase().contains(&query)
                {
                    ids.push(id.clone());
                }
            }
        }
        ids
    }

    /// Override only declared, active or built-in models. Being listed on
    /// models.dev does not imply the account has access to a model.
    pub fn overrides(
        &self,
        provider: &ProviderName,
        active: &str,
        defaults: &ModelMetadata,
        declared: &BTreeMap<String, ModelMetadata>,
    ) -> Vec<ModelInfo> {
        let remote = self.models(provider.slug());
        let cached = |id: &str| remote.and_then(|models| models.get(id));
        let mut entries = BTreeMap::new();
        for info in provider.known_models() {
            if defaults.reasoning.is_some()
                || cached(&info.id).is_some()
                || declared.contains_key(&info.id)
            {
                entries.insert(info.id.clone(), info);
            }
        }
        let qualified;
        let active = if active.contains('/') {
            qualified = format!("{}/{active}", provider.slug());
            qualified.as_str()
        } else {
            active
        };
        let wire = |id: &str| oven_llm::ModelId::from(id).wire_id().to_owned();
        for id in declared.keys().map(String::as_str).chain(
            std::iter::once(active)
                .filter(|id| defaults.reasoning.is_some() || cached(&wire(id)).is_some()),
        ) {
            entries
                .entry(id.to_owned())
                .or_insert_with(|| ModelInfo::declared(id, provider.clone()));
        }
        entries
            .into_values()
            .map(|mut info| {
                if let Some(metadata) = cached(&wire(&info.id)) {
                    metadata.apply_to(&mut info);
                }
                defaults.apply_to(&mut info);
                if let Some(user) = declared.get(&info.id) {
                    user.apply_to(&mut info);
                }
                if info.context_window == 0 {
                    info.context_window = DEFAULT_CONTEXT_WINDOW;
                }
                info
            })
            .collect()
    }
}
