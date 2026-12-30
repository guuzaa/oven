use super::{CONNECTION_PRESETS, Catalog, Models, connection_preset};
use oven_llm::{ProviderKind, ProviderName};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

/// Keep the initial picker useful even before the first successful download.
const FEATURED: [&str; 12] = [
    "deepseek",
    "xiaomi",
    "moonshot",
    "zhipu",
    "minimax",
    "openai",
    "anthropic",
    "google",
    "xai",
    "mistral",
    "llamacpp",
    "ollama",
];

#[derive(Debug, PartialEq)]
pub struct Connection<'a> {
    pub endpoint: Option<&'a str>,
    pub model: Option<&'static str>,
    pub protocol: Option<ProviderKind>,
}

/// The built-in transports own their canonical addresses and protocols.
/// Anthropic has no native transport yet and requires a user-provided proxy.
pub(super) fn featured_connection(provider: &ProviderName) -> Option<Connection<'static>> {
    if let Some(preset) = connection_preset(provider.slug()) {
        return Some(Connection {
            endpoint: Some(preset.endpoint),
            model: Some(preset.model),
            protocol: Some(ProviderKind::Completions),
        });
    }
    if !FEATURED.contains(&provider.slug()) {
        return None;
    }
    let (endpoint, model) = match provider.slug() {
        "deepseek" => (provider.base_url()?, "deepseek-flash"),
        "google" => (
            "https://generativelanguage.googleapis.com/v1beta/openai",
            "gemini-flash-latest",
        ),
        "mistral" => ("https://api.mistral.ai/v1", "mistral-large-latest"),
        "xiaomi" => ("https://api.xiaomimimo.com/v1", "mimo-v2.6-pro"),
        _ => {
            return Some(Connection {
                endpoint: provider.base_url(),
                protocol: provider.default_protocol(),
                model: provider.default_model(),
            });
        }
    };
    Some(Connection {
        endpoint: Some(endpoint),
        model: Some(model),
        protocol: Some(ProviderKind::Completions),
    })
}

/// Only connection defaults understood by Oven are imported.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderPreset {
    pub name: String,
    pub endpoint: Option<String>,
    pub protocol: Option<ProviderKind>,
}

impl ProviderPreset {
    pub(super) fn from_entry(id: &str, entry: &Value) -> Self {
        let name = entry["name"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(id)
            .to_owned();
        if let Some(local) = featured_connection(&ProviderName::from(id)) {
            return Self {
                name,
                endpoint: local.endpoint.map(str::to_owned),
                protocol: local.protocol,
            };
        }

        // Outside the curated list, only recognize adapters whose API
        // format Oven supports. Never use a native SDK URL as a proxy.

        let protocol = match entry["npm"].as_str() {
            Some("@ai-sdk/openai-compatible" | "@openrouter/ai-sdk-provider") => {
                Some(ProviderKind::Completions)
            }
            Some("@ai-sdk/openai") => Some(ProviderKind::Responses),
            _ => None,
        };
        let endpoint = entry["api"]
            .as_str()
            .filter(|url| {
                if protocol.is_none()
                    || url.contains(['$', '{', '}', '?', '#', '@', '\\'])
                    || url.chars().any(char::is_whitespace)
                {
                    return false;
                }
                reqwest::Url::parse(url).is_ok_and(|u| {
                    u.host_str().is_some_and(|host| {
                        u.scheme() == "https"
                            || (u.scheme() == "http"
                                && matches!(host, "localhost" | "127.0.0.1" | "[::1]"))
                    })
                })
            })
            .map(str::to_owned);
        Self {
            name,
            endpoint,
            protocol,
        }
    }
}

impl Catalog {
    pub(super) fn from_legacy(models: BTreeMap<String, Models>) -> Self {
        let providers = models
            .keys()
            .map(|id| (id.clone(), ProviderPreset::from_entry(id, &Value::Null)))
            .collect();
        Self {
            models,
            providers,
            modified: None,
        }
    }

    pub fn connection(&self, provider: &ProviderName) -> Connection<'_> {
        // Reapply current defaults even when loading an older cache.
        if let Some(local) = featured_connection(provider) {
            return local;
        }
        let preset = self.provider(provider.slug());
        Connection {
            endpoint: preset.and_then(|p| p.endpoint.as_deref()),
            protocol: preset.and_then(|p| p.protocol),
            model: None,
        }
    }

    pub fn provider_title(&self, provider: &ProviderName) -> String {
        if let Some(preset) = connection_preset(provider.slug()) {
            return preset.name.into();
        }
        match provider.slug() {
            "llamacpp" => "llama.cpp".into(),
            "ollama" => "Ollama".into(),
            "xiaomi" => "Xiaomi · MiMo".into(),
            "google" => "Google · Gemini".into(),
            "mistral" => "Mistral AI".into(),
            "xai" => "xAI · Grok".into(),
            "moonshot" => "Moonshot · Kimi".into(),
            "zhipu" => "Zhipu · GLM".into(),
            "anthropic" => "Anthropic · Claude".into(),
            id if matches!(provider, ProviderName::Custom(_)) => self
                .provider(id)
                .map_or_else(|| id.to_owned(), |p| p.name.clone()),
            _ => provider.to_string(),
        }
    }

    /// Search extends the short list to the entire local directory.
    pub fn choices(&self, configured: &[String], query: &str) -> Vec<ProviderName> {
        let query = query.trim().to_lowercase();
        let mut seen = HashSet::new();
        let mut choices = Vec::new();
        let extra = (!query.is_empty()).then(|| self.providers.keys().map(String::as_str));
        for id in FEATURED
            .into_iter()
            .chain(CONNECTION_PRESETS.iter().map(|p| p.slug))
            .chain(configured.iter().map(String::as_str))
            .chain(extra.into_iter().flatten())
        {
            let provider = ProviderName::from(id);
            if !id.is_empty()
                && seen.insert(provider.slug().to_owned())
                && (query.is_empty()
                    || provider.slug().contains(&query)
                    || self
                        .provider_title(&provider)
                        .to_lowercase()
                        .contains(&query))
            {
                choices.push(provider);
            }
        }
        choices
    }
}

#[cfg(test)]
#[path = "directory_test.rs"]
mod tests;
