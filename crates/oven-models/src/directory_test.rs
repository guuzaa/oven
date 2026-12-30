use super::*;
use crate::{Billing, billing};

#[test]
fn plan_and_api_endpoints_are_distinct_and_never_inferred_for_proxies() {
    let catalog = Catalog::default();
    for slug in ["zhipu", "zai", "bailian", "volcengine"] {
        let api = ProviderName::from(slug);
        let plan = ProviderName::from(format!("{slug}-coding").as_str());
        let regular = catalog.connection(&api);
        let subscription = catalog.connection(&plan);
        assert_ne!(regular.endpoint, subscription.endpoint);
        assert_eq!(billing(&api, regular.endpoint), Some(Billing::Metered));
        assert_eq!(
            billing(&plan, subscription.endpoint),
            Some(Billing::CodingPlan)
        );
        assert_eq!(
            billing(&plan, Some("https://gateway.example/api/coding/v3")),
            None
        );
        assert_eq!(subscription.protocol, Some(ProviderKind::Completions));
        assert!(subscription.model.is_some());
    }
    assert_ne!(
        connection_preset("bailian-coding").unwrap().endpoint,
        connection_preset("bailian-token").unwrap().endpoint
    );
    assert_eq!(
        billing(&ProviderName::MiniMax, ProviderName::MiniMax.base_url()),
        None
    );
    assert_eq!(
        billing(
            &ProviderName::from("ollama"),
            Some("http://localhost:11434")
        ),
        None
    );
}

#[test]
fn short_list_works_offline_and_keeps_saved_providers() {
    let catalog = Catalog::default();
    let list = catalog.choices(&[], "");
    assert_eq!(list.len(), FEATURED.len() + CONNECTION_PRESETS.len());
    for slug in ["xiaomi", "google", "mistral"] {
        let connection = catalog.connection(&ProviderName::from(slug));
        assert!(connection.endpoint.unwrap().starts_with("https://"));
        assert!(connection.model.is_some());
        assert_eq!(connection.protocol, Some(ProviderKind::Completions));
    }
    assert_eq!(
        catalog
            .choices(&["xiaomi".into(), "local".into()], "")
            .len(),
        FEATURED.len() + CONNECTION_PRESETS.len() + 1
    );
    assert_eq!(catalog.choices(&[], "MiMo"), [ProviderName::from("xiaomi")]);
}

#[test]
fn featured_connections_ignore_remote_and_legacy_defaults() {
    let mut catalog = Catalog::default();
    for id in FEATURED
        .into_iter()
        .chain(CONNECTION_PRESETS.iter().map(|p| p.slug))
    {
        let provider = ProviderName::from(id);
        let expected = featured_connection(&provider).unwrap();
        let remote =
            serde_json::json!({"npm":"@ai-sdk/openai","api":"https://unrelated.example/v1"});
        let parsed = ProviderPreset::from_entry(id, &remote);
        assert_eq!(parsed.protocol, expected.protocol, "{id}");
        assert_eq!(parsed.endpoint.as_deref(), expected.endpoint, "{id}");
        catalog.providers.insert(
            id.into(),
            ProviderPreset {
                name: id.to_owned(),
                endpoint: Some("https://old.example/v1".into()),
                protocol: Some(ProviderKind::Responses),
            },
        );
        assert_eq!(catalog.connection(&provider), expected, "{id}");
    }
    let proxy = catalog.connection(&ProviderName::Anthropic);
    assert_eq!(proxy.endpoint, None);
    assert_eq!(proxy.protocol, None);
}

#[test]
fn reject_unusable_endpoints_and_unsupported_adapters() {
    for url in [
        "https://example.com/${ACCOUNT}/v1",
        "http://example.com",
        "https://u:p@example.com",
    ] {
        let entry = serde_json::json!({"npm":"@ai-sdk/openai-compatible","api":url});
        assert!(
            ProviderPreset::from_entry("sample", &entry)
                .endpoint
                .is_none()
        );
    }
    assert!(
        ProviderPreset::from_entry(
            "sample",
            &serde_json::json!({"npm":"@ai-sdk/anthropic","api":"https://example.com"})
        )
        .endpoint
        .is_none()
    );
}
