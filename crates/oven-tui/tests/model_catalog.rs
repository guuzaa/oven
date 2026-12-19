//! Isolate the process-wide model snapshot from other UI tests.
use oven_app::config::{AppConfig, ProviderConfig, ProviderSelection};
use std::time::Duration;

#[tokio::test]
async fn fresh_desktop_cache_updates_an_open_session_without_downloading() {
    let root = tempdir::TempDir::new("oven-tui-catalog").unwrap();
    let provider = ProviderConfig {
        name: Some("fixture".into()),
        model: Some("chat".into()),
        api_key: Some("unused".into()),
        base_url: Some("http://127.0.0.1:1/v1".into()),
        ..Default::default()
    };
    let app = oven_app::AppBuilder::new(root.path())
        .with_trace_mode(oven_app::trace::TraceMode::Quiet)
        .with_config(AppConfig {
            active_provider: ProviderSelection {
                name: "fixture".into(),
            },
            providers: [("fixture".into(), provider)].into_iter().collect(),
            ..Default::default()
        })
        .await
        .open()
        .await
        .unwrap();
    let mut state = app.watch_state();
    let cache = root.path().join("models-v1.json");
    std::fs::write(&cache, r#"{"fixture":{"chat":{"context_window":45678,"max_output_tokens":2048,"supports_vision":false}}}"#).unwrap();
    assert!(oven_models::refresh(cache.clone()).await.unwrap());
    tokio::time::timeout(
        Duration::from_secs(3),
        state.wait_for(|s| s.levels.context_window == Some(45678)),
    )
    .await
    .unwrap()
    .unwrap();
    let metadata = app.model_metadata("fixture/chat").unwrap();
    assert_eq!(metadata.max_output_tokens, Some(2048));
    assert_eq!(metadata.supports_vision, Some(false));
    assert!(!oven_models::refresh(cache).await.unwrap());
    app.shutdown().await;
}
