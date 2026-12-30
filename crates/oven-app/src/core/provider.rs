use std::time::{Duration, Instant};

use oven_agent::{ModelCatalog, RouterHandle};
use oven_errors::{Code, Report};
use oven_llm::{
    CallOptions, ModelInfo, Provider, ProviderBuilder, ProviderName, Request, RetryPolicy, Router,
};

use crate::core::config::{AppConfig, ProviderConfig};
use crate::core::error::AppError;

/// The one-token request [`verify`] sends.
const VERIFY_PROMPT: &str = "ping";

pub(crate) fn build_router(config: &AppConfig) -> Result<Router, AppError> {
    let mut router = Router::new();
    router.with_retry_policy(
        RetryPolicy::new()
            .with_timeout(config.request_timeout())
            .with_retries(config.max_retries)
            .with_base_backoff(config.base_backoff()),
    );
    let mut last_err = None;
    let mut registered = 0usize;
    for provider in config.registerable_providers() {
        match build_client(provider) {
            Ok(client) => {
                router.register(client);
                registered += 1;
            }
            Err(e) => last_err = Some(e),
        }
    }
    if registered == 0 {
        return Err(last_err.unwrap_or_else(|| {
            Report::new(
                Code::CredentialMissing,
                "no API key for any provider; set OVEN_API_KEY or run `oven model add --activate`",
            )
            .into()
        }));
    }
    Ok(router)
}

pub(crate) fn build_interactive_router(config: &AppConfig) -> Result<Router, AppError> {
    if config.needs_setup() {
        return Ok(Router::new());
    }
    build_router(config)
}

pub(crate) fn build_client(provider: &ProviderConfig) -> Result<Box<dyn Provider>, AppError> {
    build_client_with(provider, &provider.effective_api_key())
}

/// Models `oven-llm` ships for this provider's vendor. The static catalog
/// needs neither a credential nor a client.
pub fn provider_catalog(provider: &ProviderConfig) -> Vec<ModelInfo> {
    provider.effective_provider_name().known_models()
}

/// The models the app's shared router can serve, read live so a `/setup`
/// swap is picked up. Subagent model validation reads the same router.
pub(crate) struct RouterCatalog(RouterHandle);

impl RouterCatalog {
    pub(crate) fn new(router: RouterHandle) -> Self {
        Self(router)
    }
}

impl ModelCatalog for RouterCatalog {
    fn models(&self) -> Vec<ModelInfo> {
        self.0.load().known_models()
    }
}

/// Models the endpoint reports on `GET /models`. Unlike the static catalog
/// this needs a real credential, so a failure is the caller's to report.
pub async fn provider_models(
    provider: &ProviderConfig,
    timeout: Duration,
) -> Result<Vec<ModelInfo>, AppError> {
    let client = build_client(provider)?;
    tokio::time::timeout(timeout, client.list_models())
        .await
        .map_err(|_| {
            Report::new(
                Code::RequestTimeout,
                format!("no model list within {}s", timeout.as_secs()),
            )
        })?
        .map_err(AppError::from)
}

/// Prove an endpoint, key and model id work together: one token through a
/// freshly built client, so `model add` can fail before it saves a config.
pub async fn verify(provider: &ProviderConfig, timeout: Duration) -> Result<Duration, AppError> {
    let client = build_client(provider)?;
    let request = Request::builder().prompt(VERIFY_PROMPT).build();
    let options = CallOptions::new(provider.effective_model()).max_tokens(1);
    let started = Instant::now();
    tokio::time::timeout(timeout, client.complete(&request, &options))
        .await
        .map_err(|_| {
            Report::new(
                Code::RequestTimeout,
                format!("no response within {}s", timeout.as_secs()),
            )
        })??;
    Ok(started.elapsed())
}

fn build_client_with(
    provider: &ProviderConfig,
    api_key: &str,
) -> Result<Box<dyn Provider>, AppError> {
    let provider_name = provider.effective_provider_name();
    let base_url = provider.effective_base_url();
    let model = provider.effective_model();

    match &provider_name {
        ProviderName::Anthropic if base_url.is_none() => {
            let detail = format!(
                "model '{model}' needs an OpenAI-compatible proxy; set OVEN_BASE_URL or provider.base_url"
            );
            return Err(Report::new(Code::ModelUnavailable, detail).into());
        }
        ProviderName::Custom(_) if base_url.is_none() => {
            let detail = format!(
                "unknown provider for model '{model}'; set provider.base_url or OVEN_BASE_URL to use an OpenAI-compatible endpoint"
            );
            return Err(Report::new(Code::ModelUnavailable, detail).into());
        }
        _ => {}
    }
    if base_url.is_none() && api_key.is_empty() {
        return Err(AppError::Reported(Report::new(
            Code::CredentialMissing,
            format!(
                "no API key for model '{model}'; set the matching API key env var or provider.api_key"
            ),
        )));
    }

    let mut builder = match provider.protocol {
        Some(kind) => ProviderBuilder::new(kind),
        None => ProviderBuilder::provider(),
    };
    let mut models = oven_models::snapshot().overrides(
        &provider_name,
        oven_llm::ModelId::from(model.as_str()).wire_id(),
        &provider.metadata,
        &provider.models,
    );
    for (id, support) in &provider.discovered {
        if let Some(info) = models.iter_mut().find(|m| &m.id == id) {
            if provider.metadata.reasoning.is_none()
                && provider
                    .models
                    .get(id)
                    .is_none_or(|m| m.reasoning.is_none())
            {
                info.effort_support = support.clone();
            }
        } else {
            let mut info =
                ModelInfo::declared(id, provider_name.clone()).with_effort_support(support.clone());
            provider.metadata.apply_to(&mut info);
            models.push(info);
        }
    }
    builder = builder.known_models(models);
    builder = builder.provider_name(provider_name).api_key(api_key);
    if let Some(u) = &base_url {
        builder = builder.base_url(u);
    }
    let client = oven_host::environment::http(reqwest::Client::builder())
        .build()
        .map_err(|e| AppError::Reported(Report::new(Code::ServiceUnreachable, e.to_string())))?;
    Ok(builder.http_client(client).build()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::ModelMetadata;
    use std::collections::BTreeMap;

    use oven_llm::{ModelId, RouterError};

    #[tokio::test]
    async fn plan_and_metered_presets_reach_their_own_chat_completions_paths() {
        use oven_models::CONNECTION_PRESETS;
        use serde_json::json;
        use wiremock::matchers::{body_partial_json, header, method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        for preset in CONNECTION_PRESETS {
            let mut provider = ProviderConfig {
                name: Some(preset.slug.to_owned()),
                api_key: Some(format!("test-{}", preset.slug)),
                ..Default::default()
            };
            provider.apply_name_presets();
            assert_eq!(provider.base_url.as_deref(), Some(preset.endpoint));
            let url = reqwest::Url::parse(preset.endpoint).unwrap();
            assert_eq!(url.scheme(), "https");
            // Replace only the origin. The production client must append exactly
            // one protocol path and strip the local provider prefix from the ID.
            provider.base_url = Some(format!("{}{}", server.uri(), url.path()));
            let expected = match preset.slug {
                "zhipu-coding" | "zai-coding" => "/api/coding/paas/v4/chat/completions",
                "zai" => "/api/paas/v4/chat/completions",
                "bailian-coding" => "/v1/chat/completions",
                "bailian" | "bailian-token" => "/compatible-mode/v1/chat/completions",
                "volcengine-coding" => "/api/coding/v3/chat/completions",
                "volcengine" => "/api/v3/chat/completions",
                other => panic!("missing protocol expectation for {other}"),
            };
            Mock::given(method("POST"))
                .and(path(expected))
                .and(header("authorization", format!("Bearer test-{}", preset.slug)))
                .and(body_partial_json(json!({"model": preset.model})))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "id": "mock", "model": preset.model, "object": "chat.completion",
                    "choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}]
                })))
                .expect(1)
                .mount(&server)
                .await;
            verify(&provider, Duration::from_secs(5)).await.unwrap();
        }
        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), CONNECTION_PRESETS.len());
        for request in requests {
            assert!(
                request
                    .body_json::<serde_json::Value>()
                    .unwrap()
                    .get("title")
                    .is_none()
            );
        }
    }

    #[test]
    fn user_controls_win_over_discovery_and_survive_toml() {
        use oven_llm::{EffortSupport, ReasoningEffort};
        let config: ProviderConfig = toml::from_str(
            r#"
            name = "proxy"
            base_url = "http://localhost:9999/v1"
            api_key = "dummy"
            model = "main"
            reasoning = "toggle"
            [models.main]
            reasoning = ["high", "none", "low", "high"]
            [models.budget]
            reasoning = { min = 128, max = 8000 }
        "#,
        )
        .unwrap();
        let mut config: ProviderConfig =
            toml::from_str(&toml::to_string(&config).unwrap()).unwrap();
        config.name = Some("proxy".into());
        config
            .discovered
            .insert("main".into(), EffortSupport::Fixed);
        config
            .discovered
            .insert("other".into(), EffortSupport::Unsupported);
        let client = build_client(&config).unwrap();
        let support = |id: &str| {
            client
                .resolve_model(&ModelId::from(id))
                .unwrap()
                .effort_support
                .clone()
        };
        assert_eq!(
            support("proxy/main").levels(),
            &[
                ReasoningEffort::Off,
                ReasoningEffort::Low,
                ReasoningEffort::High
            ]
        );
        assert_eq!(support("proxy/other"), EffortSupport::Toggle);
        assert_eq!(
            support("proxy/budget"),
            EffortSupport::Budget {
                min: 128,
                max: 8000
            }
        );
        for invalid in ["[]", "['none']", "{ min = 128, max = 10 }", "'bogus'"] {
            assert!(toml::from_str::<ProviderConfig>(&format!("reasoning = {invalid}")).is_err());
        }
    }

    fn declared<const N: usize>(
        entries: [(&str, ModelMetadata); N],
    ) -> BTreeMap<String, ModelMetadata> {
        entries
            .into_iter()
            .map(|(id, metadata)| (id.to_owned(), metadata))
            .collect()
    }

    #[test]
    fn interactive_router_is_empty_without_key() {
        let cfg = AppConfig::default();
        if !cfg.needs_setup() {
            return;
        }
        let router = build_interactive_router(&cfg).unwrap();
        assert!(matches!(
            router.provider(&ModelId::from("anything")),
            Err(RouterError::NoProviderRegistered)
        ));
    }

    #[test]
    fn configured_model_params_resolve_via_provider() {
        let provider = ProviderConfig {
            name: Some("myproxy".into()),
            base_url: Some("https://example.com/v1".into()),
            api_key: Some("k".into()),
            model: Some("my-model".into()),
            models: declared([(
                "my-model",
                ModelMetadata {
                    context_window: Some(200_000),
                    ..Default::default()
                },
            )]),
            ..Default::default()
        };
        let client = build_client(&provider).unwrap();
        let info = client
            .resolve_model(&ModelId::from("my-model"))
            .expect("configured model should resolve");
        assert_eq!(info.context_window, 200_000);
    }

    #[test]
    fn configured_model_params_override_preset_catalog() {
        let provider = ProviderConfig {
            name: Some("deepseek".into()),
            api_key: Some("k".into()),
            models: declared([(
                "deepseek-v4-flash",
                ModelMetadata {
                    context_window: Some(42_000),
                    ..Default::default()
                },
            )]),
            ..Default::default()
        };
        let client = build_client(&provider).unwrap();
        let info = client
            .resolve_model(&ModelId::from("deepseek-v4-flash"))
            .expect("preset model should resolve");
        assert_eq!(info.context_window, 42_000);
    }

    #[test]
    fn declared_model_defaults_to_supported_capabilities() {
        let provider = ProviderConfig {
            name: Some("stepfun".into()),
            base_url: Some("https://api.stepfun.com/v1".into()),
            api_key: Some("k".into()),
            model: Some("step-5-preview".into()),
            models: declared([(
                "step-5-preview",
                ModelMetadata {
                    context_window: Some(1_000_000),
                    ..Default::default()
                },
            )]),
            ..Default::default()
        };
        let client = build_client(&provider).unwrap();
        let info = client
            .resolve_model(&ModelId::from("step-5-preview"))
            .expect("declared model should resolve");
        assert!(info.capabilities.supports_system_prompt);
        assert!(info.capabilities.supports_tools);
        assert!(info.capabilities.supports_streaming);
        assert!(info.capabilities.supports_vision);
        assert_eq!(info.max_output_tokens, 0);
    }

    #[test]
    fn declared_model_limits_and_capabilities_are_configurable() {
        let provider = ProviderConfig {
            name: Some("myproxy".into()),
            base_url: Some("https://example.com/v1".into()),
            api_key: Some("k".into()),
            model: Some("my-model".into()),
            models: declared([(
                "my-model",
                ModelMetadata {
                    max_output_tokens: Some(8192),
                    supports_vision: Some(false),
                    ..Default::default()
                },
            )]),
            ..Default::default()
        };
        let client = build_client(&provider).unwrap();
        let info = client
            .resolve_model(&ModelId::from("my-model"))
            .expect("declared model should resolve");
        assert_eq!(info.max_output_tokens, 8192);
        assert!(!info.capabilities.supports_vision);
        assert!(info.capabilities.supports_tools);
    }

    #[tokio::test]
    async fn discovery_and_verification_report_their_own_deadlines() {
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::any};
        let server = MockServer::start().await;
        let provider = ProviderConfig {
            name: Some("openai".into()),
            api_key: Some("test".into()),
            base_url: Some(server.uri()),
            model: Some("gpt-4o".into()),
            ..Default::default()
        };
        Mock::given(any()).respond_with(ResponseTemplate::new(200).set_body_json(
            serde_json::json!({"object":"list", "data":[{"id":"local-model","object":"model","created":1,"owned_by":"test"}]})
        )).mount(&server).await;
        let models = provider_models(&provider, Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id.as_str(), "local-model");
        server.reset().await;
        Mock::given(any())
            .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(5)))
            .mount(&server)
            .await;
        assert!(
            matches!(provider_models(&provider, Duration::ZERO).await, Err(AppError::Reported(e)) if e.code()==Code::RequestTimeout && e.to_string().contains("no model list"))
        );
        assert!(
            matches!(verify(&provider, Duration::ZERO).await, Err(AppError::Reported(e)) if e.code()==Code::RequestTimeout && e.to_string().contains("no response"))
        );
    }

    #[test]
    fn provider_metadata_reaches_the_built_client() {
        let config: AppConfig = toml::from_str(
            r#"
active = "myproxy"

[providers.myproxy]
base_url = "https://example.com/v1"
api_key = "k"
model = "shared"
context_window = 200000
supports_vision = false

[providers.myproxy.models.shared]
max_output_tokens = 4096
"#,
        )
        .unwrap();
        let provider = config.active_provider_config().unwrap();
        let client = build_client(provider).unwrap();
        let info = client
            .resolve_model(&ModelId::from("shared"))
            .expect("declared model should resolve");
        assert_eq!(info.context_window, 200_000);
        assert_eq!(info.max_output_tokens, 4096);
        assert!(!info.capabilities.supports_vision);
    }

    #[test]
    fn provider_catalog_reads_the_static_table_without_a_key() {
        let provider = ProviderConfig {
            name: Some("deepseek".into()),
            ..Default::default()
        };
        let ids: Vec<_> = provider_catalog(&provider)
            .into_iter()
            .map(|model| model.id)
            .collect();
        assert!(ids.iter().any(|id| id == "deepseek-v4-flash"), "{ids:?}");
    }

    #[test]
    fn provider_catalog_is_empty_for_a_custom_vendor() {
        let provider = ProviderConfig {
            name: Some("myproxy".into()),
            base_url: Some("https://example.com/v1".into()),
            ..Default::default()
        };
        assert!(provider_catalog(&provider).is_empty());
    }

    #[tokio::test]
    async fn verify_reports_an_unreachable_endpoint() {
        let provider = ProviderConfig {
            name: Some("offline".into()),
            base_url: Some("http://127.0.0.1:9/v1".into()),
            api_key: Some("k".into()),
            model: Some("m".into()),
            ..Default::default()
        };
        let error = verify(&provider, Duration::from_secs(5))
            .await
            .expect_err("a closed port must not pass verification");
        assert!(
            matches!(error, AppError::Reported(ref e) if e.code()==Code::ServiceUnreachable),
            "{error:?}"
        );
    }
}
