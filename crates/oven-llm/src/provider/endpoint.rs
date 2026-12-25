//! Shared HTTP client shell for the completions and responses providers.
//!
//! Wire encode/decode stays in each protocol. This type owns the catalog,
//! headers, and the POST / `list_models` calls both transports repeat.

use std::collections::HashMap;

use reqwest::header::HeaderMap;
use secrecy::SecretString;

use crate::domain::{CallOptions, ModelId, Request};
use crate::provider::http;
use crate::provider::model::ModelInfo;
use crate::provider::validate::validate_request;
use crate::provider::vendor::{Channels, channels, dialect_for, extra_fields};
use crate::provider::{ProviderError, ProviderKind, ProviderName};
use crate::{EffortSupport, model_support};

pub(crate) struct Endpoint {
    pub base_url: String,
    pub provider_name: ProviderName,
    pub api_key: SecretString,
    pub extra_headers: HeaderMap,
    model_catalog: HashMap<ModelId, ModelInfo>,
    client: reqwest::Client,
}

impl Endpoint {
    pub(crate) fn new(
        base_url: impl Into<String>,
        provider_name: ProviderName,
        api_key: impl Into<SecretString>,
        known_models: Vec<ModelInfo>,
        extra_headers: HeaderMap,
        client: reqwest::Client,
    ) -> Self {
        let model_catalog = known_models
            .into_iter()
            .map(|model| (ModelId::from(model.id.as_str()), model))
            .collect();
        Self {
            base_url: base_url.into(),
            provider_name,
            api_key: api_key.into(),
            extra_headers,
            model_catalog,
            client,
        }
    }

    pub(crate) fn known_models(&self) -> Vec<ModelInfo> {
        self.model_catalog.values().cloned().collect()
    }

    pub(crate) fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        if id
            .vendor()
            .is_some_and(|v| !self.provider_name.matches_vendor(v))
        {
            return None;
        }
        self.model_catalog
            .get(id)
            .or_else(|| {
                self.model_catalog
                    .get(ModelId::without_variant(id.as_str()))
            })
            .or_else(|| self.model_catalog.get(id.wire_id()))
    }

    /// Validates the request against the model's metadata. A model the
    /// catalog does not know skips the validation: not knowing what it can
    /// do, say nothing.
    pub(crate) fn validate_known_model(
        &self,
        req: &Request,
        options: &CallOptions,
        model: Option<&ModelInfo>,
        stream: bool,
    ) -> Result<(), ProviderError> {
        if let Some(model) = model {
            validate_request(req, options, model, stream)?;
        }
        Ok(())
    }

    /// The reasoning fields this request carries on the wire: normalized by
    /// what the model can do, then split into the channels the vendor's
    /// dialect uses. Unlisted IDs fall back to the family or provider profile.
    pub(crate) fn reasoning_channels(
        &self,
        options: &CallOptions,
        model: Option<&ModelInfo>,
        kind: ProviderKind,
    ) -> Result<Channels, ProviderError> {
        let mut support = model
            .map(|m| m.effort_support.clone())
            .unwrap_or_else(|| model_support(&self.provider_name, options.model.wire_id()));
        if let EffortSupport::Budget { min, ref mut max } = support
            && options
                .reasoning_effort
                .is_some_and(|e| !e.is_off() && e != crate::ReasoningEffort::Default)
        {
            if let Some(limit) = options
                .sampling
                .max_tokens
                .or_else(|| model.map(|m| m.max_output_tokens).filter(|n| *n > 0))
            {
                *max = (*max).min(limit.saturating_sub(1));
            }
            if kind != ProviderKind::Completions || *max < min {
                return Err(ProviderError::InvalidProviderConfig(
                    "thinking budget requires Chat Completions and room for output tokens".into(),
                ));
            }
        }
        let intent = support.intent(self.provider_name.slug(), options.reasoning_effort);
        let dialect = if kind == ProviderKind::Ollama {
            super::Dialect::Toggle
        } else {
            dialect_for(&self.provider_name)
        };
        Ok(channels(intent, dialect, &support))
    }

    /// 该厂商每次请求都要带的额外字段（例如 MiniMax 的 `reasoning_split`）。
    pub(crate) fn extra_fields(&self) -> Vec<(&'static str, serde_json::Value)> {
        extra_fields(&self.provider_name)
    }

    pub(crate) fn merge_provider_options(
        mut body: serde_json::Value,
        options: &serde_json::Map<String, serde_json::Value>,
    ) -> serde_json::Value {
        if options.is_empty() {
            return body;
        }
        let object = body
            .as_object_mut()
            .expect("wire request always serializes to a JSON object");
        for (key, value) in options {
            if matches!(key.as_str(), "reasoning" | "thinking")
                && let Some(serde_json::Value::Object(current)) = object.get_mut(key)
                && let Some(fields) = value.as_object()
            {
                if fields.get("type").is_some_and(|mode| mode != "enabled") {
                    current.remove("budget_tokens");
                }
                current.extend(fields.clone());
            } else {
                object.insert(key.clone(), value.clone());
            }
        }
        body
    }

    /// 把厂商每次都要带的额外字段并进 wire body。
    pub(crate) fn merge_extra_fields(
        mut body: serde_json::Value,
        fields: &[(&str, serde_json::Value)],
    ) -> serde_json::Value {
        if fields.is_empty() {
            return body;
        }
        let object = body
            .as_object_mut()
            .expect("wire request always serializes to a JSON object");
        for (key, value) in fields {
            object.insert((*key).to_string(), value.clone());
        }
        body
    }

    /// Whether the wire request goes out as encoded: no vendor field and no
    /// `provider_options` key to merge into it.
    pub(crate) fn sends_wire_as_is(&self, options: &CallOptions) -> bool {
        options.provider_options.is_empty() && self.extra_fields().is_empty()
    }

    pub(crate) async fn post(
        &self,
        path: &str,
        body_bytes: Vec<u8>,
    ) -> Result<reqwest::Response, ProviderError> {
        let headers = http::build_headers(&self.api_key, &self.extra_headers);
        let url = http::endpoint(&self.base_url, path);
        http::post_json(&self.client, headers, url, body_bytes).await
    }

    pub(crate) async fn list_models(
        &self,
        kind: ProviderKind,
        map_json_err: impl FnOnce(serde_json::Error) -> ProviderError,
    ) -> Result<Vec<ModelInfo>, ProviderError> {
        let headers = http::build_headers(&self.api_key, &self.extra_headers);
        http::list_models(
            &self.client,
            headers,
            &self.base_url,
            &self.provider_name,
            kind,
            map_json_err,
        )
        .await
    }
}
