use secrecy::SecretString;
use serde::Serializer;

use super::decoder::{self, StreamDecoder};
use super::encoder;
use super::types::{ChatCompletionChunk, ChatCompletionResponse};
use crate::ProviderName;
use crate::domain::{CallOptions, Request, Response, StreamEvent};
use crate::provider::transport::{Frame, HttpProvider, Protocol};
use crate::provider::vendor::Channels;
use crate::provider::{
    DEEPSEEK_BASE_URL, MINIMAX_BASE_URL, MOONSHOT_BASE_URL, ProviderError, ProviderKind,
    ZHIPU_BASE_URL,
};

/// OpenAI Chat Completions 兼容协议的通用 `Provider` 实现。
///
/// 通过 `base_url` 区分具体服务商（DeepSeek / Moonshot / 智谱 / OpenAI 官方
/// 等）。
pub type CompletionsProvider = HttpProvider<Completions>;
pub struct Completions<const LLAMA: bool = false>;
pub(crate) type LlamaCppProvider = HttpProvider<Completions<true>>;

impl CompletionsProvider {
    /// 通过 `ProviderName` 派发构造。已知的 OpenAI 兼容服务商会自动填入对应的
    /// `base_url` 与模型元数据；对 `Custom` 或尚不支持的服务商，请改用
    /// [`Self::with_base_url`] 或 [`Self::with_models`]。
    ///
    /// 没有 Completions 预设的服务商（`Anthropic` / `Grok` / `Custom`）返回
    /// [`ProviderError::UnsupportedProvider`] 而不是 panic：调用方按
    /// `ProviderName` 批量建厂时必须能逐个处理失败。
    pub fn new(
        provider_name: ProviderName,
        api_key: impl Into<SecretString>,
    ) -> Result<Self, ProviderError> {
        Self::checked_preset(provider_name, api_key)
    }

    /// DeepSeek 预设：`base_url = https://api.deepseek.com`。
    pub fn deepseek(api_key: impl Into<SecretString>) -> Self {
        Self::preset(DEEPSEEK_BASE_URL, ProviderName::DeepSeek, api_key)
    }

    /// Moonshot（Kimi）预设：`base_url = https://api.moonshot.cn/v1`。
    pub fn moonshot(api_key: impl Into<SecretString>) -> Self {
        Self::preset(MOONSHOT_BASE_URL, ProviderName::Moonshot, api_key)
    }

    /// 智谱 GLM 预设：`base_url = https://open.bigmodel.cn/api/paas/v4`。
    pub fn zhipu(api_key: impl Into<SecretString>) -> Self {
        Self::preset(ZHIPU_BASE_URL, ProviderName::Zhipu, api_key)
    }

    /// MiniMax 预设：`base_url = https://api.minimax.io/v1`（OpenAI 兼容面）。
    pub fn minimax(api_key: impl Into<SecretString>) -> Self {
        Self::preset(MINIMAX_BASE_URL, ProviderName::MiniMax, api_key)
    }
}

impl<const LLAMA: bool> Protocol for Completions<LLAMA> {
    const KIND: ProviderKind = if LLAMA {
        ProviderKind::LlamaCpp
    } else {
        ProviderKind::Completions
    };
    const PATH: &'static str = "chat/completions";
    const EARLY_EOF: &'static str = "stream ended before [DONE]";
    type WireResponse = ChatCompletionResponse;
    type Decoder = StreamDecoder;

    fn encode<S: Serializer<Error = serde_json::Error>>(
        req: &Request,
        options: &CallOptions,
        reasoning: Channels,
        stream: bool,
        serializer: S,
    ) -> Result<S::Ok, ProviderError> {
        Ok(encoder::serialize_request(
            req, options, reasoning, stream, serializer,
        )?)
    }

    fn encode_error(error: serde_json::Error) -> ProviderError {
        encoder::CompletionsEncodeError::InvalidContent(error.to_string()).into()
    }

    fn decode_error(error: serde_json::Error) -> ProviderError {
        decoder::CompletionsDecodeError::Json(error).into()
    }

    fn decode(wire: ChatCompletionResponse) -> Result<Response, ProviderError> {
        Ok(decoder::decode_response(wire)?)
    }

    fn response_title(wire: &ChatCompletionResponse) -> Option<&str> {
        wire.choices.first()?.message.title.as_ref()?.as_str()
    }

    fn decode_data(decoder: &mut StreamDecoder, data: &str) -> Result<Frame, ProviderError> {
        if data == "[DONE]" {
            return Ok(Frame {
                title: None,
                events: vec![],
                terminal: true,
            });
        }
        let chunk: ChatCompletionChunk = serde_json::from_str(data).map_err(Self::decode_error)?;
        Ok(Frame {
            title: chunk
                .choices
                .first()
                .and_then(|choice| choice.delta.title.as_ref()?.as_str().map(str::to_owned)),
            events: decoder.decode_chunk(chunk)?,
            terminal: false,
        })
    }

    fn finish(decoder: &mut StreamDecoder) -> Result<Vec<StreamEvent>, ProviderError> {
        Ok(decoder.finish()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::domain::reasoning::ReasoningEffort;
    use crate::domain::{StopReason, Usage};
    use crate::provider::Provider;
    use crate::provider::transport::test_support::{
        api_key, assert_complete_error, assert_endpoint, assert_known_models, assert_models,
        assert_preset, assert_provider_options, assert_stream_rate_limit, assert_unsupported,
        example_provider, interrupted_stream, mock_api, received_body, request_body,
        sample_request, sse, successful_stream,
    };
    use crate::provider::{ModelInfo, catalog};
    use reqwest::header::HeaderMap;

    use serde_json::json;
    use wiremock::ResponseTemplate;

    // --- constructors (Requirement 6.1, 6.2) ---

    #[test]
    fn new_sets_base_url_and_provider_name() {
        assert_preset(
            example_provider::<Completions>(),
            ProviderName::Custom("example".into()),
        );
    }

    #[test]
    fn deepseek_preset_has_correct_base_url_and_models() {
        let provider = CompletionsProvider::deepseek(api_key("k"));
        assert_preset(provider, ProviderName::DeepSeek);
    }

    #[test]
    fn moonshot_preset_has_correct_base_url_and_models() {
        let provider = CompletionsProvider::moonshot(api_key("k"));
        assert_preset(provider, ProviderName::Moonshot);
    }

    #[test]
    fn zhipu_preset_has_correct_base_url_and_models() {
        let provider = CompletionsProvider::zhipu(api_key("k"));
        assert_preset(provider, ProviderName::Zhipu);
    }

    #[test]
    fn openai_preset_has_correct_base_url_and_empty_models() {
        let provider = CompletionsProvider::openai(api_key("k"));
        assert_preset(provider, ProviderName::OpenAI);
    }

    // --- ProviderName dispatch (new) ---

    #[test]
    fn new_dispatches_openai() {
        let provider = CompletionsProvider::new(ProviderName::OpenAI, api_key("k")).unwrap();
        assert_preset(provider, ProviderName::OpenAI);
    }

    #[test]
    fn new_dispatches_deepseek() {
        let provider = CompletionsProvider::new(ProviderName::DeepSeek, api_key("k")).unwrap();
        assert_preset(provider, ProviderName::DeepSeek);
    }

    #[test]
    fn new_dispatches_moonshot() {
        let provider = CompletionsProvider::new(ProviderName::Moonshot, api_key("k")).unwrap();
        assert_preset(provider, ProviderName::Moonshot);
    }

    #[test]
    fn new_dispatches_zhipu() {
        let provider = CompletionsProvider::new(ProviderName::Zhipu, api_key("k")).unwrap();
        assert_preset(provider, ProviderName::Zhipu);
    }

    #[test]
    fn new_rejects_anthropic_without_panicking() {
        assert_unsupported(
            CompletionsProvider::new(ProviderName::Anthropic, api_key("k")),
            ProviderKind::Completions,
            "Anthropic",
        );
    }

    #[test]
    fn new_rejects_grok_without_panicking() {
        assert_unsupported(
            CompletionsProvider::new(ProviderName::Grok, api_key("k")),
            ProviderKind::Completions,
            "Grok",
        );
    }

    #[test]
    fn new_rejects_custom_without_panicking() {
        assert_unsupported(
            CompletionsProvider::new(ProviderName::Custom("example".into()), api_key("k")),
            ProviderKind::Completions,
            "example",
        );
    }

    #[test]
    fn request_headers_and_endpoint() {
        assert_endpoint::<Completions>("chat/completions");
    }

    // --- build_body (Requirement 7.1, 7.2, 7.3) ---

    #[test]
    fn build_body_with_empty_provider_options_has_no_extra_fields() {
        let provider = example_provider::<Completions>();
        let options = CallOptions::sample();
        let body = request_body(&provider, &options);
        let object = body.as_object().unwrap();
        assert!(!object.contains_key("top_k"));
        assert_eq!(object["model"], "gpt-4");
    }

    #[test]
    fn a_zhipu_request_sends_the_thinking_switch_only() {
        let provider = CompletionsProvider::zhipu(api_key("k"));
        let options = CallOptions::new("glm-5.3").reasoning_effort(ReasoningEffort::High);
        let body = request_body(&provider, &options);
        assert_eq!(body["thinking"]["type"], "enabled");
        assert!(body.get("reasoning_effort").is_none());
    }

    #[test]
    fn a_deepseek_request_sends_the_level_only() {
        let provider = CompletionsProvider::deepseek(api_key("k"));
        let options = CallOptions::new("deepseek-v4-flash").reasoning_effort(ReasoningEffort::High);
        let body = request_body(&provider, &options);
        assert_eq!(body["reasoning_effort"], "high");
        assert!(body.get("thinking").is_none());
    }

    #[test]
    fn token_budgets_use_the_output_limit_and_keep_explicit_controls() {
        let name = ProviderName::Custom("proxy".into());
        let model = ModelInfo::declared("model", name.clone()).with_effort_support(
            crate::EffortSupport::Budget {
                min: 128,
                max: 10000,
            },
        );
        let provider = CompletionsProvider::with_models(
            "https://example.com",
            name,
            api_key("k"),
            vec![model],
            HeaderMap::new(),
        );
        let options = CallOptions::new("proxy/model");
        for (effort, tokens) in [
            (ReasoningEffort::Medium, 2500),
            (ReasoningEffort::Max, 9500),
            (ReasoningEffort::Budget(32), 128),
            (ReasoningEffort::Budget(13000), 10000),
            (ReasoningEffort::Budget(2048), 2048),
        ] {
            let opts = options.clone().reasoning_effort(effort);
            let body = request_body(&provider, &opts);
            assert_eq!(body["thinking"]["budget_tokens"], tokens);
            assert_eq!(body["thinking"]["type"], "enabled");
            assert!(body.get("reasoning_effort").is_none());
        }
        let small = options
            .clone()
            .max_tokens(1024)
            .reasoning_effort(ReasoningEffort::Budget(2048));
        assert_eq!(
            request_body(&provider, &small)["thinking"]["budget_tokens"],
            1023
        );
        assert!(
            request_body(&provider, &options.clone().max_tokens(1))
                .get("thinking")
                .is_none()
        );
        let off = options.reasoning_effort(ReasoningEffort::Off);
        let body = request_body(&provider, &off);
        assert_eq!(body["thinking"]["type"], "disabled");
        assert!(body["thinking"].get("budget_tokens").is_none());
    }

    #[test]
    fn deepseek_maps_medium_to_high() {
        let provider = CompletionsProvider::deepseek(api_key("k"));
        let options =
            CallOptions::new("deepseek-v4-flash").reasoning_effort(ReasoningEffort::Medium);
        let body = request_body(&provider, &options);
        assert_eq!(body["reasoning_effort"], "high");
    }

    #[test]
    fn an_unset_effort_sends_no_reasoning_field() {
        let provider = CompletionsProvider::zhipu(api_key("k"));
        let options = CallOptions::new("glm-5.3");
        let body = request_body(&provider, &options);
        assert!(body.get("thinking").is_none());
        assert!(body.get("reasoning_effort").is_none());
    }

    #[test]
    fn provider_options_reach_the_wire() {
        assert_provider_options::<Completions>(CallOptions::sample());
    }

    #[test]
    fn sent_bytes_carry_the_vendor_fields() {
        let provider = CompletionsProvider::minimax(api_key("k"));
        let options = CallOptions::sample();
        let body = request_body(&provider, &options);
        assert_eq!(body["reasoning_split"], true);
    }

    #[test]
    fn a_minimax_switch_only_model_uses_the_switch() {
        let provider = CompletionsProvider::minimax(api_key("k"));
        let options = CallOptions::new("MiniMax-M3").reasoning_effort(ReasoningEffort::Off);
        let body = request_body(&provider, &options);
        assert_eq!(body["thinking"]["type"], "disabled");
        assert!(body.get("reasoning_effort").is_none());
    }

    #[test]
    fn a_minimax_level_model_uses_the_level() {
        let provider = CompletionsProvider::minimax(api_key("k"));
        let options =
            CallOptions::new("MiniMax-M3.1-Flash").reasoning_effort(ReasoningEffort::High);
        let body = request_body(&provider, &options);
        assert_eq!(body["reasoning_effort"], "high");
        assert!(body.get("thinking").is_none());
    }

    // --- status code mapping (Requirement 6.3, 6.4, 6.5) via wiremock ---

    #[tokio::test]
    async fn complete_maps_401_to_auth_error() {
        assert_complete_error::<Completions>("/chat/completions", &CallOptions::sample(), 401)
            .await;
    }

    #[tokio::test]
    async fn complete_maps_403_to_auth_error() {
        assert_complete_error::<Completions>("/chat/completions", &CallOptions::sample(), 403)
            .await;
    }

    #[tokio::test]
    async fn complete_maps_429_to_rate_limit_error() {
        assert_complete_error::<Completions>("/chat/completions", &CallOptions::sample(), 429)
            .await;
    }

    #[tokio::test]
    async fn complete_maps_other_non_2xx_to_api_error() {
        assert_complete_error::<Completions>("/chat/completions", &CallOptions::sample(), 500)
            .await;
    }

    // --- complete forces stream = false ---

    #[tokio::test]
    async fn complete_sends_stream_false_regardless_of_request() {
        let (mock_server, provider) = mock_api::<Completions>(
            "/chat/completions",
            ResponseTemplate::new(200).set_body_json(json!({
                "id": "chatcmpl-1",
                "model": "gpt-4",
                "choices": [{
                    "index": 0,
                    "message": { "role": "assistant", "content": "hi" },
                    "finish_reason": "stop"
                }]
            })),
        )
        .await;
        let req = sample_request();

        let response = provider
            .complete(&req, &CallOptions::sample())
            .await
            .unwrap();
        assert_eq!(response.id, "chatcmpl-1");

        received_body(&mock_server, false).await;
    }

    // --- known_models ---

    #[test]
    fn known_models_returns_configured_list() {
        let models = catalog::models_for(&ProviderName::DeepSeek, ProviderKind::Completions);
        let provider = CompletionsProvider::with_models(
            "https://example.com",
            ProviderName::DeepSeek,
            api_key("k"),
            models.clone(),
            HeaderMap::new(),
        );
        assert_known_models(&provider, models);
    }

    // --- list_models (Requirement 6.6) ---

    #[tokio::test]
    async fn list_models_returns_minimal_model_info() {
        assert_models::<Completions>(["gpt-4", "gpt-3.5-turbo"]).await;
    }

    #[tokio::test]
    async fn list_models_maps_error_status_codes() {
        let (_server, provider) = mock_api::<Completions>(
            "/models",
            ResponseTemplate::new(401).set_body_string("nope"),
        )
        .await;
        let err = provider.list_models().await.unwrap_err();
        assert!(matches!(err, ProviderError::Auth(_)));
    }

    // --- stream forces stream = true, terminates on [DONE] ---

    #[tokio::test]
    async fn stream_sends_stream_true_and_decodes_events_until_done() {
        let sse_body = concat!(
            "data: {\"id\":\"chatcmpl-1\",\"model\":\"gpt-4\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"},\"finish_reason\":null}]}\n\n",
            "data: {\"id\":\"chatcmpl-1\",\"model\":\"gpt-4\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let (mock_server, provider) =
            mock_api::<Completions>("/chat/completions", sse(sse_body)).await;
        let response = successful_stream(&provider, &CallOptions::sample()).await;
        assert_eq!(response.text(), "hi");
        received_body(&mock_server, true).await;
    }

    #[tokio::test]
    async fn stream_collects_usage_from_trailing_chunk() {
        let sse_body = concat!(
            "data: {\"id\":\"chatcmpl-1\",\"model\":\"gpt-4\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"},\"finish_reason\":null}]}\n\n",
            "data: {\"id\":\"chatcmpl-1\",\"model\":\"gpt-4\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: {\"id\":\"chatcmpl-1\",\"model\":\"gpt-4\",\"choices\":[],\"usage\":{\"prompt_tokens\":7,\"completion_tokens\":11,\"total_tokens\":18}}\n\n",
            "data: [DONE]\n\n"
        );
        let (_server, provider) = mock_api::<Completions>("/chat/completions", sse(sse_body)).await;
        let mut text = String::new();
        let response = crate::complete_streaming(
            &provider,
            &sample_request(),
            &CallOptions::sample(),
            |event| {
                if let Some(delta) = event.text_delta() {
                    text.push_str(delta);
                }
            },
        )
        .await
        .unwrap();
        assert_eq!(text, "hi");
        assert_eq!(response.text(), text);
        assert_eq!(response.stop_reason, Some(StopReason::EndTurn));
        assert_eq!(response.usage, Some(Usage::counts(7, 11, None, 0)));
    }

    #[tokio::test]
    async fn stream_yields_error_when_connection_ends_before_done() {
        let sse_body = "data: {\"id\":\"chatcmpl-1\",\"model\":\"gpt-4\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"},\"finish_reason\":null}]}\n\n";
        let (_server, provider) = mock_api::<Completions>("/chat/completions", sse(sse_body)).await;
        match interrupted_stream(&provider, &CallOptions::sample()).await {
            ProviderError::Stream(err) => {
                assert_eq!(err.to_string(), "stream ended before [DONE]");
            }
            other => panic!("expected Stream error, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn stream_yields_error_when_the_reply_ends_without_a_finish_reason() {
        let sse_body = concat!(
            "data: {\"id\":\"chatcmpl-1\",\"model\":\"gpt-4\",\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"thinking\"},\"finish_reason\":null}]}\n\n",
            "data: [DONE]\n\n"
        );
        let (_server, provider) = mock_api::<Completions>("/chat/completions", sse(sse_body)).await;
        match interrupted_stream(&provider, &CallOptions::sample()).await {
            ProviderError::CompletionsDecode(err) => {
                assert_eq!(err.to_string(), "stream ended before the model finished");
            }
            other => panic!("expected a decode error, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn stream_maps_error_status_codes() {
        assert_stream_rate_limit::<Completions>("/chat/completions", &CallOptions::sample()).await;
    }
}
