mod diagnostics;

use diagnostics::Diagnostics;
use std::marker::PhantomData;

use async_trait::async_trait;
use eventsource_stream::{EventStreamError, Eventsource};
use futures::{StreamExt, stream::BoxStream};
use reqwest::header::HeaderMap;
use secrecy::SecretString;
use serde::{Serializer, de::DeserializeOwned};
use serde_json::Value;

use super::{
    DEEPSEEK_BASE_URL, ModelInfo, OPENAI_BASE_URL, Provider, ProviderError, ProviderKind,
    ProviderName, Result, endpoint::Endpoint, vendor::Channels,
};
use crate::domain::{
    CallOptions, Message, ModelId, Request, Response, StreamCollectorError, StreamEvent,
};

pub struct HttpProvider<P> {
    pub(super) endpoint: Endpoint,
    protocol: PhantomData<P>,
}

pub(crate) trait Protocol: Send + Sync + 'static {
    const KIND: ProviderKind;
    const PATH: &'static str;
    const EARLY_EOF: &'static str;
    type WireResponse: DeserializeOwned;
    type Decoder: Default + Send;
    fn encode<S: Serializer<Error = serde_json::Error>>(
        req: &Request,
        options: &CallOptions,
        reasoning: Channels,
        stream: bool,
        serializer: S,
    ) -> Result<S::Ok>;
    fn encode_error(error: serde_json::Error) -> ProviderError;
    fn decode_error(error: serde_json::Error) -> ProviderError;
    fn decode(wire: Self::WireResponse) -> Result<Response>;
    fn response_title(_wire: &Self::WireResponse) -> Option<&str> {
        None
    }
    fn decode_data(decoder: &mut Self::Decoder, data: &str) -> Result<Frame>;
    fn finish(decoder: &mut Self::Decoder) -> Result<Vec<StreamEvent>>;
}

pub(crate) struct Frame {
    pub title: Option<String>,
    pub events: Vec<StreamEvent>,
    pub terminal: bool,
}

impl<P> HttpProvider<P> {
    /// 构造一个不带静态模型元数据、不带额外请求头的 provider（显式指定
    /// `base_url`，可用于 `Custom` 服务商）。
    pub fn with_base_url(
        base_url: impl Into<String>,
        provider_name: ProviderName,
        api_key: impl Into<SecretString>,
    ) -> Self {
        Self::with_models(
            base_url,
            provider_name,
            api_key,
            Vec::new(),
            HeaderMap::new(),
        )
    }

    /// 构造一个带静态模型元数据与额外请求头的 provider。
    ///
    /// `api_key` 接受 `SecretString`，也接受任何能转换为它的类型（例如
    /// `String` 或 `&str`）——内部始终以 `SecretString` 存储，drop 时零化。
    pub fn with_models(
        base_url: impl Into<String>,
        provider_name: ProviderName,
        api_key: impl Into<SecretString>,
        known_models: Vec<ModelInfo>,
        extra_headers: HeaderMap,
    ) -> Self {
        Self::with_client(
            base_url,
            provider_name,
            api_key,
            known_models,
            extra_headers,
            reqwest::Client::new(),
        )
    }

    pub(super) fn with_client(
        base_url: impl Into<String>,
        provider_name: ProviderName,
        api_key: impl Into<SecretString>,
        known_models: Vec<ModelInfo>,
        extra_headers: HeaderMap,
        client: reqwest::Client,
    ) -> Self {
        Self {
            protocol: PhantomData,
            endpoint: Endpoint::new(
                base_url,
                provider_name,
                api_key,
                known_models,
                extra_headers,
                client,
            ),
        }
    }

    /// OpenAI preset with dynamic model discovery.
    pub fn openai(api_key: impl Into<SecretString>) -> Self {
        Self::with_base_url(OPENAI_BASE_URL, ProviderName::OpenAI, api_key)
    }

    pub(crate) fn build_body(
        &self,
        req: &Request,
        options: &CallOptions,
        model: Option<&ModelInfo>,
        stream: bool,
    ) -> Result<Value>
    where
        P: Protocol,
    {
        let mut body = P::encode(
            req,
            options,
            self.endpoint.reasoning_channels(options, model, P::KIND)?,
            stream,
            serde_json::value::Serializer,
        )?;
        // Only Chat Completions accepts vendor extensions such as reasoning_split.
        if P::KIND == ProviderKind::Completions {
            body = Endpoint::merge_extra_fields(body, &self.endpoint.extra_fields());
        }
        if options.conversation_title.is_some() && self.supports_conversation_title() {
            body["title"] = serde_json::json!({"enabled": true});
        }
        Ok(Endpoint::merge_provider_options(
            body,
            &options.provider_options,
        ))
    }

    pub(crate) fn build_body_bytes(
        &self,
        req: &Request,
        options: &CallOptions,
        model: Option<&ModelInfo>,
        stream: bool,
    ) -> Result<Vec<u8>>
    where
        P: Protocol,
    {
        let mut body = Vec::with_capacity(Message::encoding_capacity(
            req.messages.iter().map(AsRef::as_ref),
        ));
        if options.conversation_title.is_none() && self.endpoint.sends_wire_as_is(options) {
            P::encode(
                req,
                options,
                self.endpoint.reasoning_channels(options, model, P::KIND)?,
                stream,
                &mut serde_json::Serializer::new(&mut body),
            )?;
        } else {
            serde_json::to_writer(&mut body, &self.build_body(req, options, model, stream)?)
                .map_err(P::encode_error)?;
        }
        Ok(body)
    }

    async fn send(
        &self,
        req: &Request,
        options: &CallOptions,
        stream: bool,
    ) -> Result<reqwest::Response>
    where
        P: Protocol,
    {
        let model = self.endpoint.resolve_model(&options.model);
        self.endpoint
            .validate_known_model(req, options, model, stream)?;
        let body = self.build_body_bytes(req, options, model, stream)?;
        self.endpoint.post(P::PATH, body).await
    }
}

#[async_trait]
impl<P: Protocol> Provider for HttpProvider<P> {
    fn supports_conversation_title(&self) -> bool {
        let url = self.endpoint.base_url.trim_end_matches('/');
        self.endpoint.provider_name == ProviderName::DeepSeek
            && matches!(P::KIND, ProviderKind::Completions | ProviderKind::Responses)
            && (url == DEEPSEEK_BASE_URL || url.strip_suffix("/v1") == Some(DEEPSEEK_BASE_URL))
    }

    async fn complete(&self, req: &Request, options: &CallOptions) -> Result<Response> {
        let response = self.send(req, options, false).await?;
        let bytes = response.bytes().await?;
        let wire = serde_json::from_slice(&bytes).map_err(P::decode_error)?;
        let title = options
            .conversation_title
            .as_ref()
            .filter(|_| self.supports_conversation_title())
            .and_then(|slot| Some((slot, P::response_title(&wire)?.to_owned())));
        let response = P::decode(wire)?;
        if let Some((slot, title)) = title {
            let _ = slot.set(title);
        }
        Ok(response)
    }

    async fn stream(
        &self,
        req: &Request,
        options: &CallOptions,
    ) -> Result<BoxStream<'static, Result<StreamEvent>>> {
        let mut log = Diagnostics::new(&self.endpoint.provider_name, &options.model, P::KIND);
        let response = self
            .send(req, options, true)
            .await
            .inspect_err(|err| log.open_failed(err))?;
        log.opened(&response);
        let mut data = if P::KIND == ProviderKind::Ollama {
            ndjson(response)
        } else {
            Box::pin(response.bytes_stream())
                .eventsource()
                .map(|e| e.map(|event| event.data))
                .boxed()
        };
        let title = options
            .conversation_title
            .clone()
            .filter(|_| self.supports_conversation_title());
        let stream = async_stream::try_stream! {
            let mut decoder = P::Decoder::default();
            while let Some(event) = data.next().await {
                let event = event.map_err(|err| {
                    log.read_failed(&err);
                    ProviderError::Stream(StreamCollectorError::Stream(err.to_string()))
                })?;
                log.received(event.len());
                let frame = P::decode_data(&mut decoder, &event)
                    .inspect_err(|_| log.failed("event_decode", None))?;
                if let (Some(slot), Some(value)) = (&title, frame.title) {
                    let _ = slot.set(value);
                }
                for event in frame.events {
                    yield event;
                }
                if frame.terminal {
                    for event in P::finish(&mut decoder).inspect_err(|_| log.failed("finish", None))? {
                        yield event;
                    }
                    return;
                }
            }
            log.failed("early_eof", None);
            Err(ProviderError::Stream(StreamCollectorError::Stream(P::EARLY_EOF.into())))?;
        };
        Ok(stream.boxed())
    }

    fn known_models(&self) -> Vec<ModelInfo> {
        self.endpoint.known_models()
    }

    fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        self.endpoint.resolve_model(id)
    }

    fn protocol(&self) -> Option<ProviderKind> {
        Some(P::KIND)
    }

    fn provider_name(&self) -> ProviderName {
        self.endpoint.provider_name.clone()
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>> {
        self.endpoint.list_models(P::KIND, P::decode_error).await
    }
}

fn ndjson(
    mut response: reqwest::Response,
) -> BoxStream<'static, std::result::Result<String, EventStreamError<reqwest::Error>>> {
    async_stream::try_stream! {
        let mut line = Vec::new();
        while let Some(bytes) = response.chunk().await.map_err(EventStreamError::Transport)? {
            for part in bytes.split_inclusive(|b| *b == b'\n') {
                line.extend_from_slice(part);
                if line.ends_with(b"\n") {
                    if line.iter().all(u8::is_ascii_whitespace) {
                        line.clear();
                        continue;
                    }
                    yield String::from_utf8(std::mem::take(&mut line)).map_err(EventStreamError::Utf8)?;
                }
            }
        }
        if !line.iter().all(u8::is_ascii_whitespace) {
            yield String::from_utf8(line).map_err(EventStreamError::Utf8)?;
        }
    }.boxed()
}

#[cfg(test)]
mod title_tests {
    use super::Protocol;
    use super::test_support::{sample_request, sent_body};
    use crate::provider::completions::provider::Completions;
    use crate::provider::responses::provider::Responses;
    use crate::{CallOptions, CompletionsProvider, Provider, ProviderName, ResponsesProvider};
    use serde_json::{Value, json};

    const TITLE: &str = "校验模型设置";

    #[test]
    fn native_title_is_requested_only_on_an_opted_in_deepseek_call() {
        let provider = CompletionsProvider::deepseek("test");
        let responses = ResponsesProvider::deepseek("test");
        let req = sample_request();
        let mut options = CallOptions::new("deepseek/deepseek-flash");
        assert!(sent_body(&provider, &req, &options).get("title").is_none());
        options.conversation_title = Some(Default::default());
        let enabled = json!({"enabled":true});
        for body in [
            sent_body(&provider, &req, &options),
            sent_body(&responses, &req, &options),
        ] {
            assert_eq!(body["title"], enabled);
        }
        let bytes = provider
            .build_body_bytes(&req, &options, None, true)
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).unwrap()["title"],
            enabled
        );
        assert!(
            serde_json::to_value(&options)
                .unwrap()
                .get("conversation_title")
                .is_none()
        );
        for proxy in [
            CompletionsProvider::with_base_url(
                "https://api.deepseek.com.example/v1",
                ProviderName::DeepSeek,
                "test",
            ),
            CompletionsProvider::with_base_url(
                "https://api.deepseek.com",
                ProviderName::OpenAI,
                "test",
            ),
        ] {
            assert!(!proxy.supports_conversation_title());
            assert!(sent_body(&proxy, &req, &options).get("title").is_none());
        }
    }

    #[test]
    fn chat_title_is_metadata_for_streaming_and_non_streaming_replies() {
        let wire = serde_json::from_value(json!({
            "id":"id", "model":"deepseek-flash",
            "choices":[{"index":0,"message":{"role":"assistant","content":"ok","title":TITLE}}]
        }))
        .unwrap();
        assert_eq!(Completions::<false>::response_title(&wire), Some(TITLE));
        assert_eq!(Completions::<false>::decode(wire).unwrap().text(), "ok");
        for (value, expected) in [
            (json!(TITLE), Some(TITLE)),
            (json!(false), None),
            (Value::Null, None),
        ] {
            let chunk = json!({
                "id":"id","model":"deepseek-flash",
                "choices":[{"index":0,"delta":{"content":"ok","title":value},"finish_reason":"stop"}]
            });
            let frame =
                Completions::<false>::decode_data(&mut Default::default(), &chunk.to_string())
                    .unwrap();
            assert_eq!(frame.title.as_deref(), expected);
            assert_eq!(
                frame
                    .events
                    .iter()
                    .filter_map(|e| e.text_delta())
                    .collect::<String>(),
                "ok"
            );
        }
    }

    #[test]
    fn responses_title_is_read_only_from_the_final_event_or_complete_response() {
        let response =
            json!({"id":"id","model":"deepseek-flash","status":"completed","title":TITLE});
        let wire = serde_json::from_value(response.clone()).unwrap();
        assert_eq!(Responses::response_title(&wire), Some(TITLE));
        let mut decoder = Default::default();
        for (kind, expected) in [
            ("response.created", None),
            ("response.completed", Some(TITLE)),
        ] {
            let event = json!({"type":kind,"response":response});
            let frame = Responses::decode_data(&mut decoder, &event.to_string()).unwrap();
            assert_eq!(frame.title.as_deref(), expected);
        }
    }
}

#[cfg(test)]
pub(super) mod test_support {
    use super::{CallOptions, HttpProvider, Protocol, Provider, Request, SecretString, Value};
    use crate::domain::Message;
    use crate::provider::{ProviderName, http};
    use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue};
    use serde_json::json;
    use std::sync::Arc;

    pub(crate) fn api_key(value: &str) -> SecretString {
        SecretString::new(value.to_string().into())
    }

    pub(in crate::provider) fn assert_endpoint<P: Protocol>(expected: &str) {
        let name = ProviderName::Custom("example".into());
        let provider = HttpProvider::<P>::with_base_url(
            "https://example.com",
            name.clone(),
            api_key("secret-token"),
        );
        let endpoint = provider.endpoint;
        let headers = http::build_headers(&endpoint.api_key, &endpoint.extra_headers);
        assert_eq!(headers[AUTHORIZATION], "Bearer secret-token");
        assert_eq!(headers[CONTENT_TYPE], "application/json");
        let url = format!("https://example.com/{expected}");
        assert_eq!(http::endpoint(&endpoint.base_url, P::PATH), url);

        let mut extra = HeaderMap::new();
        extra.insert("x-custom", HeaderValue::from_static("value"));
        let provider = HttpProvider::<P>::with_models(
            "https://example.com/",
            name,
            api_key("k"),
            Vec::new(),
            extra,
        );
        let endpoint = provider.endpoint;
        let headers = http::build_headers(&endpoint.api_key, &endpoint.extra_headers);
        assert_eq!(headers["x-custom"], "value");
        assert_eq!(
            http::endpoint(&endpoint.base_url, &format!("/{}", P::PATH)),
            url
        );
    }

    pub(in crate::provider) fn assert_provider_options<P: Protocol>(options: CallOptions) {
        let provider = HttpProvider::<P>::with_base_url(
            "https://example.com",
            ProviderName::Custom("example".into()),
            api_key("k"),
        );
        let req = sample_request();
        let body = |options: &CallOptions| {
            let sent = sent_body(&provider, &req, options);
            assert_eq!(sent, wire_body(&provider, &req, options));
            sent
        };
        body(&options);
        let added = options.clone().provider_option("top_k", json!(40));
        assert_eq!(body(&added)["top_k"], 40);
        let overridden = options
            .temperature(0.5)
            .provider_option("temperature", json!(1.5));
        assert_eq!(body(&overridden)["temperature"], 1.5);
        let both = added
            .temperature(0.5)
            .provider_option("temperature", json!(0.9));
        let merged = body(&both);
        assert_eq!(merged["temperature"], 0.9);
        assert_eq!(merged["top_k"], 40);
    }

    pub(crate) fn sample_request() -> Request {
        Request {
            messages: vec![Arc::new(Message::user_text("hi"))],
            ..Default::default()
        }
    }

    pub(crate) fn wire_body<P: Protocol>(
        provider: &HttpProvider<P>,
        req: &Request,
        options: &CallOptions,
    ) -> Value {
        let model = provider.resolve_model(&options.model);
        provider.build_body(req, options, model, false).unwrap()
    }

    pub(crate) fn sent_body<P: Protocol>(
        provider: &HttpProvider<P>,
        req: &Request,
        options: &CallOptions,
    ) -> Value {
        let model = provider.resolve_model(&options.model);
        let bytes = provider
            .build_body_bytes(req, options, model, false)
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }
}
