//! 厂商画像：推理方言与各厂商的能力默认值。
//!
//! 厂商知识跟着厂商走：这里是"谁家的模型支持哪些档位、wire 上用哪条通道
//! 说话"的唯一出处，模型目录只登记例外。

pub mod capability;
mod deepseek;
mod glm;
pub(crate) mod minimax;
pub(crate) mod moonshot;
mod openai;
mod resolve;
pub(crate) mod xai;

pub use capability::EffortSupport;
pub use resolve::{Channels, ResolvedReasoning, channels, clamp_level};

use crate::ProviderKind;
use crate::ProviderName;

/// 推理方言：wire 上用哪条通道说话。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    /// 档位通道：`reasoning_effort`（Completions）/ `reasoning.effort`（Responses）。
    Level,
    /// 开关通道：`thinking.type`（GLM 类，只有开/关）。
    Toggle,
    /// 两条都发：自定义服务与代理的兜底，让上游各取所需。
    Both,
}

/// 一个厂商在某个协议下的画像。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VendorProfile {
    /// wire 协议。
    pub protocol: ProviderKind,
    /// 推理方言。
    pub dialect: Dialect,
}

impl VendorProfile {
    /// 该厂商在给定协议下的画像。协议由调用方选定，方言由厂商决定。
    pub fn for_protocol(provider: &ProviderName, protocol: ProviderKind) -> Self {
        Self {
            protocol,
            dialect: dialect_for(provider),
        }
    }
}

/// 该厂商的推理方言。
pub fn dialect_for(provider: &ProviderName) -> Dialect {
    match provider {
        ProviderName::OpenAI => openai::DIALECT,
        ProviderName::DeepSeek => deepseek::DIALECT,
        ProviderName::Moonshot => moonshot::DIALECT,
        ProviderName::Zhipu => glm::DIALECT,
        ProviderName::Grok => xai::DIALECT,
        ProviderName::MiniMax => minimax::DIALECT,
        ProviderName::Anthropic | ProviderName::Custom(_) => Dialect::Both,
    }
}

/// Match families only within their own provider. A proxy may reuse any ID.
pub fn model_support(provider: &ProviderName, id: &str) -> EffortSupport {
    use crate::ReasoningEffort::{High, Low, Medium, Off, XHigh};
    use std::borrow::Cow;
    let id = crate::ModelId::without_variant(id);
    let family = |name: &str| {
        id == name
            || id
                .strip_prefix(name)
                .is_some_and(|suffix| suffix.starts_with('-'))
    };
    match provider {
        ProviderName::Moonshot if family("kimi-k2.6") => moonshot::K2_6,
        ProviderName::Moonshot if family("kimi-k2.7-code") => moonshot::K2_7_CODE,
        ProviderName::MiniMax if family("MiniMax-M3") => EffortSupport::Toggle,
        ProviderName::Grok if id.ends_with("-non-reasoning") => EffortSupport::Unsupported,
        ProviderName::Grok if family("grok-4.3") => {
            EffortSupport::Levels(Cow::Borrowed(&[Off, Low, Medium, High, XHigh]))
        }
        ProviderName::Grok if family("grok-build-0.1") || id.ends_with("-reasoning") => {
            EffortSupport::Fixed
        }
        ProviderName::OpenAI => openai::support(id),
        _ => capabilities_for(provider),
    }
}

/// 该厂商的模型默认支持哪些档位。
pub fn capabilities_for(provider: &ProviderName) -> EffortSupport {
    match provider {
        ProviderName::OpenAI => openai::CAPABILITIES,
        ProviderName::DeepSeek => deepseek::CAPABILITIES,
        ProviderName::Moonshot => moonshot::CAPABILITIES,
        ProviderName::Zhipu => glm::CAPABILITIES,
        ProviderName::Grok => xai::CAPABILITIES,
        ProviderName::MiniMax => minimax::CAPABILITIES,
        ProviderName::Anthropic | ProviderName::Custom(_) => EffortSupport::Unknown,
    }
}

/// 该厂商每次请求都要带的额外字段。
pub fn extra_fields(provider: &ProviderName) -> Vec<(&'static str, serde_json::Value)> {
    match provider {
        ProviderName::MiniMax => minimax::extra_fields(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_families_match_dated_snapshots_but_do_not_leak_to_proxies() {
        use crate::ReasoningEffort::{Max, Medium, Off, XHigh};
        assert_eq!(
            model_support(&ProviderName::OpenAI, "gpt-4o"),
            EffortSupport::Unsupported
        );
        assert!(
            model_support(&ProviderName::OpenAI, "gpt-5.2-2025-12-11")
                .levels()
                .contains(&XHigh)
        );
        assert!(
            model_support(&ProviderName::OpenAI, "gpt-5.6-terra")
                .levels()
                .contains(&Max)
        );
        assert_eq!(
            model_support(&ProviderName::Custom("proxy".into()), "gpt-5.2"),
            EffortSupport::Unknown
        );
        assert_eq!(
            model_support(&ProviderName::Moonshot, "kimi-k2.6-preview"),
            EffortSupport::Toggle
        );
        assert_eq!(
            EffortSupport::Toggle
                .resolve("zhipu/glm", Some(Off))
                .effective,
            Some(Off)
        );
        assert_eq!(
            model_support(&ProviderName::DeepSeek, "deepseek-v4-flash")
                .resolve("deepseek/deepseek-v4-flash", Some(Medium))
                .effective,
            Some(crate::ReasoningEffort::High)
        );
    }

    #[test]
    fn zhipu_speaks_the_thinking_switch() {
        assert_eq!(dialect_for(&ProviderName::Zhipu), Dialect::Toggle);
    }

    #[test]
    fn openai_family_speaks_the_level_channel() {
        assert_eq!(dialect_for(&ProviderName::OpenAI), Dialect::Level);
        assert_eq!(dialect_for(&ProviderName::DeepSeek), Dialect::Level);
        assert_eq!(dialect_for(&ProviderName::Grok), Dialect::Level);
    }

    #[test]
    fn moonshot_speaks_the_level_channel() {
        assert_eq!(dialect_for(&ProviderName::Moonshot), Dialect::Level);
    }

    #[test]
    fn custom_services_send_both_channels() {
        assert_eq!(
            dialect_for(&ProviderName::Custom("proxy".into())),
            Dialect::Both
        );
    }

    #[test]
    fn a_profile_carries_the_protocol_it_was_built_for() {
        let profile = VendorProfile::for_protocol(&ProviderName::Zhipu, ProviderKind::Completions);
        assert_eq!(profile.protocol, ProviderKind::Completions);
        assert_eq!(profile.dialect, Dialect::Toggle);
    }
}
