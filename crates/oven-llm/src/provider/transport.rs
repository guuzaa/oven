use std::marker::PhantomData;

use async_trait::async_trait;
use eventsource_stream::Eventsource;
use futures::{StreamExt, stream::BoxStream};
use reqwest::header::HeaderMap;
use secrecy::SecretString;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::{
    ModelInfo, OPENAI_BASE_URL, Provider, ProviderError, ProviderKind, ProviderName, Result,
    endpoint::Endpoint, vendor::Channels,
};
use crate::domain::{CallOptions, ModelId, Request, Response, StreamCollectorError, StreamEvent};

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
    fn encode(
        req: &Request,
        options: &CallOptions,
        reasoning: Channels,
        stream: bool,
    ) -> Result<impl Serialize>;
    fn encode_error(error: serde_json::Error) -> ProviderError;
    fn decode_error(error: serde_json::Error) -> ProviderError;
    fn decode(wire: Self::WireResponse) -> Result<Response>;
    fn decode_data(decoder: &mut Self::Decoder, data: &str) -> Result<Frame>;
    fn finish(decoder: &mut Self::Decoder) -> Result<Vec<StreamEvent>>;
}

pub(crate) struct Frame {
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
        Self {
            protocol: PhantomData,
            endpoint: Endpoint::new(
                base_url,
                provider_name,
                api_key,
                known_models,
                extra_headers,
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
        let wire = P::encode(
            req,
            options,
            self.endpoint.reasoning_channels(options, model),
            stream,
        )?;
        let mut body = serde_json::to_value(wire).map_err(P::encode_error)?;
        // Only Chat Completions accepts vendor extensions such as reasoning_split.
        if P::KIND == ProviderKind::Completions {
            body = Endpoint::merge_extra_fields(body, &self.endpoint.extra_fields());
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
        if self.endpoint.sends_wire_as_is(options) {
            let wire = P::encode(
                req,
                options,
                self.endpoint.reasoning_channels(options, model),
                stream,
            )?;
            serde_json::to_vec(&wire)
        } else {
            serde_json::to_vec(&self.build_body(req, options, model, stream)?)
        }
        .map_err(P::encode_error)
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
    async fn complete(&self, req: &Request, options: &CallOptions) -> Result<Response> {
        let response = self.send(req, options, false).await?;
        let bytes = response.bytes().await?;
        P::decode(serde_json::from_slice(&bytes).map_err(P::decode_error)?)
    }

    async fn stream(
        &self,
        req: &Request,
        options: &CallOptions,
    ) -> Result<BoxStream<'static, Result<StreamEvent>>> {
        let response = self.send(req, options, true).await?;
        let mut sse = Box::pin(response.bytes_stream()).eventsource();
        let stream = async_stream::try_stream! {
            let mut decoder = P::Decoder::default();
            while let Some(event) = sse.next().await {
                let event = event.map_err(|err| {
                    ProviderError::Stream(StreamCollectorError::Stream(err.to_string()))
                })?;
                let frame = P::decode_data(&mut decoder, &event.data)?;
                for event in frame.events {
                    yield event;
                }
                if frame.terminal {
                    for event in P::finish(&mut decoder)? {
                        yield event;
                    }
                    return;
                }
            }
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
        self.endpoint.list_models(P::decode_error).await
    }
}

#[cfg(test)]
pub(super) mod test_support {
    use super::{CallOptions, HttpProvider, Protocol, Provider, Request, SecretString, Value};
    use crate::domain::Message;
    use std::sync::Arc;

    pub(crate) fn api_key(value: &str) -> SecretString {
        SecretString::new(value.to_string().into())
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
