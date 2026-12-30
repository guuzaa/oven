//! Subscription and metered endpoints are separate accounts, even for one vendor.
//! These presets are only suggestions when creating a connection.

use oven_llm::ProviderName;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Billing {
    CodingPlan,
    Metered,
}

#[derive(Debug)]
pub struct ConnectionPreset {
    pub slug: &'static str,
    pub name: &'static str,
    pub endpoint: &'static str,
    pub model: &'static str,
    pub billing: Billing,
}

pub const CONNECTION_PRESETS: &[ConnectionPreset] = &[
    ConnectionPreset {
        slug: "zhipu-coding",
        name: "Zhipu · GLM",
        endpoint: "https://open.bigmodel.cn/api/coding/paas/v4",
        model: "glm-5.4",
        billing: Billing::CodingPlan,
    },
    ConnectionPreset {
        slug: "zai-coding",
        name: "Z.AI · GLM",
        endpoint: "https://api.z.ai/api/coding/paas/v4",
        model: "glm-5.4",
        billing: Billing::CodingPlan,
    },
    ConnectionPreset {
        slug: "bailian-coding",
        name: "Alibaba · Bailian",
        endpoint: "https://coding.dashscope.aliyuncs.com/v1",
        model: "qwen3.7-plus",
        billing: Billing::CodingPlan,
    },
    ConnectionPreset {
        slug: "bailian-token",
        name: "Alibaba · Token Plan",
        endpoint: "https://token-plan.cn-beijing.maas.aliyuncs.com/compatible-mode/v1",
        model: "qwen3.8-flash",
        billing: Billing::CodingPlan,
    },
    ConnectionPreset {
        slug: "volcengine-coding",
        name: "Volcengine · Ark",
        endpoint: "https://ark.cn-beijing.volces.com/api/coding/v3",
        model: "ark-code-latest",
        billing: Billing::CodingPlan,
    },
    ConnectionPreset {
        slug: "zai",
        name: "Z.AI · GLM",
        endpoint: "https://api.z.ai/api/paas/v4",
        model: "glm-5.4",
        billing: Billing::Metered,
    },
    ConnectionPreset {
        slug: "bailian",
        name: "Alibaba · Bailian",
        endpoint: "https://dashscope.aliyuncs.com/compatible-mode/v1",
        model: "qwen3.8-flash",
        billing: Billing::Metered,
    },
    ConnectionPreset {
        slug: "volcengine",
        name: "Volcengine · Ark",
        endpoint: "https://ark.cn-beijing.volces.com/api/v3",
        model: "doubao-seed-2-2-turbo-261215",
        billing: Billing::Metered,
    },
];

pub fn connection_preset(slug: &str) -> Option<&'static ConnectionPreset> {
    CONNECTION_PRESETS.iter().find(|p| p.slug == slug)
}

/// A user-supplied URL can be a proxy. Never infer its billing from a hostname fragment.
pub fn billing(provider: &ProviderName, endpoint: Option<&str>) -> Option<Billing> {
    let url = endpoint?.trim_end_matches('/');
    if let Some(preset) = CONNECTION_PRESETS.iter().find(|p| p.endpoint == url) {
        return Some(preset.billing.clone());
    }
    // MiniMax accepts both M Plan and metered credentials at its default URL.
    if *provider == ProviderName::MiniMax {
        return None;
    }
    if matches!(provider, ProviderName::Custom(_))
        && !matches!(provider.slug(), "xiaomi" | "mistral" | "google")
    {
        return None;
    }
    let standard = super::directory::featured_connection(provider)?.endpoint?;
    (url == standard).then_some(Billing::Metered)
}
