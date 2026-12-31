use super::CommandContext;
use crate::capabilities::subagent::Subagents;
use crate::test_support::Completion;
use oven_agent::Agent;
use oven_llm::{
    CallOptions, ModelId, ModelInfo, ProviderError, ProviderName, Request, Response,
    Result as LlmResult, Router,
};

struct MockProvider(ProviderName);

impl Completion for MockProvider {
    const STREAM_ERROR: &'static str = "unused";

    async fn complete(&self, _req: &Request, _options: &CallOptions) -> LlmResult<Response> {
        Err(ProviderError::Api {
            status: 500,
            body: "unused".into(),
        })
    }

    fn resolve_model(&self, _id: &ModelId) -> Option<&ModelInfo> {
        None
    }

    fn provider_name(&self) -> ProviderName {
        self.0.clone()
    }
}

pub(super) fn fresh_agent(name: ProviderName) -> Agent {
    let mut router = Router::new();
    router.register(MockProvider(name).boxed());
    Agent::new(router, Vec::new())
}

pub(super) fn with_context<T>(
    name: ProviderName,
    run: impl FnOnce(&mut CommandContext<'_>) -> T,
) -> T {
    let mut agent = fresh_agent(name);
    let subagents = Subagents::bare(agent.id(), agent.router_handle());
    let mut cx = CommandContext::with_agent(&mut agent, &subagents);
    run(&mut cx)
}
