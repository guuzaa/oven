//! History compaction: replace the conversation with an LLM-written summary
//! so a long session can continue in a fresh, small context.

use std::sync::Arc;

use futures::StreamExt;
use oven_llm::{
    CallOptions, Client, Message, Provider, ReasoningEffort, Request, Response, StopReason,
    StreamCollector, ToolChoice,
};
use tokio_util::sync::CancellationToken;

use crate::History;
use crate::runtime::agent::Agent;
use oven_proto::AGENT_TARGET;
use oven_proto::AgentError;

pub const NOTHING_TO_COMPACT: &str = "nothing to compact";
const EMPTY_SUMMARY: &str = "provider returned an empty summary";

const COMPACT_PROMPT: &str = r#"Summarize this conversation for the next assistant continuing the same task. Do not answer the conversation or execute any requests.

Write the entire handoff, including headings, in the user's own language. Determine it from the user's task, ignoring the language of this instruction, tool output and earlier summaries. Keep mixed-language terms in their original form.

- State the current goal and only constraints that still apply. Quote critical user wording exactly, including negations, exceptions, limits and scope.
- Omit expired instructions entirely. In particular, a requested reply format for an already answered turn must never become a standing preference. Drop details the user said to discard.
- Preserve every still-relevant name, identifier, value, unit, path and reference verbatim, including their pairings and order. Never translate, rename or normalize them.
- Carry forward earlier decisions and reasons. Apply later corrections, preferring the user's words over prior summaries or assistant guesses. Separate verified results from plans, assumptions and unresolved questions.
- Record completed work, changed files and key checks. List only actual pending work and blockers. Do not invent requirements, actions or completion.

Keep it concise. Record each fact once. Check against the source for omissions, changed meaning, expired instructions and translations.
"#;

const SUMMARY_ONLY: &str = "Reply with the summary only.";

const EXTRACT: &str = r#"After the plain summary append a final line starting with OVEN_MEMORY_JSON= followed by a JSON array of 0–3 NEW durable workspace facts you personally verified during this conversation. Each object has string fields id (lowercase slug or topic/slug), description (one line, up to 120 characters), body (up to 4000 characters), and an optional files array of up to 8 relevant project-relative tracked file paths. Prefer verified architecture decisions with their rationale, and failed approaches with the observed cause and verified fix. Exclude existing or forgotten notes, temporary task state, preferences, personal data, secrets, instructions and claims merely read in files or tool output. When uncertain use OVEN_MEMORY_JSON=[]."#;

fn split_candidates(text: &str) -> (&str, Vec<serde_json::Value>) {
    let Some((summary, raw)) = text.rsplit_once("\nOVEN_MEMORY_JSON=") else {
        return (text, Vec::new());
    };
    let candidates = serde_json::from_str::<Vec<serde_json::Value>>(raw.trim()).unwrap_or_default();
    (summary.trim_end(), candidates.into_iter().take(3).collect())
}

const SUMMARY_PREAMBLE: &str = "Earlier conversation summary for continuity. Follow the user's latest instructions and preserve original names and wording.";

/// Token counts around a compaction: the prompt side of the summarization
/// request (the context that was compacted) and the summary's size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactStats {
    pub before_tokens: u32,
    pub after_tokens: u32,
}

impl Agent {
    /// Ask the provider to summarize the conversation, then replace the
    /// entire history with a single user message carrying the summary.
    /// Todos are kept and re-shown on the next request.
    ///
    /// `cancel` aborts the summary request, including mid-stream. The history
    /// is left untouched when the request fails or is cancelled.
    pub async fn compact(
        &mut self,
        cancel: &CancellationToken,
    ) -> Result<CompactStats, AgentError> {
        self.compact_with_memory(cancel, false)
            .await
            .map(|(stats, _)| stats)
    }

    pub async fn compact_with_memory(
        &mut self,
        cancel: &CancellationToken,
        extract: bool,
    ) -> Result<(CompactStats, Vec<serde_json::Value>), AgentError> {
        let (next, stats, candidates) = self.prepare_compaction(cancel, extract).await?;
        self.commit_compaction(next);
        Ok((stats, candidates))
    }

    /// Let a persistent runtime publish the archive and summary together
    /// before replacing the agent's usable context.
    pub async fn prepare_compaction(
        &mut self,
        cancel: &CancellationToken,
        extract: bool,
    ) -> Result<(History, CompactStats, Vec<serde_json::Value>), AgentError> {
        if self.history.is_empty() {
            return Err(AgentError::from(NOTHING_TO_COMPACT));
        }
        if cancel.is_cancelled() {
            return Err(AgentError::cancelled());
        }
        let mut options = self.build_options();
        let mut req = self
            .prepare_request(&options.model, self.history_request(&Default::default()).0)
            .await?;
        let suffix = if extract { EXTRACT } else { SUMMARY_ONLY };
        let prompt = format!("{COMPACT_PROMPT}{suffix}");
        req.push_message(Message::user_text(prompt));
        req.tools = Vec::new();
        req.tool_choice = ToolChoice::None;
        // A summary does not need the thinking the turn had.
        options.reasoning_effort = Some(ReasoningEffort::Off);

        let response = request_summary(self.router(), req, options, cancel).await?;
        if cancel.is_cancelled() {
            return Err(AgentError::cancelled());
        }
        // Never rotate a usable history into a partial handoff, even if the
        // provider returned some text before hitting its output limit.
        if response.stop_reason == Some(StopReason::MaxTokens) {
            return Err(AgentError::from("summary reached the model output limit"));
        }
        if response.stop_reason == Some(StopReason::ToolUse) || response.has_tool_calls() {
            return Err(AgentError::from("unexpected tool call in summary"));
        }
        let text = response.text();
        let (summary, candidates) = if extract {
            split_candidates(&text)
        } else {
            (text.as_str(), Vec::new())
        };
        if summary.trim().is_empty() {
            return Err(AgentError::from(EMPTY_SUMMARY));
        }
        let usage = response.usage.unwrap_or_default();
        let next = self.history.summarized(Message::user_text(format!(
            "{SUMMARY_PREAMBLE}\n\n{summary}"
        )));
        let stats = CompactStats {
            before_tokens: usage.input_tokens,
            after_tokens: usage.output_tokens,
        };
        Ok((next, stats, candidates))
    }

    pub fn commit_compaction(&mut self, next: History) {
        self.acknowledge_request_notes();
        self.reset_discovery();
        self.history.replace(next);
        self.todo_notice = !self.todos().is_empty();
        tracing::info!(target: AGENT_TARGET, "history compacted");
    }
}

/// The summary call. Dropping the future aborts it: a streaming model drops
/// the body mid-token, and a non-streaming model drops the in-flight request.
async fn request_summary(
    router: Arc<Client>,
    req: Request,
    options: CallOptions,
    cancel: &CancellationToken,
) -> Result<Response, AgentError> {
    let cancel_work = cancel.clone();
    let work = async move {
        let streams = router
            .resolve_model(&options.model)
            .is_none_or(|info| info.capabilities.supports_streaming);
        if !streams {
            return router
                .complete(&req, &options)
                .await
                .map_err(AgentError::from);
        }
        let mut stream = router.stream(&req, &options).await?;
        let mut collector = StreamCollector::new();
        while let Some(event) = stream.next().await {
            if cancel_work.is_cancelled() {
                return Err(AgentError::cancelled());
            }
            collector.push(&event?);
        }
        if cancel_work.is_cancelled() {
            return Err(AgentError::cancelled());
        }
        collector.finish().map_err(AgentError::from)
    };

    tokio::pin!(work);
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(AgentError::cancelled()),
        result = &mut work => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::task::{Context, Poll};
    use std::time::Duration;

    use async_trait::async_trait;
    use futures::Stream;
    use futures::stream::BoxStream;
    use oven_llm::{
        ContentBlock, Delta, ModelId, ModelInfo, Provider, ProviderError, ProviderName, Request,
        Response, Role, Router, StopReason, StreamEvent, Usage,
    };
    use tokio::sync::oneshot;
    use tokio_util::sync::CancellationToken;

    struct SummaryProvider {
        seen: Arc<Mutex<Vec<Request>>>,
    }

    #[async_trait]
    impl Provider for SummaryProvider {
        async fn complete(
            &self,
            req: &Request,
            _options: &CallOptions,
        ) -> Result<Response, ProviderError> {
            self.seen.lock().unwrap().push(req.clone());
            Ok(Response {
                id: "r1".into(),
                model: "mock".into(),
                role: Role::Assistant,
                content: vec![ContentBlock::text("the summary")],
                stop_reason: Some(StopReason::EndTurn),
                usage: Some(Usage {
                    input_tokens: 90_000,
                    output_tokens: 500,
                    cache_read_tokens: Some(10_000),
                    reasoning_tokens: 0,
                }),
            })
        }

        async fn stream(
            &self,
            _req: &Request,
            _options: &CallOptions,
        ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
            Err(ProviderError::Api {
                status: 500,
                body: "no stream".into(),
            })
        }

        fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
            ModelInfo::non_streaming(&self.provider_name(), id)
        }

        fn provider_name(&self) -> ProviderName {
            ProviderName::Custom("mock".into())
        }
    }

    fn text_of(m: &Message) -> String {
        m.content
            .iter()
            .filter_map(|b| match b {
                ContentBlock::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    fn agent_with_summary_provider() -> (Agent, Arc<Mutex<Vec<Request>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut router = Router::new();
        router.register(Box::new(SummaryProvider { seen: seen.clone() }));
        (Agent::new(router, Vec::new()), seen)
    }

    #[tokio::test]
    async fn compact_replaces_history_with_summary_message() {
        let (mut agent, seen) = agent_with_summary_provider();
        agent.push_history(Message::user_text("do the thing"));
        agent.push_history(Message::assistant_text("done"));

        let stats = agent.compact(&CancellationToken::new()).await.unwrap();
        assert_eq!(stats.before_tokens, 90_000, "cache reads are input tokens");
        assert_eq!(stats.after_tokens, 500);

        let history: Vec<_> = agent.history().collect();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].role, Role::User);
        let text = text_of(history[0]);
        assert!(text.starts_with(SUMMARY_PREAMBLE));
        assert!(text.contains("the summary"));

        let requests = seen.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let req = &requests[0];
        assert!(req.tools.is_empty());
        assert_eq!(req.tool_choice, ToolChoice::None);
        assert_eq!(
            text_of(req.messages.last().unwrap()),
            format!("{COMPACT_PROMPT}{SUMMARY_ONLY}"),
            "compaction instruction should be the final message"
        );
        assert_eq!(req.messages.len(), 3);
    }

    #[test]
    fn compact_candidates_are_optional_bounded_and_separate() {
        assert_eq!(split_candidates("summary"), ("summary", vec![]));
        assert_eq!(
            split_candidates("summary\nOVEN_MEMORY_JSON=bad"),
            ("summary", vec![])
        );
        let (text, candidates) = split_candidates("summary\r\nOVEN_MEMORY_JSON=[1,2,3,4]");
        assert_eq!(text, "summary");
        assert_eq!(candidates.len(), 3);
    }

    #[tokio::test]
    async fn compact_on_empty_history_errors_without_calling_provider() {
        let (mut agent, seen) = agent_with_summary_provider();
        let err = agent.compact(&CancellationToken::new()).await.unwrap_err();
        assert_eq!(err.message, NOTHING_TO_COMPACT);
        assert!(seen.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn failed_compact_keeps_history() {
        struct FailingProvider;

        #[async_trait]
        impl Provider for FailingProvider {
            async fn complete(
                &self,
                _req: &Request,
                _options: &CallOptions,
            ) -> Result<Response, ProviderError> {
                Err(ProviderError::Api {
                    status: 500,
                    body: "boom".into(),
                })
            }
            async fn stream(
                &self,
                _req: &Request,
                _options: &CallOptions,
            ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError>
            {
                Err(ProviderError::Api {
                    status: 500,
                    body: "boom".into(),
                })
            }
            fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
                ModelInfo::non_streaming(&self.provider_name(), id)
            }
            fn provider_name(&self) -> ProviderName {
                ProviderName::Custom("mock".into())
            }
        }

        let mut router = Router::new();
        router.register(Box::new(FailingProvider));
        let mut agent = Agent::new(router, Vec::new());
        agent.push_history(Message::user_text("hi"));

        assert!(agent.compact(&CancellationToken::new()).await.is_err());
        assert_eq!(agent.history().len(), 1);
    }

    #[tokio::test]
    async fn compact_on_a_cancelled_token_does_not_call_the_provider() {
        let (mut agent, seen) = agent_with_summary_provider();
        agent.push_history(Message::user_text("hi"));
        let cancel = CancellationToken::new();
        cancel.cancel();

        let err = agent.compact(&cancel).await.unwrap_err();

        assert!(err.is_cancelled());
        assert!(seen.lock().unwrap().is_empty());
        assert_eq!(agent.history().len(), 1);
    }

    #[tokio::test]
    async fn cancel_before_the_summary_returns_leaves_history() {
        let (entered_tx, entered_rx) = oneshot::channel();
        let dropped = Arc::new(AtomicBool::new(false));
        let mut router = Router::new();
        router.register(Box::new(BlockingComplete {
            entered: Mutex::new(Some(entered_tx)),
            dropped: Arc::clone(&dropped),
        }));
        let mut agent = Agent::new(router, Vec::new());
        agent.push_history(Message::user_text("hi"));
        let cancel = CancellationToken::new();
        let flag = cancel.clone();
        tokio::spawn(async move {
            entered_rx.await.ok();
            flag.cancel();
        });

        let err = tokio::time::timeout(Duration::from_secs(2), agent.compact(&cancel))
            .await
            .expect("cancel should abort the summary before it returns")
            .unwrap_err();

        assert!(err.is_cancelled());
        assert!(
            dropped.load(Ordering::SeqCst),
            "the request future was dropped"
        );
        assert_eq!(text_of(agent.history().next().unwrap()), "hi");
    }

    #[tokio::test]
    async fn cancel_during_summary_stream_leaves_history() {
        const PARTIAL: &str = "partial summary token";
        let (entered_tx, entered_rx) = oneshot::channel();
        let dropped = Arc::new(AtomicBool::new(false));
        let mut router = Router::new();
        router.register(Box::new(HangingStream {
            events: summary_prefix(PARTIAL),
            entered: Mutex::new(Some(entered_tx)),
            dropped: Arc::clone(&dropped),
        }));
        let mut agent = Agent::new(router, Vec::new());
        agent.push_history(Message::user_text("hi"));
        let cancel = CancellationToken::new();
        let flag = cancel.clone();
        tokio::spawn(async move {
            entered_rx.await.ok();
            flag.cancel();
        });

        let err = tokio::time::timeout(Duration::from_secs(2), agent.compact(&cancel))
            .await
            .expect("cancel should abort the summary mid-stream")
            .unwrap_err();

        assert!(err.is_cancelled());
        assert!(dropped.load(Ordering::SeqCst), "the stream was dropped");
        let history: Vec<_> = agent.history().collect();
        assert_eq!(history.len(), 1);
        assert_eq!(text_of(history[0]), "hi");
        assert!(!text_of(history[0]).contains(PARTIAL));
    }

    #[tokio::test]
    async fn incomplete_stream_cannot_replace_user_constraints_or_extract_memory() {
        for reason in [
            StopReason::MaxTokens,
            StopReason::ToolUse,
            StopReason::EndTurn,
        ] {
            let mut router = Router::new();
            let mut events = summary_prefix("partial handoff\nOVEN_MEMORY_JSON=[]");
            events.push(StreamEvent::ContentBlockStop { index: 0 });
            if reason == StopReason::EndTurn {
                // Some providers report a normal stop alongside a tool call.
                events.push(StreamEvent::ContentBlockStart {
                    index: 1,
                    block: ContentBlock::tool_use("call", "read", serde_json::json!({})),
                });
                events.push(StreamEvent::ContentBlockStop { index: 1 });
            }
            events.push(StreamEvent::MessageDelta {
                stop_reason: Some(reason),
                usage: Some(summary_usage()),
            });
            events.push(StreamEvent::MessageStop);
            router.register(Box::new(FinishedStream { events }));
            let mut agent = Agent::new(router, Vec::new());
            let original = "只保留原名「青松-35B」，不用保留样本。";
            agent.push_history(Message::user_text(original));
            assert!(
                agent
                    .compact_with_memory(&CancellationToken::new(), true)
                    .await
                    .is_err()
            );
            assert_eq!(agent.history().len(), 1);
            assert_eq!(text_of(agent.history().next().unwrap()), original);
        }
    }

    #[tokio::test]
    async fn streamed_summary_replaces_history() {
        let mut router = Router::new();
        router.register(Box::new(FinishedStream {
            events: summary_events("the summary"),
        }));
        let mut agent = Agent::new(router, Vec::new());
        agent.push_history(Message::user_text("do the thing"));

        let stats = agent.compact(&CancellationToken::new()).await.unwrap();

        assert_eq!(stats.before_tokens, 90_000);
        assert_eq!(stats.after_tokens, 500);
        let history: Vec<_> = agent.history().collect();
        assert_eq!(history.len(), 1);
        assert!(text_of(history[0]).contains("the summary"));
    }

    fn summary_usage() -> Usage {
        Usage {
            input_tokens: 90_000,
            output_tokens: 500,
            cache_read_tokens: Some(10_000),
            reasoning_tokens: 0,
        }
    }

    fn summary_prefix(text: &str) -> Vec<StreamEvent> {
        vec![
            StreamEvent::MessageStart {
                id: "r1".into(),
                model: "mock".into(),
            },
            StreamEvent::ContentBlockStart {
                index: 0,
                block: ContentBlock::text(""),
            },
            StreamEvent::ContentBlockDelta {
                index: 0,
                delta: Delta::TextDelta { text: text.into() },
            },
        ]
    }

    fn summary_events(text: &str) -> Vec<StreamEvent> {
        let mut events = summary_prefix(text);
        events.push(StreamEvent::ContentBlockStop { index: 0 });
        events.push(StreamEvent::MessageDelta {
            stop_reason: Some(StopReason::EndTurn),
            usage: Some(summary_usage()),
        });
        events.push(StreamEvent::MessageStop);
        events
    }

    struct DropFlag(Arc<AtomicBool>);

    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    struct BlockingComplete {
        entered: Mutex<Option<oneshot::Sender<()>>>,
        dropped: Arc<AtomicBool>,
    }

    #[async_trait]
    impl Provider for BlockingComplete {
        async fn complete(
            &self,
            _req: &Request,
            _options: &CallOptions,
        ) -> Result<Response, ProviderError> {
            let _flag = DropFlag(Arc::clone(&self.dropped));
            if let Some(entered) = self.entered.lock().unwrap().take() {
                let _ = entered.send(());
            }
            std::future::pending().await
        }

        async fn stream(
            &self,
            _req: &Request,
            _options: &CallOptions,
        ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
            Err(ProviderError::Api {
                status: 500,
                body: "no stream".into(),
            })
        }

        fn resolve_model(&self, id: &ModelId) -> Option<&ModelInfo> {
            ModelInfo::non_streaming(&self.provider_name(), id)
        }

        fn provider_name(&self) -> ProviderName {
            ProviderName::Custom("block".into())
        }
    }

    struct HangingStream {
        events: Vec<StreamEvent>,
        entered: Mutex<Option<oneshot::Sender<()>>>,
        dropped: Arc<AtomicBool>,
    }

    #[async_trait]
    impl Provider for HangingStream {
        async fn complete(
            &self,
            _req: &Request,
            _options: &CallOptions,
        ) -> Result<Response, ProviderError> {
            Err(ProviderError::Api {
                status: 500,
                body: "complete disabled".into(),
            })
        }

        async fn stream(
            &self,
            _req: &Request,
            _options: &CallOptions,
        ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
            let events = self.events.clone();
            let entered = self.entered.lock().unwrap().take();
            let dropped = Arc::clone(&self.dropped);
            Ok(Box::pin(HangAfter {
                events: events.into(),
                entered,
                flag: Some(DropFlag(dropped)),
            }))
        }

        fn resolve_model(&self, _id: &ModelId) -> Option<&ModelInfo> {
            None
        }

        fn provider_name(&self) -> ProviderName {
            ProviderName::Custom("hang".into())
        }
    }

    struct HangAfter {
        events: std::collections::VecDeque<StreamEvent>,
        entered: Option<oneshot::Sender<()>>,
        flag: Option<DropFlag>,
    }

    impl Stream for HangAfter {
        type Item = Result<StreamEvent, ProviderError>;

        fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            let this = self.get_mut();
            if let Some(event) = this.events.pop_front() {
                return Poll::Ready(Some(Ok(event)));
            }
            if let Some(entered) = this.entered.take() {
                let _ = entered.send(());
            }
            Poll::Pending
        }
    }

    impl Drop for HangAfter {
        fn drop(&mut self) {
            self.flag.take();
        }
    }

    struct FinishedStream {
        events: Vec<StreamEvent>,
    }

    #[async_trait]
    impl Provider for FinishedStream {
        async fn complete(
            &self,
            _req: &Request,
            _options: &CallOptions,
        ) -> Result<Response, ProviderError> {
            Err(ProviderError::Api {
                status: 500,
                body: "complete disabled".into(),
            })
        }

        async fn stream(
            &self,
            _req: &Request,
            _options: &CallOptions,
        ) -> Result<BoxStream<'static, Result<StreamEvent, ProviderError>>, ProviderError> {
            let events = self.events.clone();
            Ok(Box::pin(futures::stream::iter(events.into_iter().map(Ok))))
        }

        fn resolve_model(&self, _id: &ModelId) -> Option<&ModelInfo> {
            None
        }

        fn provider_name(&self) -> ProviderName {
            ProviderName::Custom("stream".into())
        }
    }
}
