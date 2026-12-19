use oven_llm::ModelInfo;
use serde::{Deserialize, Serialize};

/// One model's metadata, kept id-less so declaring it is a quoted table key
/// (`[providers.x.models."gpt-4.1"]`) rather than a repeated `id` field. The
/// provider table's own flat metadata keys share it. Unset limits stay unknown
/// (skipped by request validation) and unset capabilities default to supported,
/// so declaring a model keeps the passthrough behaviour of leaving it
/// undeclared.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelMetadata {
    pub max_declared_tools: Option<u32>,
    pub context_window: Option<u32>,
    pub max_output_tokens: Option<u32>,
    pub supports_system_prompt: Option<bool>,
    pub supports_tools: Option<bool>,
    pub supports_streaming: Option<bool>,
    pub supports_vision: Option<bool>,
}

impl ModelMetadata {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Capture the limits and capabilities exposed by the configuration format.
    pub fn from_info(info: &ModelInfo) -> Self {
        Self {
            max_declared_tools: info.capabilities.max_declared_tools,
            context_window: (info.context_window > 0).then_some(info.context_window),
            max_output_tokens: (info.max_output_tokens > 0).then_some(info.max_output_tokens),
            supports_system_prompt: Some(info.capabilities.supports_system_prompt),
            supports_tools: Some(info.capabilities.supports_tools),
            supports_streaming: Some(info.capabilities.supports_streaming),
            supports_vision: Some(info.capabilities.supports_vision),
        }
    }

    /// Apply the declared fields onto a model entry: the limits replace the
    /// entry's, and a capability replaces its flag only when it is set.
    pub fn apply_to(&self, info: &mut ModelInfo) {
        if let Some(limit) = self.max_declared_tools {
            info.capabilities.max_declared_tools = Some(limit);
        }
        if let Some(tokens) = self.context_window {
            info.context_window = tokens;
        }
        if let Some(tokens) = self.max_output_tokens {
            info.max_output_tokens = tokens;
        }
        info.capabilities = info.capabilities.with_overrides(
            self.supports_vision,
            self.supports_tools,
            self.supports_streaming,
            self.supports_system_prompt,
        );
    }

    /// Apply only explicit values, including false.
    pub fn merge_fields(&mut self, overlay: &Self) {
        let mut next = overlay.clone();
        next.fill_missing(self);
        *self = next;
    }

    pub fn fill_missing(&mut self, defaults: &Self) {
        self.max_declared_tools = self.max_declared_tools.or(defaults.max_declared_tools);
        self.context_window = self.context_window.or(defaults.context_window);
        self.max_output_tokens = self.max_output_tokens.or(defaults.max_output_tokens);
        self.supports_system_prompt = self
            .supports_system_prompt
            .or(defaults.supports_system_prompt);
        self.supports_tools = self.supports_tools.or(defaults.supports_tools);
        self.supports_streaming = self.supports_streaming.or(defaults.supports_streaming);
        self.supports_vision = self.supports_vision.or(defaults.supports_vision);
    }
}
