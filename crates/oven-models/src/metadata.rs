use oven_llm::{EffortSupport, ModelInfo, ReasoningEffort};
use serde::{Deserialize, Serialize};

/// The provider and individual model tables use the same capability syntax.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "ReasoningConfig", into = "ReasoningConfig")]
pub struct ReasoningConfigValue(pub EffortSupport);

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum ReasoningConfig {
    Mode(String),
    Levels(Vec<ReasoningEffort>),
    Budget { min: u32, max: u32 },
}

impl TryFrom<ReasoningConfig> for ReasoningConfigValue {
    type Error = &'static str;

    fn try_from(value: ReasoningConfig) -> Result<Self, Self::Error> {
        Ok(Self(match value {
            ReasoningConfig::Mode(mode) => match mode.as_str() {
                "unknown" => EffortSupport::Unknown,
                "unsupported" => EffortSupport::Unsupported,
                "fixed" => EffortSupport::Fixed,
                "toggle" => EffortSupport::Toggle,
                _ => {
                    return Err(
                        "expected unknown, unsupported, fixed, toggle, a level list or { min, max }",
                    );
                }
            },
            ReasoningConfig::Levels(mut levels) => {
                if !levels.iter().any(|e| e.ladder_index().is_some())
                    || levels
                        .iter()
                        .any(|e| !e.is_off() && e.ladder_index().is_none())
                {
                    return Err("reasoning requires named levels and optionally none");
                }
                levels.sort_by_key(|e| e.ladder_index());
                levels.dedup();
                EffortSupport::Levels(levels.into())
            }
            ReasoningConfig::Budget { min, max } if min > 0 && min <= max => {
                EffortSupport::Budget { min, max }
            }
            _ => return Err("reasoning budget requires 0 < min <= max"),
        }))
    }
}

// Compact /setup syntax. Keep validation and normalization shared with TOML.
impl std::str::FromStr for ReasoningConfigValue {
    type Err = &'static str;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let input = if let Some((min, max)) = raw.split_once("..") {
            ReasoningConfig::Budget {
                min: min
                    .parse()
                    .map_err(|_| "invalid minimum reasoning budget")?,
                max: max
                    .parse()
                    .map_err(|_| "invalid maximum reasoning budget")?,
            }
        } else if matches!(raw, "toggle" | "fixed" | "unsupported" | "unknown") {
            ReasoningConfig::Mode(raw.into())
        } else {
            ReasoningConfig::Levels(
                raw.split(',')
                    .map(str::parse)
                    .collect::<Result<_, _>>()
                    .map_err(|_| "invalid reasoning level")?,
            )
        };
        input.try_into()
    }
}

impl ReasoningConfigValue {
    pub fn into_setup_value(self) -> String {
        match ReasoningConfig::from(self) {
            ReasoningConfig::Mode(mode) => mode,
            ReasoningConfig::Levels(levels) => levels
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(","),
            ReasoningConfig::Budget { min, max } => format!("{min}..{max}"),
        }
    }
}

impl From<ReasoningConfigValue> for ReasoningConfig {
    fn from(value: ReasoningConfigValue) -> Self {
        match value.0 {
            EffortSupport::Unknown => Self::Mode("unknown".into()),
            EffortSupport::Unsupported => Self::Mode("unsupported".into()),
            EffortSupport::Fixed => Self::Mode("fixed".into()),
            EffortSupport::Toggle => Self::Mode("toggle".into()),
            EffortSupport::Levels(levels) => Self::Levels(levels.into_owned()),
            EffortSupport::Budget { min, max } => Self::Budget { min, max },
        }
    }
}

/// One model's metadata, kept id-less so declaring it is a quoted table key
/// (`[providers.x.models."gpt-4.1"]`) rather than a repeated `id` field. The
/// provider table's own flat metadata keys share it. Unset limits stay unknown
/// (skipped by request validation) and unset capabilities default to supported,
/// so declaring a model keeps the passthrough behaviour of leaving it
/// undeclared.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelMetadata {
    pub reasoning: Option<ReasoningConfigValue>,
    /// A setup overlay can remove a declaration to restore inheritance.
    #[serde(skip)]
    pub clear_reasoning: bool,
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
            reasoning: None,
            clear_reasoning: false,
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
        if let Some(reasoning) = &self.reasoning {
            info.effort_support = reasoning.0.clone();
        }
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
        next.clear_reasoning = false;
        *self = next;
    }

    pub fn fill_missing(&mut self, defaults: &Self) {
        if self.reasoning.is_none() && !self.clear_reasoning {
            self.reasoning.clone_from(&defaults.reasoning);
        }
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
