//! `Router`：哪家 provider 拥有哪个模型。调用走 [`Client`]，重试由 router
//! 自己的策略决定。
//!
//! 派发顺序：
//! 1. slug 的 vendor 段匹配已注册 provider（再按 `:variant` / 目录默认协议选实现）；
//! 2. 各 provider 静态目录（[`Provider::resolve_model`]，先注册者胜出）；
//! 3. 均未命中则返回 [`RouterError::UnknownModel`]。
//!
//! 裸 id 在只注册了一家 vendor 时会先补成 `vendor/wire-id`。

use std::collections::HashSet;
use std::ops::Deref;
use std::sync::{Arc, PoisonError, RwLock};

use async_trait::async_trait;
use futures::stream::BoxStream;
use thiserror::Error;

use crate::domain::{CallOptions, ModelId, Request, Response, StreamEvent};
use crate::provider::catalog;
use crate::provider::model::ModelInfo;
use crate::provider::retry::{CallReport, RetryPolicy, with_retry, with_timeout};
use crate::provider::{
    EffortSupport, Provider, ProviderError, ProviderKind, ProviderName, model_support,
};

/// `Router` 派发失败。调用失败是 [`ProviderError`]，由 [`Client`] 返回。
#[derive(Debug, Error)]
pub enum RouterError {
    /// 未注册任何 provider。
    #[error("no provider registered")]
    NoProviderRegistered,
    /// 没有任何已注册 provider 或规则匹配该模型。
    #[error("no registered provider or route matches model {0}")]
    UnknownModel(ModelId),
}

impl From<RouterError> for ProviderError {
    fn from(err: RouterError) -> Self {
        match err {
            RouterError::NoProviderRegistered => ProviderError::NoProviderRegistered,
            RouterError::UnknownModel(model) => ProviderError::UnknownModel(model),
        }
    }
}

/// 厂商表：哪个 provider 拥有哪个模型。不发起调用，也不重试。
#[derive(Default)]
pub struct Router {
    /// 按注册顺序保存的 provider。
    providers: Vec<Box<dyn Provider>>,
    /// 走这个 router 的调用怎么重试。
    retry: RetryPolicy,
}

impl Router {
    /// 创建空路由。
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册一个 provider，返回 `self` 以支持链式调用。
    ///
    /// 接受具体类型，也接受 [`ProviderBuilder`](crate::ProviderBuilder) 返回的
    /// `Box<dyn Provider>`。注册顺序决定目录扫描的归属：同一模型被多个
    /// provider 的目录命中时，先注册者胜出。
    ///
    /// 同一厂商的多套协议（Completions + Responses）应多次 [`register`]。
    /// 更新某一条时用 [`upsert`](Self::upsert)，键是 vendor slug 加协议。
    pub fn register(&mut self, provider: impl Provider + 'static) -> &mut Self {
        self.providers.push(Box::new(provider));
        self
    }

    /// 设置走这个 router 的调用如何重试。
    pub fn with_retry_policy(&mut self, policy: RetryPolicy) -> &mut Self {
        self.retry = policy;
        self
    }

    /// 走这个 router 的调用如何重试。
    pub fn retry_policy(&self) -> &RetryPolicy {
        &self.retry
    }

    /// 按 vendor slug 和协议登记：已有同键则替换，否则追加。
    ///
    /// 同一厂商的 Completions 和 Responses 是两条，互不影响。
    pub fn upsert(&mut self, provider: impl Provider + 'static) -> &mut Self {
        let provider: Box<dyn Provider> = Box::new(provider);
        let name = provider.provider_name();
        let protocol = provider.protocol();
        if let Some(index) = self.providers.iter().position(|existing| {
            existing.provider_name().slug() == name.slug() && existing.protocol() == protocol
        }) {
            self.providers[index] = provider;
        } else {
            self.providers.push(provider);
        }
        self
    }

    /// 各 provider 静态目录的并集。同一 slug 只保留先注册的那条。
    pub fn known_models(&self) -> Vec<ModelInfo> {
        let mut models = Vec::new();
        let mut seen = HashSet::new();
        for provider in &self.providers {
            models.extend(unique_models(provider.known_models(), &mut seen));
        }
        models
    }

    /// 静态目录里该模型的元数据。未命中表示没有声明，不代表不能派发。
    pub fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        let id = self.qualify(id);
        self.providers
            .iter()
            .find_map(|provider| provider.resolve_model(&id))
    }

    pub fn effort_support(&self, id: &ModelId) -> EffortSupport {
        if let Some(info) = self.resolve_model(id) {
            return info.effort_support.clone();
        }
        self.provider(id)
            .map(|p| model_support(&p.provider_name(), id.wire_id()))
            .unwrap_or_default()
    }

    /// 裸 id 在只注册了一家 vendor 时补上前缀；已有 vendor 则规范别名。
    pub fn qualify(&self, model: &ModelId) -> ModelId {
        if let Some(vendor) = model.vendor() {
            return model.qualify(vendor);
        }
        if let Some(vendor) = self.single_vendor_slug() {
            return model.qualify(&vendor);
        }
        model.clone()
    }

    /// 解析 `model` 对应的 provider。详见模块文档中的派发优先级。
    pub fn provider(&self, model: &ModelId) -> Result<&dyn Provider, RouterError> {
        if self.providers.is_empty() {
            return Err(RouterError::NoProviderRegistered);
        }

        let model = self.qualify(model);

        // slug vendor → 已注册 provider，再按协议挑选实现。
        if let Some(vendor) = model.vendor()
            && let Some(provider) = self.provider_for_vendor(vendor, &model)
        {
            return Ok(provider);
        }

        // 静态目录扫描：按注册顺序取首个命中。
        if let Some(provider) = self
            .providers
            .iter()
            .find(|provider| provider.resolve_model(&model).is_some())
        {
            return Ok(provider.as_ref());
        }

        Err(RouterError::UnknownModel(model))
    }

    fn single_vendor_slug(&self) -> Option<String> {
        let (first, rest) = self.providers.split_first()?;
        let name = first.provider_name();
        rest.iter()
            .all(|p| p.provider_name().slug() == name.slug())
            .then(|| name.slug().to_owned())
    }

    fn provider_for_vendor(&self, vendor: &str, model: &ModelId) -> Option<&dyn Provider> {
        let protocol = self.resolve_protocol(model);
        let vendor = crate::canonical_vendor(vendor);
        // Prefer an exact protocol, then an unspecified one. Ties keep registration order.
        self.providers
            .iter()
            .filter(|p| p.provider_name().slug() == vendor)
            .min_by_key(|p| match p.protocol() {
                Some(kind) if kind == protocol => 0,
                None => 1,
                Some(_) => 2,
            })
            .map(Box::as_ref)
    }

    fn resolve_protocol(&self, model: &ModelId) -> ProviderKind {
        if let Some(variant) = model.variant() {
            return match variant.to_ascii_lowercase().as_str() {
                "responses" => ProviderKind::Responses,
                "messages" => ProviderKind::Messages,
                _ => ProviderKind::Completions,
            };
        }
        if let Some(info) = self.resolve_model(model) {
            return info.default_protocol();
        }
        let wire = model.wire_id();
        catalog::MODELS
            .iter()
            .filter(|info| info.id == wire)
            .min_by_key(|info| !info.provider.matches_vendor(model.vendor().unwrap_or("")))
            .map_or(ProviderKind::Completions, ModelInfo::default_protocol)
    }
}

fn unique_models(
    batch: Vec<ModelInfo>,
    seen: &mut HashSet<String>,
) -> impl Iterator<Item = ModelInfo> {
    batch.into_iter().filter_map(|mut model| {
        model.id = model.slug();
        seen.insert(model.id.clone()).then_some(model)
    })
}

/// 厂商表上的调用入口。[`Provider`] 的 `complete` / `stream` 是唯一的调用方法。
///
/// 表操作（[`Router::provider`]、[`Router::qualify`]、[`Router::resolve_model`]、
/// [`Router::known_models`]）透过 [`Deref`] 使用。
pub struct Client {
    router: Router,
}

impl From<Router> for Client {
    fn from(router: Router) -> Self {
        Self { router }
    }
}

impl Client {
    /// 调用 `options.model` 所属的 provider，按 router 的重试策略重试，
    /// 返回调用结果与这次调用的开销报告。
    pub async fn complete_with_report(
        &self,
        req: &Request,
        options: &CallOptions,
    ) -> (Result<Response, ProviderError>, CallReport) {
        let provider = match self.router.provider(&options.model) {
            Ok(provider) => provider,
            Err(error) => return (Err(error.into()), CallReport::default()),
        };
        let policy = self.router.retry_policy();
        with_retry(policy, || async {
            match policy.timeout() {
                Some(limit) => with_timeout(limit, provider.complete(req, options)).await,
                None => provider.complete(req, options).await,
            }
        })
        .await
    }

    /// 打开 `options.model` 所属的 provider 的流，按 router 的重试策略重试，
    /// 返回流与这次调用的开销报告。
    ///
    /// 只有建立连接这一段会被重试：流走到一半才失败的，重来一次会把已经
    /// 送出去的答案再送一遍。
    pub async fn open_stream_with_report(
        &self,
        req: &Request,
        options: &CallOptions,
    ) -> (
        Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError>,
        CallReport,
    ) {
        let provider = match self.router.provider(&options.model) {
            Ok(provider) => provider,
            Err(error) => return (Err(error.into()), CallReport::default()),
        };
        with_retry(self.router.retry_policy(), || provider.stream(req, options)).await
    }
}

impl Deref for Client {
    type Target = Router;

    fn deref(&self) -> &Self::Target {
        &self.router
    }
}

#[async_trait]
impl Provider for Client {
    async fn complete(
        &self,
        req: &Request,
        options: &CallOptions,
    ) -> Result<Response, ProviderError> {
        self.complete_with_report(req, options).await.0
    }

    async fn stream(
        &self,
        req: &Request,
        options: &CallOptions,
    ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
        self.open_stream_with_report(req, options).await.0
    }

    fn known_models(&self) -> Vec<ModelInfo> {
        self.router.known_models()
    }

    fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
        self.router.resolve_model(id)
    }

    fn provider_name(&self) -> ProviderName {
        match self.router.single_vendor_slug() {
            Some(slug) => ProviderName::from(slug.as_str()),
            None => ProviderName::Custom("router".into()),
        }
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        let mut models = Vec::new();
        let mut seen = HashSet::new();
        for provider in &self.router.providers {
            models.extend(unique_models(provider.list_models().await?, &mut seen));
        }
        Ok(models)
    }
}

/// 一份可替换的 [`Client`] 快照。
///
/// [`load`](Self::load) 克隆出 `Arc<Client>`，拿着它跨 `.await` 不会挡住下一次
/// [`replace`](Self::replace)。正在进行的请求继续用旧 provider；下一次读取看到新表。
#[derive(Clone)]
pub struct RouterHandle {
    inner: Arc<RwLock<Arc<Client>>>,
}

impl RouterHandle {
    pub fn new(router: Router) -> Self {
        Self {
            inner: Arc::new(RwLock::new(Arc::new(Client::from(router)))),
        }
    }

    pub fn load(&self) -> Arc<Client> {
        Arc::clone(&self.inner.read().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn replace(&self, router: Router) {
        *self.inner.write().unwrap_or_else(PoisonError::into_inner) =
            Arc::new(Client::from(router));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use futures::StreamExt;

    use crate::domain::message::Role;

    fn model_info(id: &str, provider: ProviderName) -> ModelInfo {
        ModelInfo {
            context_window: 1000,
            max_output_tokens: 100,
            ..ModelInfo::minimal(id, provider)
        }
    }

    /// 一个带模型目录、可记录调用并可注入失败的 stub provider。
    struct StubProvider {
        name: ProviderName,
        catalog: HashMap<ModelId, ModelInfo>,
        calls: Arc<Mutex<Vec<ProviderName>>>,
        fail: bool,
        protocol: Option<ProviderKind>,
    }

    impl StubProvider {
        fn new(name: ProviderName, models: &[&str]) -> Self {
            let catalog = models
                .iter()
                .map(|id| (ModelId::from(*id), model_info(id, name.clone())))
                .collect();
            Self {
                name,
                catalog,
                calls: Arc::new(Mutex::new(Vec::new())),
                fail: false,
                protocol: None,
            }
        }

        fn client(self) -> Client {
            let mut router = Router::new();
            router.register(self);
            Client::from(router)
        }

        fn with_protocol(mut self, protocol: ProviderKind) -> Self {
            self.protocol = Some(protocol);
            self
        }

        fn deepseek() -> Self {
            Self::new(ProviderName::DeepSeek, &["deepseek-v4-flash"])
        }

        fn failing(mut self) -> Self {
            self.fail = true;
            self
        }

        fn record_call(&self) -> Result<(), ProviderError> {
            if self.fail {
                return Err(ProviderError::Auth("stub auth failure".to_string()));
            }
            self.calls.lock().unwrap().push(self.name.clone());
            Ok(())
        }

        fn calls(&self) -> Arc<Mutex<Vec<ProviderName>>> {
            self.calls.clone()
        }
    }

    #[async_trait]
    impl Provider for StubProvider {
        async fn complete(
            &self,
            _req: &Request,
            options: &CallOptions,
        ) -> Result<Response, ProviderError> {
            self.record_call()?;
            Ok(Response {
                id: "stub-response".to_string(),
                model: options.model.as_str().to_owned(),
                role: Role::Assistant,
                content: Vec::new(),
                stop_reason: None,
                usage: None,
            })
        }

        async fn stream(
            &self,
            _req: &Request,
            _options: &CallOptions,
        ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
            self.record_call()?;
            let events = futures::stream::iter(vec![Ok(StreamEvent::MessageStop)]);
            Ok(Box::pin(events))
        }

        fn known_models(&self) -> Vec<ModelInfo> {
            self.catalog.values().cloned().collect()
        }

        fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
            self.catalog.get(id)
        }

        fn provider_name(&self) -> ProviderName {
            self.name.clone()
        }

        fn protocol(&self) -> Option<ProviderKind> {
            self.protocol
        }
    }

    fn model_ids(router: &Router) -> Vec<String> {
        router
            .known_models()
            .into_iter()
            .map(|model| model.id)
            .collect()
    }

    #[track_caller]
    fn resolved<'a>(router: &'a Router, id: &str) -> &'a dyn Provider {
        router.provider(&ModelId::from(id)).unwrap()
    }

    fn request() -> Request {
        Request::builder().build()
    }

    #[test]
    fn no_provider_registered_is_error() {
        let router = Router::new();
        assert!(matches!(
            router.provider(&ModelId::from("anything")),
            Err(RouterError::NoProviderRegistered)
        ));
    }

    #[test]
    fn catalog_dispatch_picks_matching_provider() {
        let mut router = Router::new();
        router
            .register(StubProvider::deepseek())
            .register(StubProvider::new(ProviderName::Zhipu, &["glm-5.2"]));

        let provider = resolved(&router, "glm-5.2");
        assert_eq!(provider.provider_name(), ProviderName::Zhipu);
    }

    #[test]
    fn first_registered_provider_wins_on_catalog_conflict() {
        let mut router = Router::new();
        router
            .register(StubProvider::new(ProviderName::DeepSeek, &["shared-model"]))
            .register(StubProvider::new(ProviderName::Zhipu, &["shared-model"]));

        let provider = resolved(&router, "shared-model");
        assert_eq!(provider.provider_name(), ProviderName::DeepSeek);
    }

    #[test]
    fn unknown_model_is_error() {
        let mut router = Router::new();
        router.register(StubProvider::deepseek());

        let result = router.provider(&ModelId::from("xai/unknown"));
        assert!(matches!(
            result,
            Err(RouterError::UnknownModel(ref model)) if model.as_str() == "xai/unknown"
        ));
    }

    #[tokio::test]
    async fn complete_delegates_to_resolved_provider() {
        let deepseek = StubProvider::deepseek();
        let calls = deepseek.calls();
        let response = deepseek
            .client()
            .complete(&request(), &CallOptions::new("deepseek-v4-flash"))
            .await
            .unwrap();
        assert_eq!(response.model, "deepseek-v4-flash");
        assert_eq!(*calls.lock().unwrap(), vec![ProviderName::DeepSeek]);
    }

    #[tokio::test]
    async fn stream_delegates_to_resolved_provider() {
        let zhipu = StubProvider::new(ProviderName::Zhipu, &["glm-5.2"]);
        let calls = zhipu.calls();
        let stream = zhipu
            .client()
            .stream(&request(), &CallOptions::new("glm-5.2"))
            .await
            .unwrap();
        let events: Vec<_> = stream.collect().await;
        assert_eq!(events.len(), 1);
        assert!(matches!(events[0], Ok(StreamEvent::MessageStop)));
        assert_eq!(*calls.lock().unwrap(), vec![ProviderName::Zhipu]);
    }

    #[tokio::test]
    async fn provider_errors_pass_through_complete() {
        let err = StubProvider::deepseek()
            .failing()
            .client()
            .complete(&request(), &CallOptions::new("deepseek-v4-flash"))
            .await
            .unwrap_err();
        assert!(matches!(err, ProviderError::Auth(_)));
    }

    #[tokio::test]
    async fn stream_start_failure_is_an_error_not_a_stream() {
        let result = StubProvider::deepseek()
            .failing()
            .client()
            .stream(&request(), &CallOptions::new("deepseek-v4-flash"))
            .await;
        assert!(matches!(result, Err(ProviderError::Auth(_))));
    }

    #[tokio::test]
    async fn stream_routing_failure_returns_err() {
        let result = StubProvider::deepseek()
            .client()
            .stream(&request(), &CallOptions::new("xai/grok-4.6"))
            .await;
        assert!(matches!(result, Err(ProviderError::UnknownModel(_))));
    }

    #[test]
    fn slug_vendor_dispatches_and_variant_picks_protocol() {
        let mut router = Router::new();
        router
            .register(StubProvider::deepseek().with_protocol(ProviderKind::Completions))
            .register(StubProvider::deepseek().with_protocol(ProviderKind::Responses))
            .register(
                StubProvider::new(ProviderName::Grok, &["grok-4.6"])
                    .with_protocol(ProviderKind::Responses),
            );

        assert_eq!(
            resolved(&router, "deepseek/deepseek-v4-flash").protocol(),
            Some(ProviderKind::Completions)
        );
        assert_eq!(
            resolved(&router, "deepseek/deepseek-v4-flash:responses").protocol(),
            Some(ProviderKind::Responses)
        );
        assert_eq!(
            resolved(&router, "xai/grok-4.6").provider_name(),
            ProviderName::Grok
        );
        assert_eq!(
            router.qualify(&ModelId::from("grok/grok-4.6")).as_str(),
            "xai/grok-4.6"
        );
    }

    #[test]
    fn unmatched_protocol_prefers_an_unspecified_provider_then_registration_order() {
        let mut router = Router::new();
        router
            .register(StubProvider::deepseek().with_protocol(ProviderKind::Responses))
            .register(StubProvider::deepseek().with_protocol(ProviderKind::Completions));
        let id = "deepseek/deepseek-v4-flash:messages";
        assert_eq!(
            resolved(&router, id).protocol(),
            Some(ProviderKind::Responses)
        );
        router.register(StubProvider::deepseek());
        assert_eq!(resolved(&router, id).protocol(), None);
        assert_eq!(model_ids(&router), ["deepseek/deepseek-v4-flash"]);
    }

    #[test]
    fn single_vendor_qualifies_bare_id() {
        let mut router = Router::new();
        router.register(StubProvider::new(ProviderName::Moonshot, &["kimi-k3"]));
        assert_eq!(
            router.qualify(&ModelId::from("kimi-k3")).as_str(),
            "moonshot/kimi-k3"
        );
        assert_eq!(
            resolved(&router, "kimi-k3").provider_name(),
            ProviderName::Moonshot
        );
    }

    #[test]
    fn upsert_replaces_same_vendor_keeps_others() {
        let mut router = Router::new();
        router
            .register(StubProvider::new(ProviderName::DeepSeek, &["old-model"]))
            .register(StubProvider::new(ProviderName::Zhipu, &["glm-5.2"]));
        router.upsert(StubProvider::new(ProviderName::DeepSeek, &["new-model"]));

        assert_eq!(model_ids(&router), ["deepseek/new-model", "zhipu/glm-5.2"]);
    }

    #[test]
    fn upsert_keeps_the_other_protocol_for_the_same_vendor() {
        let mut router = Router::new();
        router
            .register(
                StubProvider::new(ProviderName::DeepSeek, &["completions-model"])
                    .with_protocol(ProviderKind::Completions),
            )
            .register(
                StubProvider::new(ProviderName::DeepSeek, &["responses-model"])
                    .with_protocol(ProviderKind::Responses),
            );
        router.upsert(
            StubProvider::new(ProviderName::DeepSeek, &["replaced"])
                .with_protocol(ProviderKind::Completions),
        );

        assert_eq!(
            model_ids(&router),
            ["deepseek/replaced", "deepseek/responses-model"]
        );
        assert_eq!(
            resolved(&router, "deepseek/responses-model:responses").protocol(),
            Some(ProviderKind::Responses)
        );
    }

    #[test]
    fn handle_replaces_the_snapshot() {
        let handle = RouterHandle::new(Router::new());
        let held = handle.load();
        assert!(matches!(
            held.provider(&ModelId::from("anything")),
            Err(RouterError::NoProviderRegistered)
        ));

        let mut next = Router::new();
        next.register(StubProvider::new(ProviderName::Zhipu, &["glm-5.2"]));
        handle.replace(next);

        assert!(matches!(
            held.provider(&ModelId::from("glm-5.2")),
            Err(RouterError::NoProviderRegistered)
        ));
        assert_eq!(
            resolved(&handle.load(), "glm-5.2").provider_name(),
            ProviderName::Zhipu
        );
    }
}
