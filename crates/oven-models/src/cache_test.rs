use super::*;
use crate::{ModelMetadata, Models};
use oven_llm::ProviderName;

#[test]
fn attempts_are_shared_even_if_the_download_failed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("models.json");
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    assert!(reserve(&path, now).unwrap());
    assert!(!path.exists());
    assert!(!reserve(&path, now + Duration::from_secs(3599)).unwrap());
    assert!(reserve(&path, now + MIN_INTERVAL).unwrap());
}

#[test]
fn recent_snapshot_prevents_requests_without_a_stamp() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("models.json");
    persist(&path, SAMPLE).unwrap();
    let saved = fs::metadata(&path).unwrap().modified().unwrap();
    assert!(!reserve(&path, saved).unwrap());
    assert!(reserve(&path, saved + MIN_INTERVAL).unwrap());
}

#[test]
fn simultaneous_openers_share_one_reservation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("models.json");
    let now = SystemTime::now();
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|_| scope.spawn(|| reserve(&path, now).unwrap()))
            .collect();
        assert_eq!(
            handles
                .into_iter()
                .map(|h| h.join().unwrap())
                .filter(|b| *b)
                .count(),
            1
        );
    });
}

const SAMPLE: &[u8] = br#"{
    "xiaomi":{"models":{
        "mimo-a":{"id":"mimo-a","limit":{"context":12345,"output":500},
            "tool_call":false,"modalities":{"input":["text","image"]}},
        "mimo-b":{"id":"mimo-b","limit":{"context":34567}},
        "bad":{"id":"bad","limit":{"context":3,"output":4}}
    }},
    "deepseek":{"models":{"deepseek-v4-flash":{"id":"deepseek-v4-flash",
        "limit":{"context":999999},"tool_call":false}}}
}"#;

#[test]
fn invalid_updates_leave_last_good_cache_intact() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cache/models.json");
    assert!(read(&path).is_err());
    persist(&path, SAMPLE).unwrap();
    for bad in ["{}", "invalid", r#"{"vendor":{"models":{"broken":{}}}}"#] {
        assert!(persist(&path, bad.as_bytes()).is_err());
    }
    let cache = read(&path).unwrap();
    let model = cache.metadata("MiMo", "mimo-a").unwrap();
    assert_eq!(model.context_window, Some(12345));
    assert_eq!(model.max_output_tokens, Some(500));
    assert_eq!(model.supports_vision, Some(true));
    assert_eq!(model.supports_tools, Some(false));
    assert!(cache.metadata("xiaomi", "bad").is_none());
    fs::write(&path, b"{").unwrap();
    assert!(read(&path).is_err());
}

#[test]
fn suggestions_do_not_register_unselected_models() {
    let cache = models_dev::parse(SAMPLE).unwrap();
    let provider = ProviderName::from("mimo");
    assert_eq!(cache.suggestions(&provider, "MO-B"), ["mimo-b"]);
    let entries = cache.overrides(&provider, "mimo-a", &Default::default(), &Models::new());
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id, "mimo-a");
    assert_eq!(entries[0].context_window, 12345);
}

#[test]
fn explicit_fields_win_and_missing_fields_keep_preset_values() {
    let cache = models_dev::parse(SAMPLE).unwrap();
    let provider = ProviderName::DeepSeek;
    let id = "deepseek-v4-flash";
    let preset = provider
        .known_models()
        .into_iter()
        .find(|m| m.id == id)
        .unwrap();
    let defaults = ModelMetadata {
        supports_tools: Some(true),
        ..Default::default()
    };
    let user = ModelMetadata {
        context_window: Some(876543),
        ..Default::default()
    };
    let remote = cache.overrides(&provider, id, &Default::default(), &Models::new());
    assert_eq!(remote[0].context_window, 999999);
    assert!(!remote[0].capabilities.supports_tools);
    let entries = cache.overrides(&provider, id, &defaults, &Models::from([(id.into(), user)]));
    assert_eq!(entries[0].context_window, 876543);
    assert!(entries[0].capabilities.supports_tools);
    assert_eq!(entries[0].max_output_tokens, preset.max_output_tokens);
    assert_eq!(entries[0].pricing, preset.pricing);
    assert_eq!(entries[0].protocols, preset.protocols);
    assert!(
        Catalog::default()
            .suggestions(&provider, "")
            .contains(&id.to_owned())
    );
}

#[test]
fn search_uses_persisted_endpoints_and_preserves_gateway_ids() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cache.json");
    persist(&path,br#"{"gateway":{"name":"Sample Gateway","api":"https://example.com/v1","npm":"@ai-sdk/openai-compatible","models":{"lab/chat":{"id":"lab/chat","limit":{"context":8192}}}}}"#).unwrap();
    let cache = read(&path).unwrap();
    let provider = oven_llm::ProviderName::from("gateway");
    assert_eq!(cache.choices(&[], ""), Catalog::default().choices(&[], ""));
    assert_eq!(
        cache.choices(&[], "sample"),
        std::slice::from_ref(&provider)
    );
    assert_eq!(
        cache.connection(&provider).endpoint,
        Some("https://example.com/v1")
    );
    assert_eq!(cache.suggestions(&provider, "chat"), ["lab/chat"]);
    let models = cache.overrides(&provider, "lab/chat", &Default::default(), &Models::new());
    assert_eq!(models[0].slug(), "gateway/lab/chat");
    assert_eq!(models[0].context_window, 8192);
}

#[test]
fn legacy_cache_preserves_models_and_reconstructs_providers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("legacy.json");
    fs::write(&path, br#"{"local":{"chat":{"context_window":8192}}}"#).unwrap();
    let catalog = read(&path).unwrap();
    assert_eq!(catalog.provider("local").unwrap().name, "local");
    assert_eq!(
        catalog.metadata("local", "chat").unwrap().context_window,
        Some(8192)
    );
}

#[test]
fn oversized_cache_is_rejected_even_with_a_valid_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("oversized.json");
    persist(&path, SAMPLE).unwrap();
    File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(MAX_BYTES as u64 + 1)
        .unwrap();
    assert_eq!(read(&path).err().unwrap().to_string(), TOO_LARGE);
}
