use reqwest::header::HeaderMap;
use secrecy::SecretString;
use serde::Serialize;

use super::decoder::{self, StreamDecoder};
use super::encoder;
use super::types::{ResponseEvent, ResponseObject};
use crate::ProviderName;
use crate::domain::{CallOptions, Request, Response, StreamEvent};
use crate::provider::catalog;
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
        match &provider_name {
            ProviderName::OpenAI => Ok(Self::openai(api_key)),
            ProviderName::DeepSeek => Ok(Self::deepseek(api_key)),
            ProviderName::Grok => Ok(Self::grok(api_key)),
            ProviderName::Anthropic
            | ProviderName::Moonshot
            | ProviderName::Zhipu
            | ProviderName::MiniMax
            | ProviderName::Custom(_) => Err(ProviderError::UnsupportedProvider {
                kind: ProviderKind::Responses,
                name: provider_name,
            }),
        }
    }

    /// DeepSeek 预设：`base_url = https://api.deepseek.com`，目录含
    /// `deepseek-v4-flash`（官方文档注明 `deepseek-v4-pro` 暂不支持
    /// Responses API）。
    pub fn deepseek(api_key: impl Into<SecretString>) -> Self {
        Self::with_models(
            DEEPSEEK_BASE_URL,
            ProviderName::DeepSeek,
            api_key,
            catalog::models_for(&ProviderName::DeepSeek, ProviderKind::Responses),
            HeaderMap::new(),
        )
    }

    /// Grok（xAI）预设：`base_url = https://api.x.ai/v1`，目录含
    /// `grok-build-0.1`。
    pub fn grok(api_key: impl Into<SecretString>) -> Self {
        Self::with_models(
            GROK_BASE_URL,
            ProviderName::Grok,
            api_key,
            catalog::models_for(&ProviderName::Grok, ProviderKind::Responses),
            HeaderMap::new(),
        )
    }
}

impl Protocol for Responses {
    const KIND: ProviderKind = ProviderKind::Responses;
    const PATH: &'static str = "responses";
    const EARLY_EOF: &'static str = "stream ended before response.completed";
    type WireResponse = ResponseObject;
    type Decoder = StreamDecoder;

    fn encode(
        req: &Request,
        options: &CallOptions,
        reasoning: Channels,
        stream: bool,
    ) -> Result<impl Serialize, ProviderError> {
        Ok(encoder::encode_request(req, options, reasoning, stream)?)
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

    fn decode_data(decoder: &mut StreamDecoder, data: &str) -> Result<Frame, ProviderError> {
        if data.trim().is_empty() {
            return Ok(Frame {
                events: vec![],
                terminal: false,
            });
        }
        let event: ResponseEvent = serde_json::from_str(data).map_err(Self::decode_error)?;
        Ok(Frame {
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
    use super::super::testdata::deepseek_sse;
    use super::*;
    use crate::provider::ModelInfo;
    use crate::provider::Provider;
    use crate::provider::transport::test_support::{api_key, sample_request, sent_body, wire_body};
    use futures::StreamExt;

    use crate::domain::message::ContentBlock;
    use crate::domain::reasoning::ReasoningEffort;
    use crate::domain::stream::StreamCollector;
    use crate::provider::http;
    use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderName, HeaderValue};
    use serde_json::json;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn deepseek_models() -> Vec<ModelInfo> {
        catalog::models_for(&ProviderName::DeepSeek, ProviderKind::Responses)
    }

    fn grok_models() -> Vec<ModelInfo> {
        catalog::models_for(&ProviderName::Grok, ProviderKind::Responses)
    }

    fn sample_options() -> CallOptions {
        CallOptions::new("deepseek-v4-flash")
    }

    // --- constructors ---

    #[test]
    fn new_dispatches_openai() {
        let provider = ResponsesProvider::new(ProviderName::OpenAI, api_key("k")).unwrap();
        assert_eq!(provider.endpoint.base_url, "https://api.openai.com/v1");
        assert_eq!(provider.endpoint.provider_name, ProviderName::OpenAI);
        assert!(provider.known_models().is_empty());
    }

    #[test]
    fn new_dispatches_deepseek() {
        let provider = ResponsesProvider::new(ProviderName::DeepSeek, api_key("k")).unwrap();
        assert_eq!(provider.endpoint.base_url, "https://api.deepseek.com");
        assert_eq!(provider.endpoint.provider_name, ProviderName::DeepSeek);
        assert_eq!(provider.known_models().len(), deepseek_models().len());
    }

    #[test]
    fn new_dispatches_grok() {
        let provider = ResponsesProvider::new(ProviderName::Grok, api_key("k")).unwrap();
        assert_eq!(provider.endpoint.base_url, "https://api.x.ai/v1");
        assert_eq!(provider.endpoint.provider_name, ProviderName::Grok);
        assert_eq!(provider.known_models().len(), grok_models().len());
    }

    #[test]
    fn new_rejects_anthropic_without_panicking() {
        let err = ResponsesProvider::new(ProviderName::Anthropic, api_key("k"))
            .err()
            .expect("Anthropic has no Responses API preset");
        assert!(matches!(
            err,
            ProviderError::UnsupportedProvider {
                kind: ProviderKind::Responses,
                ..
            }
        ));
        assert!(
            err.to_string().contains("Anthropic"),
            "{err} should name the provider"
        );
    }

    #[test]
    fn new_rejects_custom_without_panicking() {
        let err = ResponsesProvider::new(ProviderName::Custom("example".into()), api_key("k"))
            .err()
            .expect("Custom has no Responses API preset");
        assert!(matches!(
            err,
            ProviderError::UnsupportedProvider {
                kind: ProviderKind::Responses,
                ..
            }
        ));
        assert!(
            err.to_string().contains("example"),
            "{err} should name the provider"
        );
    }

    #[test]
    fn with_base_url_sets_fields() {
        let provider = ResponsesProvider::with_base_url(
            "https://example.com",
            ProviderName::Custom("example".into()),
            api_key("k"),
        );
        assert_eq!(provider.endpoint.base_url, "https://example.com");
        assert_eq!(
            provider.endpoint.provider_name,
            ProviderName::Custom("example".into())
        );
        assert!(provider.known_models().is_empty());
    }

    // --- build_headers / endpoint ---

    #[test]
    fn build_headers_includes_authorization_and_content_type() {
        let provider = ResponsesProvider::with_base_url(
            "https://example.com",
            ProviderName::Custom("example".into()),
            api_key("secret-token"),
        );
        let headers =
            http::build_headers(&provider.endpoint.api_key, &provider.endpoint.extra_headers);
        assert_eq!(headers.get(AUTHORIZATION).unwrap(), "Bearer secret-token");
        assert_eq!(headers.get(CONTENT_TYPE).unwrap(), "application/json");
    }

    #[test]
    fn build_headers_merges_extra_headers() {
        let mut extra = HeaderMap::new();
        extra.insert(
            HeaderName::from_static("x-custom"),
            HeaderValue::from_static("value"),
        );
        let provider = ResponsesProvider::with_models(
            "https://example.com",
            ProviderName::Custom("example".into()),
            api_key("k"),
            Vec::new(),
            extra,
        );
        let headers =
            http::build_headers(&provider.endpoint.api_key, &provider.endpoint.extra_headers);
        assert_eq!(headers.get("x-custom").unwrap(), "value");
    }

    #[test]
    fn endpoint_joins_base_url() {
        let provider = ResponsesProvider::with_base_url(
            "https://example.com",
            ProviderName::Custom("example".into()),
            api_key("k"),
        );
        assert_eq!(
            http::endpoint(&provider.endpoint.base_url, "responses"),
            "https://example.com/responses"
        );
    }

    #[test]
    fn endpoint_handles_trailing_and_leading_slashes() {
        let provider = ResponsesProvider::with_base_url(
            "https://example.com/",
            ProviderName::Custom("example".into()),
            api_key("k"),
        );
        assert_eq!(
            http::endpoint(&provider.endpoint.base_url, "/responses"),
            "https://example.com/responses"
        );
    }

    // --- build_body + provider_options ---

    #[test]
    fn a_request_sends_the_reasoning_field() {
        let provider = ResponsesProvider::with_base_url(
            "https://example.com",
            ProviderName::Custom("example".into()),
            api_key("k"),
        );
        let req = sample_request();
        let options = sample_options().reasoning_effort(ReasoningEffort::High);
        let body = wire_body(&provider, &req, &options);
        assert_eq!(body["reasoning"]["effort"], "high");
    }

    #[test]
    fn an_unset_effort_sends_no_reasoning_field() {
        let provider = ResponsesProvider::with_base_url(
            "https://example.com",
            ProviderName::Custom("example".into()),
            api_key("k"),
        );
        let req = sample_request();
        let body = wire_body(&provider, &req, &sample_options());
        assert!(body.get("reasoning").is_none());
    }

    #[test]
    fn build_body_with_empty_provider_options_has_no_extra_fields() {
        let provider = ResponsesProvider::with_base_url(
            "https://example.com",
            ProviderName::Custom("example".into()),
            api_key("k"),
        );
        let req = sample_request();
        let body = wire_body(&provider, &req, &sample_options());
        let object = body.as_object().unwrap();
        assert_eq!(object["model"], "deepseek-v4-flash");
        assert!(object.get("text").is_none());
    }

    #[test]
    fn sent_bytes_equal_the_merged_body_when_nothing_is_merged() {
        let provider = ResponsesProvider::with_base_url(
            "https://example.com",
            ProviderName::Custom("example".into()),
            api_key("k"),
        );
        let req = sample_request();
        let options = sample_options();
        assert_eq!(
            sent_body(&provider, &req, &options),
            wire_body(&provider, &req, &options)
        );
    }

    #[test]
    fn sent_bytes_carry_provider_options() {
        let provider = ResponsesProvider::with_base_url(
            "https://example.com",
            ProviderName::Custom("example".into()),
            api_key("k"),
        );
        let req = sample_request();
        let options = sample_options()
            .temperature(0.5)
            .provider_option("temperature", json!(0.9))
            .provider_option("top_k", json!(40));
        let body = sent_body(&provider, &req, &options);
        assert_eq!(body["temperature"], 0.9);
        assert_eq!(body["top_k"], 40);
        assert_eq!(body, wire_body(&provider, &req, &options));
    }

    #[test]
    fn build_body_merges_provider_options() {
        let provider = ResponsesProvider::with_base_url(
            "https://example.com",
            ProviderName::Custom("example".into()),
            api_key("k"),
        );
        let req = sample_request();
        let options = sample_options().provider_option("top_k", json!(40));
        let body = wire_body(&provider, &req, &options);
        assert_eq!(body["top_k"], 40);
    }

    #[test]
    fn build_body_provider_options_override_standard_field() {
        let provider = ResponsesProvider::with_base_url(
            "https://example.com",
            ProviderName::Custom("example".into()),
            api_key("k"),
        );
        let req = sample_request();
        let options = sample_options()
            .temperature(0.5)
            .provider_option("temperature", json!(1.5));
        let body = wire_body(&provider, &req, &options);
        assert_eq!(body["temperature"], 1.5);
    }

    #[test]
    fn build_body_provider_options_can_add_text_format() {
        let provider = ResponsesProvider::with_base_url(
            "https://example.com",
            ProviderName::Custom("example".into()),
            api_key("k"),
        );
        let req = sample_request();
        let options = sample_options().provider_option(
            "text".to_string(),
            json!({"format": {"type": "json_object"}}),
        );
        let body = wire_body(&provider, &req, &options);
        assert_eq!(body["text"]["format"]["type"], "json_object");
    }

    // --- status code mapping ---

    #[tokio::test]
    async fn complete_maps_401_to_auth_error() {
        let mock_server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/responses"))
            .respond_with(ResponseTemplate::new(401).set_body_string("bad key"))
            .mount(&mock_server)
            .await;

        let provider = ResponsesProvider::with_base_url(
            mock_server.uri(),
            ProviderName::Custom("example".into()),
            api_key("k"),
        );
        let err = provider
            .complete(&sample_request(), &sample_options())
            .await
            .unwrap_err();
        match err {
            ProviderError::Auth(body) => assert_eq!(body, "bad key"),
            other => panic!("expected Auth error, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn complete_maps_429_to_rate_limit_error() {
        let mock_server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/responses"))
            .respond_with(ResponseTemplate::new(429))
            .mount(&mock_server)
            .await;

        let provider = ResponsesProvider::with_base_url(
            mock_server.uri(),
            ProviderName::Custom("example".into()),
            api_key("k"),
        );
        let err = provider
            .complete(&sample_request(), &sample_options())
            .await
            .unwrap_err();
        match err {
            ProviderError::RateLimit {
                retry_after_ms,
                body,
            } => {
                assert_eq!(retry_after_ms, None);
                assert_eq!(body, "Too Many Requests");
            }
            other => panic!("expected RateLimit error, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn complete_maps_500_to_api_error() {
        let mock_server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/responses"))
            .respond_with(ResponseTemplate::new(500).set_body_string("boom"))
            .mount(&mock_server)
            .await;

        let provider = ResponsesProvider::with_base_url(
            mock_server.uri(),
            ProviderName::Custom("example".into()),
            api_key("k"),
        );
        let err = provider
            .complete(&sample_request(), &sample_options())
            .await
            .unwrap_err();
        match err {
            ProviderError::Api { status, body } => {
                assert_eq!(status, 500);
                assert_eq!(body, "boom");
            }
            other => panic!("expected Api error, got {other:?}"),
        }
    }

    // --- complete（非流式）---

    #[tokio::test]
    async fn complete_decodes_full_response() {
        let mock_server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/responses"))
            .and(header("authorization", "Bearer k"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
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
            })))
            .mount(&mock_server)
            .await;

        let provider = ResponsesProvider::with_base_url(
            mock_server.uri(),
            ProviderName::Custom("example".into()),
            api_key("k"),
        );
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
        assert!(matches!(&response.content[1], ContentBlock::Text { text } if text == "hi"));
        assert_eq!(
            response.stop_reason,
            Some(crate::domain::StopReason::EndTurn)
        );
        assert_eq!(
            response.usage,
            Some(crate::domain::Usage {
                input_tokens: 10,
                output_tokens: 5,
                cache_read_tokens: 7,
                reasoning_tokens: 3,
            })
        );

        let requests = mock_server.received_requests().await.unwrap();
        let sent_body: serde_json::Value = requests[0].body_json().unwrap();
        assert_eq!(sent_body["stream"], false);
        assert_eq!(sent_body["model"], "deepseek-v4-flash");
    }

    #[tokio::test]
    async fn complete_decodes_failed_response_as_error() {
        let mock_server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/responses"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "resp_1",
                "model": "deepseek-v4-flash",
                "status": "failed",
                "error": {"code": "server_error", "message": "boom", "param": null},
                "output": []
            })))
            .mount(&mock_server)
            .await;

        let provider = ResponsesProvider::with_base_url(
            mock_server.uri(),
            ProviderName::Custom("example".into()),
            api_key("k"),
        );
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
        let mock_server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/responses"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("content-type", "text/event-stream")
                    .set_body_string(deepseek_sse()),
            )
            .mount(&mock_server)
            .await;

        let provider = ResponsesProvider::with_base_url(
            mock_server.uri(),
            ProviderName::Custom("example".into()),
            api_key("k"),
        );
        let mut event_stream = provider
            .stream(&sample_request(), &sample_options())
            .await
            .unwrap();

        let mut collector = StreamCollector::new();
        let mut saw_message_stop = false;
        while let Some(event) = event_stream.next().await {
            match event {
                Ok(stream_event) => {
                    if matches!(stream_event, StreamEvent::MessageStop) {
                        saw_message_stop = true;
                    }
                    collector.push(&stream_event);
                }
                Err(err) => panic!("unexpected stream error: {err:?}"),
            }
        }

        assert!(saw_message_stop);
        let response = collector.finish().unwrap();
        assert_eq!(response.id, "be91d05d-ff00-4efb-b63a-a1a96d13c7a8");
        assert_eq!(response.model, "deepseek-v4-flash");
        assert_eq!(
            response.stop_reason,
            Some(crate::domain::StopReason::ToolUse)
        );
        assert_eq!(response.content.len(), 2);
        assert!(matches!(
            &response.content[0],
            ContentBlock::Text { text } if text == "I'll check the weather in Hangzhou, Zhejiang for you."
        ));
        assert!(matches!(
            &response.content[1],
            ContentBlock::ToolUse(call) if call.name() == "get_weather" && call.input() == &json!({})
        ));

        let requests = mock_server.received_requests().await.unwrap();
        let sent_body: serde_json::Value = requests[0].body_json().unwrap();
        assert_eq!(sent_body["stream"], true);
    }

    #[tokio::test]
    async fn stream_yields_error_when_connection_ends_before_terminal_event() {
        let mock_server = MockServer::start().await;
        let sse_body = concat!(
            "event: response.created\n",
            "data: {\"type\":\"response.created\",\"response\":{\"id\":\"r1\",\"model\":\"m1\",\"output\":[]}}\n\n",
            "event: response.output_item.added\n",
            "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"m1\",\"role\":\"assistant\",\"content\":[]}}\n\n",
            "event: response.output_text.delta\n",
            "data: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"hi\"}\n\n"
        );
        Mock::given(method("POST"))
            .and(path("/responses"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("content-type", "text/event-stream")
                    .set_body_string(sse_body),
            )
            .mount(&mock_server)
            .await;

        let provider = ResponsesProvider::with_base_url(
            mock_server.uri(),
            ProviderName::Custom("example".into()),
            api_key("k"),
        );
        let mut event_stream = provider
            .stream(&sample_request(), &sample_options())
            .await
            .unwrap();
        let mut events = Vec::new();
        while let Some(event) = event_stream.next().await {
            events.push(event);
        }

        let last = events.last().unwrap();
        match last {
            Err(ProviderError::Stream(err)) => {
                assert_eq!(err.to_string(), "stream ended before response.completed");
            }
            other => panic!("expected Stream error, got {other:?}"),
        }
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, Ok(StreamEvent::MessageStop)))
        );
    }

    #[tokio::test]
    async fn stream_maps_error_status_codes() {
        let mock_server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/responses"))
            .respond_with(ResponseTemplate::new(429))
            .mount(&mock_server)
            .await;

        let provider = ResponsesProvider::with_base_url(
            mock_server.uri(),
            ProviderName::Custom("example".into()),
            api_key("k"),
        );
        let result = provider.stream(&sample_request(), &sample_options()).await;
        match result {
            Err(ProviderError::RateLimit { .. }) => {}
            Err(other) => panic!("expected RateLimit error, got {other:?}"),
            Ok(_) => panic!("expected an error, got Ok"),
        }
    }

    // --- list_models ---

    #[tokio::test]
    async fn list_models_returns_minimal_model_info() {
        let mock_server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/models"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": [
                    { "id": "deepseek-v4-flash", "object": "model" },
                    { "id": "deepseek-v4-pro", "object": "model" }
                ]
            })))
            .mount(&mock_server)
            .await;

        let provider = ResponsesProvider::with_base_url(
            mock_server.uri(),
            ProviderName::Custom("example".into()),
            api_key("k"),
        );
        let models = provider.list_models().await.unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].id, "deepseek-v4-flash");
        assert_eq!(
            models[0],
            ModelInfo::minimal("deepseek-v4-flash", ProviderName::Custom("example".into()))
        );
        assert_eq!(models[1].id, "deepseek-v4-pro");
    }
}
