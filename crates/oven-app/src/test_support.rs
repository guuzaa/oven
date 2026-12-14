use async_trait::async_trait;
use futures::stream::BoxStream;
use oven_llm::{
    CallOptions, ModelId, ModelInfo, Provider, ProviderError, ProviderName, Request, Response,
    StreamEvent,
};
use std::{collections::VecDeque, sync::Mutex};

pub(crate) struct MockProvider {
    responses: Mutex<VecDeque<Response>>,
}

impl MockProvider {
    pub(crate) fn new(responses: Vec<Response>) -> Self {
        Self {
            responses: Mutex::new(responses.into()),
        }
    }
}

#[async_trait]
impl Provider for MockProvider {
    async fn complete(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> Result<Response, ProviderError> {
        self.responses
            .lock()
            .unwrap()
            .pop_front()
            .ok_or_else(|| ProviderError::Api {
                status: 500,
                body: "no more mock responses".into(),
            })
    }

    async fn stream(
        &self,
        _req: &Request,
        _options: &CallOptions,
    ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
        Err(ProviderError::Api {
            status: 500,
            body: "stream disabled in mock".into(),
        })
    }

    fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        ModelInfo::non_streaming(&self.provider_name(), id)
    }

    fn provider_name(&self) -> ProviderName {
        ProviderName::Custom("mock".into())
    }
}
