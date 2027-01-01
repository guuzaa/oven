//! One provider round trip and the tools it asked for.
//!
//! [`Agent::step`] is one round trip; [`Agent::run`] and [`Agent::resume`]
//! are the loop policy that keeps stepping until the provider stops asking
//! for tools.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::Instant;

use futures::stream::FuturesUnordered;
use futures::{FutureExt, StreamExt};
use oven_llm::{
    ContentBlock, ContextBreakdown, ImageRef, Message, Response, StopReason, ToolUse, Usage,
};

use super::Agent;
use super::notify::{MAX_TOOL_OUTPUT_BYTES, call_duration, truncate};
use super::request::ProviderReply;
use crate::core::subagent::notice_message;
use crate::core::tool::{Tool, suggest};
use crate::core::turn::FinishDecision;
use crate::core::turn::{PendingInput, Step, StepCall, TurnContext, TurnOutput};
use crate::core::view::{ToolEffect, ToolOutcome};
use oven_plugin::checklist::Phase;
use oven_proto::EventSink;
use oven_proto::TodoList;
use oven_proto::ToolAccess;
use oven_proto::ToolCallId;
use oven_proto::ToolView;
use oven_proto::{AGENT_TARGET, AgentError, Code, MAX_ITERS_EXCEEDED};
use oven_proto::{AgentEvent, CallOutcome, ToolEvent, ToolResult, TurnEvent};
use oven_proto::{ApprovalDecision, LoopLimitDecision};

const TOOL_PANIC: &str = "internal tool error";
/// Prefix of the tool error returned when a call's arguments are not JSON.
pub(super) const INVALID_JSON_ARGUMENTS: &str = "invalid JSON arguments";
/// The reply was cut off by the model's output token limit.
pub const REPLY_CUT_OFF: &str = "the reply was cut off by the model's output token limit";
/// The reply carries no answer at all.
pub const REPLY_EMPTY: &str = "the model returned no answer";
/// A turn was resumed with nothing waiting in its inbox to answer.
pub(super) const NOTHING_TO_RESUME: &str = "nothing is waiting for the agent to answer";

/// Why a reply cannot end the turn: it was cut off, or it says nothing.
///
/// A step with no tool call ends the turn, so a reply that carries neither
/// text nor a tool call would end it with nothing to show. The provider
/// stopped early — a proxy, a content filter, a reply cut off by the output
/// token limit — and the turn has to say so instead of reporting success.
fn reply_problem(response: &Response) -> Option<AgentError> {
    if response.stop_reason == Some(StopReason::MaxTokens) {
        return Some(AgentError::with_code(Code::ReplyCutOff, REPLY_CUT_OFF));
    }
    if !response.has_tool_calls()
        && !response.content.iter().any(
            |block| matches!(block, ContentBlock::Text { text } if !text.trim_start().is_empty()),
        )
    {
        return Some(AgentError::with_code(Code::ReplyEmpty, REPLY_EMPTY));
    }
    None
}

impl Agent {
    /// One provider round trip: ask, commit the reply, run the tools it asked
    /// for. [`Agent::run`] is one loop policy over this; a strategy of its own
    /// drives it step by step instead, and reads the returned [`Step`] to
    /// decide what to do next.
    ///
    /// The calls of one step run at the same time. That is what the system
    /// prompt promises the model when it asks it to batch independent calls,
    /// and it is the difference between three subagents working in parallel
    /// and three subagents working one after another.
    ///
    /// `index` is the step's number in its turn: the caller counts the
    /// steps, and the events it reads back name the step they belong to.
    pub async fn step(
        &mut self,
        sink: &mut impl EventSink,
        ctx: &TurnContext,
        index: usize,
    ) -> Result<Step, AgentError> {
        let mut step = ctx.for_step(self.selection());
        self.step_with_context(sink, &mut step, index, None).await
    }

    async fn step_with_context(
        &mut self,
        sink: &mut impl EventSink,
        step: &mut TurnContext,
        index: usize,
        prompt_start: Option<usize>,
    ) -> Result<Step, AgentError> {
        step.refresh()?;
        self.refresh_groups();
        self.refresh_frontend();
        self.selection = step.selection_snapshot();
        let requested = self.model();
        step.images.router = Some(self.router_handle());
        sink.emit(AgentEvent::Turn(TurnEvent::StepStarted {
            index,
            model: Some(requested.to_string()),
        }));
        let pending = step.images.pending.lock().unwrap().take();
        let image = match pending {
            Some((model, data)) if model == requested && step.supports_vision() => Some(data),
            Some(_) => {
                let text = "Screenshot not sent. The selected model or its vision support changed."
                    .to_owned();
                self.history.push(notice_message(&text));
                sink.emit(AgentEvent::Turn(TurnEvent::NoticeAppended { text }));
                None
            }
            None => None,
        };
        let mut context = match &step.hooks {
            Some(hooks) => hooks.context(step, index).await?,
            None => Default::default(),
        };
        context
            .prefer_tools
            .extend(step.prefer_tools.iter().cloned());
        if let Some(extra) = &step.continuation {
            if !context.instruction.is_empty() {
                context.instruction.push('\n');
            }
            context.instruction.push_str(extra);
        }
        let title = if index == 1 {
            step.conversation_title.take()
        } else {
            None
        };
        let (reply, provider_ms) = self
            .complete_response(step, &context, image, title, sink)
            .await
            .inspect_err(|error| {
                // Only the first request is safe to retry from the composer.
                // Later steps may already have produced tool side effects.
                if !error.is_cancelled()
                    && let Some(start) = prompt_start
                {
                    self.history.truncate(start);
                    self.history.note_committed();
                    self.reset_discovery();
                }
            })?;
        let (response, thinking, estimate) = match reply {
            ProviderReply::Complete {
                response,
                thinking,
                estimate,
            } => (response, thinking, estimate),
            ProviderReply::Steered { text, inputs } => {
                if !text.trim().is_empty() {
                    self.history
                        .push_answer(Message::assistant_text(text.clone()), requested.as_str());
                }
                self.append_inputs(inputs, sink);
                return Ok(Step {
                    text,
                    calls: Vec::new(),
                    steered: true,
                    usage: None,
                    provider_ms,
                });
            }
        };
        if let Some(error) = reply_problem(&response) {
            sink.emit(AgentEvent::Turn(TurnEvent::StepRejected {
                index,
                error: error.clone(),
                stop_reason: response.stop_reason,
                blocks: response.content.len(),
                usage: response.usage,
                provider_ms,
            }));
            return Err(error);
        }
        self.acknowledge_request_notes();

        let plugin_reads = step.hooks.as_ref().is_some_and(|h| h.needs_read_tools());
        if step.mode() == oven_proto::AgentMode::Ptc || plugin_reads {
            step.host_scope = context.tools.clone().map(Arc::new);
        }
        if plugin_reads {
            let tools = self.tools[..self.builtin_count]
                .iter()
                .filter(|t| {
                    t.allow_plugin_read() && step.allows(t.name()) && context.allows(t.name())
                })
                .cloned()
                .collect();
            step.reads = Some(Arc::new(crate::core::turn::ReadTools(tools)));
        }
        let text = response.text();
        let usage = response.usage;
        let planned = self.plan_calls(&response, &context);
        // Retain the qualified selection when the provider echoes its wire ID.
        // A resolved alias can instead identify a more specific model.
        let model = match response.model.trim() {
            "" => requested.as_str(),
            id if id == requested.wire_id() => requested.as_str(),
            id => id,
        };
        self.history
            .push_answer(Message::assistant(response.content), model);
        for (ordinal, call) in planned.iter().enumerate() {
            if call.name == "task" {
                self.history.record_task(call.call_id, ordinal);
            }
        }
        if let Some((started_at, duration_ms)) = thinking {
            self.history.record_thinking(started_at, duration_ms);
        }
        if let Some(usage) = &usage {
            let breakdown = estimate.calibrate(*usage);
            self.history.record_response(usage, breakdown);
            sink.emit(AgentEvent::Usage {
                usage: *usage,
                breakdown,
            });
        }

        let calls = if planned.is_empty() {
            // Leave notices in the inbox so they can start a new turn.
            Vec::new()
        } else {
            // A control message may have arrived while the provider was streaming.
            step.refresh()?;
            self.selection = step.selection_snapshot();
            let gates = gate_calls(&planned, step).await?;
            let records = run_calls(&planned, gates, step, sink).await;
            let (calls, wrote_todo) = self.commit_calls(&planned, records, sink);
            self.append_pending(step, sink);
            self.todo_misses = self.checklist_decision(Phase::Round, wrote_todo).misses;
            calls
        };
        Ok(Step {
            text,
            calls,
            steered: false,
            usage,
            provider_ms,
        })
    }

    /// What reached the turn while its tools ran rides along with the
    /// results the next provider request uploads. A notice that outlived
    /// the turn it belongs to is told to this one: it still describes
    /// something the model asked for. `false` when nothing was waiting.
    fn append_pending(&mut self, ctx: &TurnContext, sink: &mut impl EventSink) -> bool {
        self.append_inputs(ctx.take_pending(), sink)
    }

    fn append_inputs(&mut self, pending: Vec<PendingInput>, sink: &mut impl EventSink) -> bool {
        let appended = !pending.is_empty();
        for input in pending {
            match input {
                PendingInput::User { id, text } => {
                    self.history.push(Message::user_text(text.clone()));
                    sink.emit(AgentEvent::Turn(TurnEvent::UserAppended {
                        id: Some(id),
                        text,
                    }));
                }
                PendingInput::Notice { text } => {
                    self.history.push(notice_message(&text));
                    sink.emit(AgentEvent::Turn(TurnEvent::NoticeAppended { text }));
                }
                PendingInput::Watch { text } => self.append_watch(text, sink),
            }
        }
        appended
    }

    fn append_watch(&mut self, text: String, sink: &mut impl EventSink) {
        self.history
            .push(Message::user_text(format!("{} {text}", crate::WATCH_MARK)));
        sink.emit(AgentEvent::Turn(TurnEvent::NoticeAppended { text }));
    }

    /// Resolves the response's calls against the mounted tools before any of
    /// them runs.
    fn plan_calls(&self, response: &Response, options: &crate::StepOptions) -> Vec<PlannedCall> {
        response
            .tool_calls()
            .map(|call| {
                catch_unwind(AssertUnwindSafe(|| self.plan_call(call, options))).unwrap_or_else(
                    |_| PlannedCall {
                        id: call.id().to_string(),
                        call_id: ToolCallId::next(),
                        name: call.name().to_owned(),
                        input: serde_json::Value::Null,
                        view: ToolView::named(call.name()),
                        todos: None,
                        exclusive: false,
                        argument_error: Some(tool_panic(call.name(), "plan")),
                        suggestion: None,
                        tool: None,
                    },
                )
            })
            .collect()
    }

    fn plan_call(&self, call: &ToolUse, options: &crate::StepOptions) -> PlannedCall {
        let mut name = call.name().to_owned();
        let mut input = call.input().clone();
        let resolved = call
            .arguments()
            .map_err(|_| INVALID_JSON_ARGUMENTS.to_string())
            .and_then(|_| self.resolve_discovery(&mut name, &mut input, options));
        let argument_error = resolved.as_ref().err().cloned();
        let tool = resolved.ok().and_then(|gateway| {
            gateway.or_else(|| {
                self.tools
                    .iter()
                    .find(|t| t.name() == name && self.visible(t.as_ref(), options))
                    .cloned()
            })
        });
        let suggestion = if tool.is_none() && argument_error.is_none() {
            suggest(
                &name,
                self.tools
                    .iter()
                    .filter(|t| self.visible(t.as_ref(), options))
                    .map(|t| t.name()),
            )
        } else {
            None
        };
        let caps = tool.as_ref().map(|tool| tool.caps());
        let view = tool
            .as_ref()
            .map_or_else(|| ToolView::named(&name), |tool| tool.view(&input));
        // The original arguments stay in history. Only presentation consumes the title.
        if view.activity_title.is_some()
            && let Some(args) = input.as_object_mut()
        {
            args.remove("activity_title");
        }
        let todos = tool
            .as_ref()
            .and_then(|tool| tool.effect(&input))
            .map(|effect| match effect {
                ToolEffect::Todos(list) => list,
            });
        PlannedCall {
            id: call.id().to_string(),
            call_id: ToolCallId::next(),
            view,
            name,
            input,
            todos,
            exclusive: caps.is_some_and(|caps| caps.exclusive),
            argument_error,
            suggestion: suggestion.map(str::to_string),
            tool,
        }
    }

    /// Writes what each call left behind, in the order the model asked for it:
    /// a provider expects one tool result per call, in that order.
    fn commit_calls(
        &mut self,
        planned: &[PlannedCall],
        records: Vec<CallRecord>,
        sink: &mut impl EventSink,
    ) -> (Vec<StepCall>, bool) {
        let mut calls = Vec::with_capacity(planned.len());
        let mut wrote_todo = false;
        for (call, record) in planned.iter().zip(records) {
            calls.push(StepCall {
                call_id: call.call_id,
                name: call.name.clone(),
                outcome: record.outcome,
            });
            if !record.is_error {
                wrote_todo |= self.commit_todo(call, sink);
            }
            self.history.push(Message::tool_result_with_images(
                call.id.clone(),
                record.summary,
                record.is_error,
                record.images,
            ));
        }
        (calls, wrote_todo)
    }

    /// A call that leaves a checklist replaces it with what its arguments say.
    fn commit_todo(&mut self, call: &PlannedCall, sink: &mut impl EventSink) -> bool {
        let Some(list) = call.todos.clone() else {
            return false;
        };
        self.todos = list.clone();
        self.todo_written_this_turn = true;
        self.todo_notice = true;
        sink.emit(AgentEvent::TodosChanged { todos: list });
        true
    }

    pub async fn run(
        &mut self,
        input: impl Into<String>,
        ctx: &TurnContext,
        sink: &mut impl EventSink,
    ) -> Result<TurnOutput, AgentError> {
        self.drive(Some(Message::user_text(input)), ctx, sink).await
    }

    pub async fn run_images(
        &mut self,
        text: String,
        images: Vec<oven_llm::ImageRef>,
        ctx: &TurnContext,
        sink: &mut impl EventSink,
    ) -> Result<TurnOutput, AgentError> {
        let mut blocks = Vec::new();
        if !text.trim().is_empty() {
            blocks.push(oven_llm::ContentBlock::text(text));
        }
        blocks.extend(
            images
                .into_iter()
                .map(|image| oven_llm::ContentBlock::Image {
                    source: oven_llm::ImageSource::Asset(image),
                }),
        );
        self.drive(Some(Message::user(blocks)), ctx, sink).await
    }

    /// A turn opened by what is waiting in the inbox rather than by a
    /// prompt: a subagent that finished while nobody was talking to the
    /// agent. Fails without asking the provider anything when the inbox is
    /// empty.
    pub async fn resume(
        &mut self,
        ctx: &TurnContext,
        sink: &mut impl EventSink,
    ) -> Result<TurnOutput, AgentError> {
        self.drive(None, ctx, sink).await
    }

    #[tracing::instrument(name = "agent.turn", skip_all, fields(turn_id = ctx.turn_id.0, model = %self.model()))]
    async fn drive(
        &mut self,
        prompt: Option<Message>,
        ctx: &TurnContext,
        sink: &mut impl EventSink,
    ) -> Result<TurnOutput, AgentError> {
        sink.emit(AgentEvent::Turn(TurnEvent::Started));

        self.todo_written_this_turn = false;
        self.dismiss_finished_todos(sink);
        let policy = ctx.policy();
        // The prefix already on disk (or empty) stays if this turn is cancelled
        // before its future is polled.
        self.history.note_committed();
        let mut pending_candidate = None;
        if prompt.is_some() {
            for text in ctx.take_watch_notices() {
                self.append_watch(text, sink);
            }
        }
        let mut prompt_start = prompt.as_ref().map(|_| self.history.messages().len());
        let turn = async {
            match prompt {
                Some(input) => self.history.push(input),
                None if self.append_pending(ctx, sink) => {}
                None => return Err(AgentError::from(NOTHING_TO_RESUME)),
            }
            self.history.note_committed();

            let mut turn_ctx = ctx.clone();
            if let Some(hooks) = &ctx.hooks {
                let extra = hooks.before_turn(ctx).await;
                if !extra.is_empty() {
                    turn_ctx.instructions = Some(match &ctx.instructions {
                        Some(s) => format!("{s}\n{extra}").into(),
                        None => extra.into(),
                    });
                }
            }
            let mut index = 0;
            loop {
                for _ in 0..policy.max_iters {
                    index += 1;
                    let mut step_ctx = turn_ctx.for_step(self.selection());
                    let step = self
                        .step_with_context(sink, &mut step_ctx, index, prompt_start.take())
                        .await?;
                    turn_ctx.continuation = None;
                    let mut stop = step.stop();
                    let mut sources = Vec::new();
                    if !step.is_final() {
                        self.history.note_committed();
                    }
                    if let Some(hooks) = &turn_ctx.hooks {
                        if step.is_final() {
                            pending_candidate = Some((index, step.provider_ms));
                        }
                        hooks.after_step(&step_ctx, index, &step).await;
                        if step.is_final() {
                            let decision = hooks.finish(&step_ctx, index, &step).await;
                            if ctx.cancellation.is_cancelled() {
                                return Err(AgentError::cancelled());
                            }
                            pending_candidate = None;
                            match decision {
                                FinishDecision::Accept => {}
                                FinishDecision::Continue(text, origins) => {
                                    sources = origins;
                                    stop = oven_proto::StepStop::ContinuationRequested;
                                    turn_ctx.continuation = Some(text.into());
                                    self.append_pending(ctx, sink);
                                }
                                FinishDecision::Abort(source) => {
                                    self.history.drop_uncommitted();
                                    let error = format!(
                                        "plugin {} stopped turn: {}",
                                        source.plugin_id,
                                        source.reason.as_deref().unwrap_or("no reason supplied")
                                    );
                                    sink.emit(AgentEvent::Turn(TurnEvent::StepFinished {
                                        index,
                                        stop: oven_proto::StepStop::CandidateDiscarded,
                                        provider_ms: step.provider_ms,
                                        sources: vec![source],
                                    }));
                                    return Err(AgentError::from(error));
                                }
                            }
                        }
                    }
                    if step.is_final() {
                        self.history.note_committed();
                    }
                    sink.emit(AgentEvent::Turn(TurnEvent::StepFinished {
                        index,
                        stop,
                        sources,
                        provider_ms: step.provider_ms,
                    }));
                    if stop == oven_proto::StepStop::FinalAnswer {
                        let usage = self.last_turn_usage();
                        let duration_ms = self.history.elapsed_ms();
                        sink.emit(AgentEvent::Turn(TurnEvent::Completed {
                            usage,
                            duration_ms,
                        }));
                        return Ok(TurnOutput {
                            response: Message::assistant_text(step.text),
                            usage,
                        });
                    }
                }
                match self.ask_loop_continue(ctx).await? {
                    LoopLimitDecision::Continue => {}
                    LoopLimitDecision::Exit => {
                        return Err(AgentError::max_iters_exceeded());
                    }
                }
            }
        };

        let result = {
            tokio::pin!(turn);
            tokio::select! {
                biased;
                () = ctx.cancellation.cancelled() => Err(AgentError::cancelled()),
                res = &mut turn => res,
            }
        };

        if let Err(error) = &result {
            self.history.drop_uncommitted();
            if let Some((index, provider_ms)) = pending_candidate {
                sink.emit(AgentEvent::Turn(TurnEvent::StepFinished {
                    index,
                    stop: oven_proto::StepStop::CandidateDiscarded,
                    provider_ms,
                    sources: Vec::new(),
                }));
            }
            let duration_ms = self.history.elapsed_ms();
            if error.is_cancelled() {
                sink.emit(AgentEvent::Turn(TurnEvent::Cancelled { duration_ms }));
            } else {
                sink.emit(AgentEvent::Turn(TurnEvent::Failed {
                    error: error.clone(),
                    duration_ms,
                }));
            }
        }
        result
    }

    async fn ask_loop_continue(&self, ctx: &TurnContext) -> Result<LoopLimitDecision, AgentError> {
        let max_iters = ctx.policy().max_iters;
        if !ctx.has_user() {
            return Err(AgentError::max_iters_exceeded());
        }
        tracing::warn!(target: AGENT_TARGET, max_iters, "{MAX_ITERS_EXCEEDED}");
        match ctx.request_loop_continue(max_iters).await {
            Some(decision) => Ok(decision),
            None => Err(AgentError::cancelled()),
        }
    }

    pub fn context_breakdown(&self) -> Option<ContextBreakdown> {
        self.history.context_breakdown()
    }

    /// Token usage of the last user turn.
    #[inline]
    pub fn last_turn_usage(&self) -> Usage {
        self.history.last_turn_usage()
    }
}

/// One tool call from a response, resolved against the mounted tools before
/// anything runs.
struct PlannedCall {
    /// The provider's id for the call, echoed back with its result.
    id: String,
    call_id: ToolCallId,
    name: String,
    input: serde_json::Value,
    view: ToolView,
    /// The checklist this call stands for. `None` when the call leaves no
    /// checklist behind, or its arguments do not describe a valid list.
    todos: Option<TodoList>,
    /// Whether this call has to run on its own. A tool that rewrites a file
    /// from what it read would otherwise lose one of two edits to the same
    /// file, and a tool that asks the user something would lose the question.
    exclusive: bool,
    /// Set when the tool arguments are not valid JSON. The call never runs.
    argument_error: Option<String>,
    /// The mounted tool the name most likely meant, when the name is not
    /// mounted at all.
    suggestion: Option<String>,
    tool: Option<Arc<dyn Tool>>,
}

/// What a call may do: run with the tool it resolved to, or report without
/// running anything.
enum Gate {
    Run { tool: Arc<dyn Tool>, approved: bool },
    Refused(ToolResult),
}

fn tool_panic(name: &str, stage: &str) -> String {
    tracing::error!(target: AGENT_TARGET, tool = name, stage, "tool panicked");
    format!("{TOOL_PANIC} in {name} during {stage}")
}

fn failed(error: String) -> ToolResult {
    ToolResult::Failed {
        output: Some(truncate(format!("error: {error}"), MAX_TOOL_OUTPUT_BYTES)),
        error,
    }
}

struct Execution {
    result: ToolResult,
    detail: Option<String>,
    images: Vec<ImageRef>,
    duration_ms: u64,
}

impl Execution {
    fn rejected(reason: &str) -> Self {
        Self {
            result: ToolResult::Rejected {
                reason: reason.into(),
            },
            detail: None,
            images: Vec::new(),
            duration_ms: 0,
        }
    }
}

/// Measure time in the tool, excluding the wait for an execution slot.
async fn run_tool(
    name: &str,
    tool: &Arc<dyn Tool>,
    input: &serde_json::Value,
    cx: &mut TurnContext,
    approved: bool,
) -> Execution {
    let started = Instant::now();
    AssertUnwindSafe(execute_tool(tool, input, cx, approved, started))
        .catch_unwind()
        .await
        .unwrap_or_else(|_| Execution {
            result: failed(tool_panic(name, "execution")),
            detail: None,
            images: Vec::new(),
            duration_ms: call_duration(started),
        })
}

async fn execute_tool(
    tool: &Arc<dyn Tool>,
    input: &serde_json::Value,
    cx: &mut TurnContext,
    approved: bool,
    started: Instant,
) -> Execution {
    // An earlier approval or an exclusive tool can delay this call. Recheck
    // after acquiring its execution slot, before any side effects.
    if cx.refresh().is_err() {
        return Execution::rejected("turn cancelled before execution");
    }
    let access = cx.tool_access(tool.caps().permission);
    if !tool.available_in(cx.permissions(), cx.ask_restricted())
        || (tool.name() != "tool_search" && !cx.allows(tool.name()))
        || (tool.caps().plan_only && !cx.selection_snapshot().offer_plan_tools())
        || access == ToolAccess::Hidden
        || (access == ToolAccess::RequiresApproval && !approved && !tool.approval_at_host())
    {
        return Execution::rejected("tool permission changed before execution");
    }
    cx.rejection = tool.approval_at_host().then(Default::default);
    let outcome = cx
        .cancellation
        .run_until_cancelled(tool.run(input, cx))
        .await
        .unwrap_or_else(|| Err(AgentError::cancelled()));
    let result = match outcome {
        Ok(ToolOutcome {
            output,
            detail,
            images,
        }) => {
            return Execution {
                result: ToolResult::Success {
                    output: truncate(output, MAX_TOOL_OUTPUT_BYTES),
                },
                detail,
                images,
                duration_ms: call_duration(started),
            };
        }
        Err(error) if error.is_cancelled() => ToolResult::Cancelled,
        Err(_) if let Some(reason) = cx.rejection.as_ref().and_then(|r| r.get()) => {
            ToolResult::Rejected {
                reason: reason.clone(),
            }
        }
        Err(error) => {
            let name = tool.name();
            let reason = error
                .message
                .trim_start_matches(format!("{name}: ").as_str());
            let output = truncate(
                format!("Tool {name} failed: {reason}"),
                MAX_TOOL_OUTPUT_BYTES,
            );
            ToolResult::Failed {
                error: error.message,
                output: Some(output),
            }
        }
    };
    Execution {
        result,
        detail: None,
        images: Vec::new(),
        duration_ms: call_duration(started),
    }
}

/// What a finished call leaves for the commit phase. The output is kept as
/// the string the history needs rather than the whole result, which the
/// transcript has already been handed.
struct CallRecord {
    summary: String,
    images: Vec<ImageRef>,
    is_error: bool,
    outcome: CallOutcome,
}

impl CallRecord {
    fn of(result: &ToolResult) -> Self {
        Self {
            summary: result.output().to_string(),
            images: Vec::new(),
            is_error: !result.is_success(),
            outcome: result.outcome(),
        }
    }
}

/// Decides what each call may do. Approvals are asked one at a time and in
/// the order the model asked: a frontend answers a single prompt at a time,
/// so asking for them all at once would strand every answer but one.
async fn gate_calls(planned: &[PlannedCall], ctx: &TurnContext) -> Result<Vec<Gate>, AgentError> {
    let mut gates = Vec::with_capacity(planned.len());
    for call in planned {
        let gate = AssertUnwindSafe(gate_call(call, ctx))
            .catch_unwind()
            .await
            .unwrap_or_else(|_| Gate::Refused(failed(tool_panic(&call.name, "approval"))));
        if ctx.cancellation.is_cancelled() {
            return Err(AgentError::cancelled());
        }
        gates.push(gate);
    }
    Ok(gates)
}

async fn gate_call(call: &PlannedCall, ctx: &TurnContext) -> Gate {
    if let Some(error) = &call.argument_error {
        tracing::warn!(target: AGENT_TARGET, tool = %call.name, %error, "tool call rejected before dispatch");
        return Gate::Refused(failed(error.clone()));
    }
    let Some(tool) = call.tool.clone() else {
        let reason = match &call.suggestion {
            Some(suggestion) => {
                format!("unknown tool: {}. Did you mean {}?", call.name, suggestion)
            }
            None => format!("unknown tool: {}", call.name),
        };
        return Gate::Refused(ToolResult::Rejected { reason });
    };
    gate_tool(tool, call.call_id, &call.input, ctx).await
}

async fn gate_tool(
    tool: Arc<dyn Tool>,
    call_id: ToolCallId,
    input: &serde_json::Value,
    ctx: &TurnContext,
) -> Gate {
    if let Some(hooks) = &ctx.hooks {
        let hook = ctx.for_tool(call_id);
        let decision = hook
            .cancellation
            .run_until_cancelled(hooks.before_tool(&hook, tool.name(), input))
            .await;
        match decision {
            Some(Ok(())) if !hook.cancellation.is_cancelled() => {}
            Some(Err(reason)) => return Gate::Refused(ToolResult::Rejected { reason }),
            _ => {
                return Gate::Refused(ToolResult::Rejected {
                    reason: "tool approval cancelled".into(),
                });
            }
        }
    }
    match ctx.tool_access(tool.caps().permission) {
        ToolAccess::Hidden => Gate::Refused(ToolResult::Rejected {
            reason: format!("tool '{}' is unavailable in Ask mode", tool.name()),
        }),
        ToolAccess::RequiresApproval if !tool.approval_at_host() => {
            match ctx
                .approve(call_id, tool.name().to_owned(), tool.request_view(input))
                .await
            {
                Some(ApprovalDecision::Approved) => Gate::Run {
                    tool,
                    approved: true,
                },
                Some(_) => Gate::Refused(ToolResult::Rejected {
                    reason: TurnContext::DECLINED.into(),
                }),
                None => Gate::Refused(ToolResult::Rejected {
                    reason: "tool execution was not performed: approval unavailable".into(),
                }),
            }
        }
        ToolAccess::RequiresApproval | ToolAccess::Allowed => Gate::Run {
            tool,
            approved: false,
        },
    }
}

/// Runs everything the gates allowed. `Started` is reported for all of them
/// first so a frontend shows what is in flight; `Finished` follows as each
/// call actually lands, which is not the order they started in.
///
/// Calls run at the same time except for the tools that declare themselves
/// exclusive, which take a turn each: two edits to one file must see each
/// other's work, and two questions would leave the first one unanswered.
///
/// An exclusive call runs on its own, not just away from the other
/// exclusive ones: it takes the write lock, and the calls that share the
/// read lock wait for it. A file write beside a file read would otherwise
/// read the file before the write landed.
///
/// Every call leaves a record, in the order the model asked for them, so a
/// caller commits a history entry per call without re-checking which ran.
async fn run_calls(
    planned: &[PlannedCall],
    gates: Vec<Gate>,
    ctx: &TurnContext,
    sink: &mut impl EventSink,
) -> Vec<CallRecord> {
    let mut pending: Vec<Option<CallRecord>> = planned.iter().map(|_| None).collect();
    let mut running = FuturesUnordered::new();
    let lock = Arc::new(tokio::sync::RwLock::new(()));
    for (index, (call, gate)) in planned.iter().zip(gates).enumerate() {
        sink.emit(AgentEvent::Tool(ToolEvent::Started {
            call_id: call.call_id,
            name: call.name.clone(),
            view: call.view.clone(),
        }));
        match gate {
            Gate::Refused(result) => {
                pending[index] = Some(CallRecord::of(&result));
                sink.emit(AgentEvent::Tool(ToolEvent::Finished {
                    call_id: call.call_id,
                    name: call.name.clone(),
                    result,
                    detail: None,
                    duration_ms: 0,
                }));
            }
            Gate::Run { tool, approved } => {
                let input = &call.input;
                let mut cx = ctx.for_tool(call.call_id);
                let exclusive = call.exclusive;
                let lock = Arc::clone(&lock);
                running.push(async move {
                    let outcome = if exclusive {
                        let _guard = lock.write().await;
                        run_tool(&call.name, &tool, input, &mut cx, approved).await
                    } else {
                        let _guard = lock.read().await;
                        run_tool(&call.name, &tool, input, &mut cx, approved).await
                    };
                    (index, outcome)
                });
            }
        }
    }

    while let Some((index, execution)) = running.next().await {
        let Execution {
            result,
            detail,
            duration_ms,
            images,
        } = execution;
        let call = &planned[index];
        pending[index] = Some(CallRecord {
            images,
            ..CallRecord::of(&result)
        });
        sink.emit(AgentEvent::Tool(ToolEvent::Finished {
            call_id: call.call_id,
            name: call.name.clone(),
            result,
            detail,
            duration_ms,
        }));
    }
    pending
        .into_iter()
        .enumerate()
        .map(|(index, record)| match record {
            Some(record) => record,
            // A gate that allowed a call the loop never awaited cannot happen:
            // the loop only ends once every running call has landed, so this
            // keeps the promise of one record per call even if that breaks.
            None => {
                let call = &planned[index];
                tracing::error!(target: AGENT_TARGET, tool = %call.name, "a running tool call left no record");
                CallRecord::of(&ToolResult::Failed {
                    error: format!("tool '{}' was never run", call.name),
                    output: Some(format!("tool '{}' was never run", call.name)),
                })
            }
        })
        .collect()
}

impl TurnContext {
    /// Single runs inside the exclusive run_code slot. Only host-selected
    /// built-ins may enter the normal gate and execution path here.
    pub async fn dispatch_ptc(
        &self,
        tool: Arc<dyn Tool>,
        input: &serde_json::Value,
    ) -> Result<(String, Option<String>, u64), String> {
        let name = tool.name().to_owned();
        let required: &[&str] = match name.as_str() {
            oven_proto::APPLY_EDITS => &[oven_proto::APPLY_EDITS, "file_read", "file_edit"],
            "file_write" => &["file_write"],
            "bash" => &["bash"],
            _ => return Err("unsupported PTC operation".into()),
        };
        let id = ToolCallId::next();
        let mut ctx = self.for_tool(id);
        ctx.refresh().map_err(|e| e.message)?;
        if tool.group() != "builtin"
            || ctx.mode() != oven_proto::AgentMode::Ptc
            || ctx.ptc_epoch() != self.ptc_epoch()
            || !required.iter().all(|n| ctx.ptc_allows(n))
        {
            return Err(format!("PTC operation unavailable: {name}"));
        }
        let Execution {
            result,
            detail,
            duration_ms,
            ..
        } = match gate_tool(tool, id, input, &ctx).await {
            Gate::Refused(result) => return Err(result.output().to_owned()),
            Gate::Run { tool, approved } => {
                ctx.refresh().map_err(|e| e.message)?;
                if ctx.ptc_epoch() != self.ptc_epoch() {
                    return Err("PTC operation expired".into());
                }
                run_tool(&name, &tool, input, &mut ctx, approved).await
            }
        };
        match result {
            ToolResult::Success { output } => Ok((output, detail, duration_ms)),
            other => Err(other.output().to_owned()),
        }
    }

    /// Only mounted, explicitly opted-in reads from this step can be delegated.
    pub async fn call_read_tool(
        &self,
        name: &str,
        input: &serde_json::Value,
    ) -> Result<String, String> {
        let (tool, mut ctx) = self.gate_read(name, input).await?;
        match run_tool(name, tool, input, &mut ctx, false).await.result {
            ToolResult::Success { output } => Ok(output),
            other => Err(other.output().to_owned()),
        }
    }

    /// Check a structured read against this step, independently of the
    /// model tool catalog. The legacy call_tool adapter still needs a tool.
    pub async fn authorize_read(
        &self,
        name: &str,
        input: &serde_json::Value,
    ) -> Result<(), String> {
        if self.reads.is_none()
            || !input.is_object()
            || self
                .host_scope
                .as_ref()
                .is_some_and(|names| !names.iter().any(|n| n == name))
        {
            return Err(format!("unavailable plugin read: {name}"));
        }
        let mut ctx = self.for_tool(ToolCallId::next());
        ctx.check_operation(name, oven_proto::ToolPermission::Read)?;
        if let Some(hooks) = &ctx.hooks {
            hooks.before_tool(&ctx, name, input).await?;
        }
        ctx.check_operation(name, oven_proto::ToolPermission::Read)?;
        Ok(())
    }

    async fn gate_read(
        &self,
        name: &str,
        input: &serde_json::Value,
    ) -> Result<(&Arc<dyn Tool>, Self), String> {
        let tool = self
            .reads
            .iter()
            .flat_map(|tools| &tools.0)
            .find(|tool| tool.name() == name)
            .ok_or_else(|| format!("unavailable plugin read tool: {name}"))?;
        let caps = tool.caps();
        if caps.permission != oven_proto::ToolPermission::Read
            || caps.exclusive
            || caps.plan_only
            || !input.is_object()
        {
            return Err("expected a nonexclusive read tool and object arguments".into());
        }
        let mut ctx = self.for_tool(ToolCallId::next());
        ctx.refresh().map_err(|e| e.to_string())?;
        if let Some(hooks) = &ctx.hooks {
            hooks.before_tool(&ctx, name, input).await?;
        }
        ctx.refresh().map_err(|e| e.to_string())?;
        if !ctx.allows(name) {
            return Err("mode no longer permits this read".into());
        }
        Ok((tool, ctx))
    }
}
