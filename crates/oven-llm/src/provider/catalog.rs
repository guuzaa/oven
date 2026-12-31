//! 合并后的静态模型目录：每个模型一条，协议写在 `protocols` 里（第一个为默认）。

use std::sync::LazyLock;

use super::model::{ModelCapabilities, ModelInfo, Pricing};
use super::vendor::{EffortSupport, minimax, model_support, moonshot, xai};
use crate::{ProviderKind, ProviderName};

pub(crate) const OPENAI_DEFAULT_MODEL: &str = "gpt-5.6-terra";
pub(crate) const DEEPSEEK_V4_FLASH: &str = "deepseek-v4-flash";
pub(crate) const KIMI_K3: &str = "kimi-k3";
pub(crate) const GLM_53: &str = "glm-5.3";
pub(crate) const GROK_46: &str = "grok-4.6";
pub(crate) const MINIMAX_M3: &str = "MiniMax-M3";
pub(crate) const MINIMAX_M3_FLASH: &str = "MiniMax-M3.1-Flash";

pub(crate) const fn default_model_id(name: &ProviderName) -> Option<&'static str> {
    match name {
        ProviderName::OpenAI => Some(OPENAI_DEFAULT_MODEL),
        ProviderName::DeepSeek => Some(DEEPSEEK_V4_FLASH),
        ProviderName::Moonshot => Some(KIMI_K3),
        ProviderName::Zhipu => Some(GLM_53),
        ProviderName::Grok => Some(GROK_46),
        ProviderName::MiniMax => Some(MINIMAX_M3),
        ProviderName::Anthropic | ProviderName::Custom(_) => None,
    }
}

pub(super) static MODELS: LazyLock<Vec<ModelInfo>> = LazyLock::new(|| {
    let deepseek = Family {
        provider: ProviderName::DeepSeek,
        max_output_tokens: 384_000,
    };
    let moonshot = Family {
        provider: ProviderName::Moonshot,
        max_output_tokens: 128_000,
    };
    let zhipu = Family {
        provider: ProviderName::Zhipu,
        max_output_tokens: 128_000,
    };
    let grok = Family {
        provider: ProviderName::Grok,
        max_output_tokens: 100_000,
    };
    let minimax = Family {
        provider: ProviderName::MiniMax,
        max_output_tokens: 0,
    };

    let mut k2_6 = caps(false, 32);
    k2_6.supports_json_mode = false;
    k2_6.supports_parallel_tool_calls = false;

    vec![
        deepseek.model("deepseek-flash", 1_000_000, caps(true, 64), None),
        deepseek.model(
            DEEPSEEK_V4_FLASH,
            1_000_000,
            caps(false, 64),
            Some((0.14, 0.28)),
        ),
        deepseek.model(
            "deepseek-v4-pro",
            1_000_000,
            caps(false, 128),
            Some((2.5, 10.0)),
        ),
        moonshot.model(KIMI_K3, 1_048_576, caps(true, 128), Some((1.2, 4.8))),
        moonshot
            .model("kimi-k2.7-code", 256_000, caps(false, 64), Some((0.6, 2.4)))
            .with_effort_support(moonshot::K2_7_CODE),
        moonshot
            .model("kimi-k2.6", 256_000, k2_6, Some((0.3, 1.2)))
            .with_effort_support(moonshot::K2_6),
        zhipu.model(GLM_53, 1_000_000, caps(false, 128), Some((1.0, 4.0))),
        zhipu.model("glm-5.2", 1_000_000, caps(false, 128), Some((1.0, 4.0))),
        zhipu.model("glm-5.1", 200_000, caps(false, 64), Some((0.5, 2.0))),
        zhipu.model("glm-5", 200_000, caps(false, 32), Some((0.2, 0.8))),
        zhipu.model("glm-4.7-flash", 200_000, caps(false, 32), Some((0.2, 0.8))),
        grok.model(GROK_46, 500_000, caps(false, 64), Some((0.5, 1.0))),
        grok.model("grok-build-0.1", 256_000, caps(false, 64), Some((0.5, 1.0)))
            .with_effort_support(xai::FIXED_DEPTH),
        // MiniMax 的思考深度与开关按模型分开：M3 只有开关（关掉思考靠
        // `thinking.type`），M3.1-Flash 思考常开、只有深度（`reasoning_effort`）。
        minimax
            .model(MINIMAX_M3, 1_000_000, caps(true, 64), None)
            .with_effort_support(EffortSupport::Toggle),
        minimax
            .model(MINIMAX_M3_FLASH, 1_000_000, caps(true, 64), None)
            .with_effort_support(minimax::CAPABILITIES),
    ]
});

pub fn models_for(name: &ProviderName, kind: ProviderKind) -> Vec<ModelInfo> {
    MODELS
        .iter()
        .filter(|model| model.provider == *name && model.supports_protocol(kind))
        .cloned()
        .collect()
}

fn caps(vision: bool, concurrent: u32) -> ModelCapabilities {
    ModelCapabilities {
        supports_vision: vision,
        max_declared_tools: None,
        max_concurrent_tools: Some(concurrent),
        ..ModelCapabilities::supported()
    }
}

struct Family {
    provider: ProviderName,
    max_output_tokens: u32,
}

impl Family {
    fn model(
        &self,
        id: &str,
        context_window: u32,
        capabilities: ModelCapabilities,
        pricing: Option<(f64, f64)>,
    ) -> ModelInfo {
        ModelInfo {
            id: id.to_string(),
            provider: self.provider.clone(),
            context_window,
            max_output_tokens: self.max_output_tokens,
            capabilities,
            effort_support: model_support(&self.provider, id),
            pricing: pricing.map(|(input_per_million, output_per_million)| Pricing {
                input_per_million,
                output_per_million,
            }),
            protocols: self.provider.preset_protocols().to_vec(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::ReasoningEffort;
    use crate::provider::vendor::EffortSupport;

    #[test]
    fn catalog_ids_unique_per_provider() {
        let mut seen = std::collections::HashSet::new();
        for model in MODELS.iter() {
            assert!(
                seen.insert(format!("{}:{}", model.provider.slug(), model.id)),
                "duplicate {} / {}",
                model.provider,
                model.id
            );
        }
    }

    #[test]
    fn deepseek_models_speak_both_protocols() {
        let flash = MODELS.iter().find(|m| m.id == DEEPSEEK_V4_FLASH).unwrap();
        assert_eq!(flash.default_protocol(), ProviderKind::Completions);
        assert!(flash.supports_protocol(ProviderKind::Responses));
        let responses = models_for(&ProviderName::DeepSeek, ProviderKind::Responses);
        assert!(responses.iter().any(|model| model.id == DEEPSEEK_V4_FLASH));
        assert!(responses.iter().any(|model| model.id == "deepseek-v4-pro"));
        assert!(
            responses
                .iter()
                .any(|model| model.id == "deepseek-flash" && model.capabilities.supports_vision)
        );
    }

    #[test]
    fn grok_defaults_to_responses() {
        let grok = MODELS.iter().find(|m| m.id == GROK_46).unwrap();
        assert_eq!(grok.default_protocol(), ProviderKind::Responses);
        assert_eq!(grok.slug(), "xai/grok-4.6");
        let responses = models_for(&ProviderName::Grok, ProviderKind::Responses);
        assert!(responses.iter().any(|model| model.id == GROK_46));
        assert!(responses.iter().any(|model| model.id == "grok-build-0.1"));
    }

    #[test]
    fn catalog_models_carry_their_vendor_effort_support() {
        let zhipu = MODELS
            .iter()
            .find(|model| model.provider == ProviderName::Zhipu)
            .unwrap();
        assert_eq!(zhipu.effort_support, EffortSupport::Toggle);

        let deepseek = MODELS
            .iter()
            .find(|model| model.provider == ProviderName::DeepSeek)
            .unwrap();
        assert_eq!(
            deepseek.effort_support.levels(),
            &[
                ReasoningEffort::Off,
                ReasoningEffort::Low,
                ReasoningEffort::High,
                ReasoningEffort::Max,
            ]
        );
    }

    fn support(id: &str) -> EffortSupport {
        MODELS
            .iter()
            .find(|model| model.id == id)
            .unwrap()
            .effort_support
            .clone()
    }

    #[test]
    fn the_kimi_models_differ_in_how_they_take_reasoning() {
        // K3 一代用 reasoning_effort，没有 medium。
        assert_eq!(
            support(KIMI_K3).levels(),
            &[
                ReasoningEffort::Low,
                ReasoningEffort::High,
                ReasoningEffort::Max
            ]
        );
        // K2.6 只有开关。
        assert_eq!(support("kimi-k2.6"), EffortSupport::Toggle);
        // K2.7-code 始终思考，既不能调深度也不能关。
        assert_eq!(support("kimi-k2.7-code"), EffortSupport::Fixed);
    }

    #[test]
    fn the_grok_models_that_cannot_be_tuned_say_so() {
        assert_eq!(
            support(GROK_46).levels(),
            &[
                ReasoningEffort::Low,
                ReasoningEffort::Medium,
                ReasoningEffort::High,
                ReasoningEffort::XHigh,
            ]
        );
        assert_eq!(support("grok-build-0.1"), EffortSupport::Fixed);
    }
}
