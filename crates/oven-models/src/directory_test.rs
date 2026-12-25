use super::*;
#[test]
fn short_list_works_offline_and_keeps_saved_providers() {
    let catalog = Catalog::default();
    let list = catalog.choices(&[], "");
    assert_eq!(list.len(), FEATURED.len());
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
        FEATURED.len() + 1
    );
    assert_eq!(catalog.choices(&[], "MiMo"), [ProviderName::from("xiaomi")]);
}

#[test]
fn featured_connections_ignore_remote_and_legacy_defaults() {
    let mut catalog = Catalog::default();
    for id in FEATURED {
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
