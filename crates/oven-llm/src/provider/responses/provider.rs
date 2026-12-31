use secrecy::SecretString;
use serde::Serializer;

use super::decoder::{self, StreamDecoder};
use super::encoder;
use super::types::{ResponseEvent, ResponseObject};
use crate::ProviderName;
use crate::domain::{CallOptions, Request, Response, StreamEvent};
use crate::provider::transport::{Frame, HttpProvider, Protocol};
use crate::provider::vendor::Channels;
use crate::provider::{DEEPSEEK_BASE_URL, GROK_BASE_URL, ProviderError, ProviderKind};

/// OpenAI Responses API 协议的通用 `Provider` 实现。
///
/// 通过 `base_url` 区分具体服务商（DeepSeek / Grok / OpenAI 官方等），wire
/// 格式（`types.rs`/`encoder.rs`/`decoder.rs`）在这些服务商之间完全共享。
pub type ResponsesProvider = HttpProvider<Responses>;
pub struct Responses;

impl ResponsesProvider {
    /// 通过 `ProviderName` 派发构造。已知的 Responses API 服务商会自动填入
    /// 对应的 `base_url` 与模型元数据；对其他服务商，请改用 [`Self::with_base_url`]
    /// 或 [`Self::with_models`]。
    ///
    /// 没有 Responses API 预设的服务商（`Anthropic` / `Moonshot` / `Zhipu` /
    /// `Custom`）返回 [`ProviderError::UnsupportedProvider`] 而不是 panic：
    /// 调用方按 `ProviderName` 批量建厂时必须能逐个处理失败。
    pub fn new(
        provider_name: ProviderName,
        api_key: impl Into<SecretString>,
    ) -> Result<Self, ProviderError> {
        Self::checked_preset(provider_name, api_key)
    }

    /// DeepSeek 预设：`base_url = https://api.deepseek.com`，目录含
    /// `deepseek-v4-flash`（官方文档注明 `deepseek-v4-pro` 暂不支持
    /// Responses API）。
    pub fn deepseek(api_key: impl Into<SecretString>) -> Self {
        Self::preset(DEEPSEEK_BASE_URL, ProviderName::DeepSeek, api_key)
    }

    /// Grok（xAI）预设：`base_url = https://api.x.ai/v1`，目录含
    /// `grok-build-0.1`。
    pub fn grok(api_key: impl Into<SecretString>) -> Self {
        Self::preset(GROK_BASE_URL, ProviderName::Grok, api_key)
    }
}

impl Protocol for Responses {
    const KIND: ProviderKind = ProviderKind::Responses;
    const PATH: &'static str = "responses";
    const EARLY_EOF: &'static str = "stream ended before response.completed";
    type WireResponse = ResponseObject;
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
        encoder::EncodeError::InvalidContent(error.to_string()).into()
    }

    fn decode_error(error: serde_json::Error) -> ProviderError {
        decoder::DecodeError::Json(error).into()
    }

    fn decode(wire: ResponseObject) -> Result<Response, ProviderError> {
        Ok(decoder::decode_response(wire)?)
    }

    fn response_title(wire: &ResponseObject) -> Option<&str> {
        wire.title.as_ref()?.as_str()
    }

    fn decode_data(decoder: &mut StreamDecoder, data: &str) -> Result<Frame, ProviderError> {
        if data.trim().is_empty() {
            return Ok(Frame {
                title: None,
                events: vec![],
                terminal: false,
            });
        }
        let event: ResponseEvent = serde_json::from_str(data).map_err(Self::decode_error)?;
        Ok(Frame {
            title: match &event {
                ResponseEvent::ResponseCompleted { response } => {
                    Self::response_title(response).map(str::to_owned)
                }
                _ => None,
            },
            events: decoder.decode_event(event)?,
            terminal: decoder.is_awaiting_done(),
        })
    }

    fn finish(decoder: &mut StreamDecoder) -> Result<Vec<StreamEvent>, ProviderError> {
        Ok(decoder.finish()?)
    }
}

#[cfg(test)]
mod tests {
    use super::super::testdata::{assert_deepseek_response, deepseek_sse};
    use super::*;
    use crate::provider::Provider;
    use crate::provider::transport::test_support::{
        api_key, assert_complete_error, assert_endpoint, assert_models, assert_preset,
        assert_provider_options, assert_stream_rate_limit, assert_unsupported, example_provider,
        interrupted_stream, mock_api, received_body, request_body, sample_request, sse,
        successful_stream,
    };

    use crate::domain::message::ContentBlock;
    use crate::domain::reasoning::ReasoningEffort;
    use serde_json::json;
    use wiremock::ResponseTemplate;

    fn sample_options() -> CallOptions {
        CallOptions::new("deepseek-v4-flash")
    }

    // --- constructors ---

    #[test]
    fn new_dispatches_openai() {
        let provider = ResponsesProvider::new(ProviderName::OpenAI, api_key("k")).unwrap();
        assert_preset(provider, ProviderName::OpenAI);
    }

    #[test]
    fn new_dispatches_deepseek() {
        let provider = ResponsesProvider::new(ProviderName::DeepSeek, api_key("k")).unwrap();
        assert_preset(provider, ProviderName::DeepSeek);
    }

    #[test]
    fn new_dispatches_grok() {
        let provider = ResponsesProvider::new(ProviderName::Grok, api_key("k")).unwrap();
        assert_preset(provider, ProviderName::Grok);
    }

    #[test]
    fn new_rejects_anthropic_without_panicking() {
        assert_unsupported(
            ResponsesProvider::new(ProviderName::Anthropic, api_key("k")),
            ProviderKind::Responses,
            "Anthropic",
        );
    }

    #[test]
    fn new_rejects_custom_without_panicking() {
        assert_unsupported(
            ResponsesProvider::new(ProviderName::Custom("example".into()), api_key("k")),
            ProviderKind::Responses,
            "example",
        );
    }

    #[test]
    fn with_base_url_sets_fields() {
        assert_preset(
            example_provider::<Responses>(),
            ProviderName::Custom("example".into()),
        );
    }

    #[test]
    fn request_headers_and_endpoint() {
        assert_endpoint::<Responses>("responses");
    }

    // --- build_body + provider_options ---

    #[test]
    fn a_request_sends_the_reasoning_field() {
        let provider = example_provider::<Responses>();
        let options = sample_options().reasoning_effort(ReasoningEffort::High);
        let body = request_body(&provider, &options);
        assert_eq!(body["reasoning"]["effort"], "high");
    }

    #[test]
    fn an_unset_effort_sends_no_reasoning_field() {
        let provider = example_provider::<Responses>();
        let body = request_body(&provider, &sample_options());
        assert!(body.get("reasoning").is_none());
    }

    #[test]
    fn build_body_with_empty_provider_options_has_no_extra_fields() {
        let provider = example_provider::<Responses>();
        let body = request_body(&provider, &sample_options());
        let object = body.as_object().unwrap();
        assert_eq!(object["model"], "deepseek-v4-flash");
        assert!(object.get("text").is_none());
    }

    #[test]
    fn provider_options_reach_the_wire() {
        assert_provider_options::<Responses>(sample_options());
    }

    #[test]
    fn reasoning_summary_preserves_the_level_and_explicit_effort_wins() {
        let provider = ResponsesProvider::openai(api_key("k"));
        let opts =
            CallOptions::new("openai/gpt-5.2").reasoning_effort(crate::ReasoningEffort::High);
        let summary = opts
            .clone()
            .provider_option("reasoning", json!({"summary":"auto"}));
        assert_eq!(
            request_body(&provider, &summary)["reasoning"],
            json!({"effort":"high","summary":"auto"})
        );
        let low = opts.provider_option("reasoning", json!({"effort":"low"}));
        assert_eq!(request_body(&provider, &low)["reasoning"]["effort"], "low");
    }

    #[test]
    fn build_body_provider_options_can_add_text_format() {
        let provider = example_provider::<Responses>();
        let options = sample_options().provider_option(
            "text".to_string(),
            json!({"format": {"type": "json_object"}}),
        );
        let body = request_body(&provider, &options);
        assert_eq!(body["text"]["format"]["type"], "json_object");
    }

    // --- status code mapping ---

    #[tokio::test]
    async fn complete_maps_401_to_auth_error() {
        assert_complete_error::<Responses>("/responses", &sample_options(), 401).await;
    }

    #[tokio::test]
    async fn complete_maps_429_to_rate_limit_error() {
        assert_complete_error::<Responses>("/responses", &sample_options(), 429).await;
    }

    #[tokio::test]
    async fn complete_maps_500_to_api_error() {
        assert_complete_error::<Responses>("/responses", &sample_options(), 500).await;
    }

    // --- complete（非流式）---

    #[tokio::test]
    async fn complete_decodes_full_response() {
        let (mock_server, provider) = mock_api::<Responses>(
            "/responses",
            ResponseTemplate::new(200).set_body_json(json!({
                "id": "resp_1",
                "model": "deepseek-v4-flash",
                "status": "completed",
                "error": null,
                "incomplete_details": null,
                "output": [
                    {
                        "type": "reasoning",
                        "id": "rs_1",
                        "summary": [{"type": "summary_text", "text": "let me think"}]
                    },
                    {
                        "type": "message",
                        "id": "msg_1",
                        "role": "assistant",
                        "content": [{"type": "output_text", "text": "hi"}]
                    }
                ],
                "usage": {
                    "input_tokens": 10,
                    "output_tokens": 5,
                    "input_tokens_details": {"cached_tokens": 7},
                    "output_tokens_details": {"reasoning_tokens": 3}
                }
            })),
        )
        .await;
        let response = provider
            .complete(&sample_request(), &sample_options())
            .await
            .unwrap();
        assert_eq!(response.id, "resp_1");
        assert_eq!(response.model, "deepseek-v4-flash");
        assert_eq!(response.content.len(), 2);
        assert!(
            matches!(&response.content[0], ContentBlock::Thinking { thinking } if thinking == "let me think")
        );
        assert_eq!(response.expect_text(1), "hi");
        assert_eq!(
            response.stop_reason,
            Some(crate::domain::StopReason::EndTurn)
        );
        assert_eq!(
            response.usage,
            Some(crate::domain::Usage::counts(10, 5, Some(7), 3))
        );

        let sent_body = received_body(&mock_server, false).await;
        assert_eq!(sent_body["model"], "deepseek-v4-flash");
    }

    #[tokio::test]
    async fn complete_decodes_failed_response_as_error() {
        let (_server, provider) = mock_api::<Responses>(
            "/responses",
            ResponseTemplate::new(200).set_body_json(json!({
                "id": "resp_1",
                "model": "deepseek-v4-flash",
                "status": "failed",
                "error": {"code": "server_error", "message": "boom", "param": null},
                "output": []
            })),
        )
        .await;
        let err = provider
            .complete(&sample_request(), &sample_options())
            .await
            .unwrap_err();
        match err {
            ProviderError::ResponsesDecode(decoder::DecodeError::Failed { message }) => {
                assert_eq!(message, "boom");
            }
            other => panic!("expected ResponsesDecode(Failed), got {other:?}"),
        }
    }

    // --- stream（SSE）---

    #[tokio::test]
    async fn stream_decodes_deepseek_responses_end_to_end() {
        let (mock_server, provider) =
            mock_api::<Responses>("/responses", sse(deepseek_sse())).await;
        let response = successful_stream(&provider, &sample_options()).await;
        assert_deepseek_response(&response);
        received_body(&mock_server, true).await;
    }

    #[tokio::test]
    async fn stream_yields_error_when_connection_ends_before_terminal_event() {
        let sse_body = concat!(
            "event: response.created\n",
            "data: {\"type\":\"response.created\",\"response\":{\"id\":\"r1\",\"model\":\"m1\",\"output\":[]}}\n\n",
            "event: response.output_item.added\n",
            "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"m1\",\"role\":\"assistant\",\"content\":[]}}\n\n",
            "event: response.output_text.delta\n",
            "data: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"hi\"}\n\n"
        );
        let (_server, provider) = mock_api::<Responses>("/responses", sse(sse_body)).await;
        match interrupted_stream(&provider, &sample_options()).await {
            ProviderError::Stream(err) => {
                assert_eq!(err.to_string(), "stream ended before response.completed");
            }
            other => panic!("expected Stream error, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn stream_maps_error_status_codes() {
        assert_stream_rate_limit::<Responses>("/responses", &sample_options()).await;
    }

    // --- list_models ---

    #[tokio::test]
    async fn list_models_returns_minimal_model_info() {
        assert_models::<Responses>(["deepseek-v4-flash", "deepseek-v4-pro"]).await;
    }
}
