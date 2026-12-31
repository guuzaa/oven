//! decoder：将 OpenAI Chat Completions 的 wire 格式响应转换为 domain 层的
//! `Response` / `StreamEvent`。

use crate::provider::blocks::OpenBlocks;
use std::collections::HashMap;

use thiserror::Error;

use super::types::{
    ChatCompletionChunk, ChatCompletionResponse, WireResponseToolCall, WireStreamDelta,
    WireStreamToolCall, WireUsage,
};
use crate::domain::message::{ContentBlock, Role, ToolUse};
use crate::domain::response::{Response, StopReason, Usage};
use crate::domain::stream::{Delta, StreamEvent, StreamPhase};

/// `decode_response`（及后续流式 `StreamDecoder`）的解码失败原因。
#[derive(Debug, Error)]
pub enum CompletionsDecodeError {
    /// wire 响应的 `choices` 字段为空（Requirement 4.1）。
    #[error("response has no choices")]
    MissingChoice,
    /// wire 响应中 choice 的消息角色不是 `"assistant"`（Requirement 4.3）。
    #[error("unexpected message role: {role}")]
    UnexpectedRole { role: String },
    /// 通用 JSON 反序列化错误（例如 SSE chunk 解析失败）。
    #[error("JSON deserialization error: {0}")]
    Json(#[source] serde_json::Error),
    /// 流式状态机在 `AwaitingDone` 之后收到了包含非空 `choices` 的 chunk
    /// （Requirement 5.5）。
    #[error("received data after finish_reason")]
    DataAfterFinish,
    /// 流式状态机在 `Stopped` 之后又被调用（`decode_chunk` 或 `finish`）
    /// （Requirement 5.7）。
    #[error("received data after stream stopped")]
    DataAfterStop,
    /// 流在 provider 说出这一轮为什么停之前就结束了：`[DONE]` 到了，
    /// 但没有 `finish_reason`。回复可能停在半句，把它当成答完的话就是把
    /// 截断的回复当成了模型的答案。
    #[error("stream ended before the model finished")]
    IncompleteStream,
}

/// 将 OpenAI 的 `finish_reason` 字符串映射为 domain 层的 `StopReason`。
///
/// `"stop"` → `EndTurn`，`"tool_calls"` → `ToolUse`，`"length"` →
/// `MaxTokens`，其余任意取值（包括 OpenAI 特有的 `"content_filter"` 等）
/// → `None`（Requirement 4.5）。
pub(crate) fn map_stop_reason(finish_reason: &str) -> Option<StopReason> {
    match finish_reason {
        "stop" => Some(StopReason::EndTurn),
        "tool_calls" => Some(StopReason::ToolUse),
        "length" => Some(StopReason::MaxTokens),
        _ => None,
    }
}

/// 将 OpenAI Chat Completions 的非流式响应体解码为 domain 层的 `Response`。
///
/// - `choices` 为空 → `DecodeError::MissingChoice`
/// - `choices` 多于一个时只取第一个，忽略多余的 choice（与流式行为一致）
/// - 唯一 choice 的消息角色非 `"assistant"` → `DecodeError::UnexpectedRole`
/// - `tool_calls[].function.arguments` 不是合法 JSON 时仍产出 `ToolUse`：
///   原文留在 `raw_arguments`，`input` 为 `{}`，由 agent 作为工具错误交回模型
/// - `usage` 字段（若存在）转换为 `Usage { input_tokens, output_tokens }`
/// - `finish_reason`（若存在）通过 `map_stop_reason` 映射为 `StopReason`
pub(crate) fn decode_response(
    wire: ChatCompletionResponse,
) -> Result<Response, CompletionsDecodeError> {
    // 只处理第一个 choice，忽略多余的 choice。
    let choice = wire
        .choices
        .into_iter()
        .next()
        .ok_or(CompletionsDecodeError::MissingChoice)?;

    if choice.message.role != "assistant" {
        return Err(CompletionsDecodeError::UnexpectedRole {
            role: choice.message.role,
        });
    }

    let mut content = Vec::new();

    if let Some(thinking) = choice.message.reasoning_content
        && !thinking.is_empty()
    {
        content.push(ContentBlock::Thinking { thinking });
    }

    if let Some(text) = choice.message.content {
        content.push(ContentBlock::Text { text });
    }

    if let Some(tool_calls) = choice.message.tool_calls {
        content.extend(tool_calls.into_iter().map(decode_tool_call));
    }

    let usage = wire.usage.map(decode_usage);
    let stop_reason = choice.finish_reason.as_deref().and_then(map_stop_reason);

    Ok(Response {
        id: wire.id,
        model: wire.model,
        role: Role::Assistant,
        content,
        stop_reason,
        usage,
    })
}

/// 将一个响应侧的 `WireResponseToolCall` 解码为 `ContentBlock::ToolUse`。
///
/// wire 上的 `arguments` 原文会逐字节存进 `raw_arguments`：重放该 assistant
/// 消息时 encoder 原样回传，provider 的隐式上下文缓存（按完整匹配缓存单元
/// 判定）才能命中模型输出边界的单元。原文不是合法 JSON 时同样留下，`input`
/// 为 `{}`，重放走紧凑的空对象，调用方把这次调用作为工具错误交回模型。
fn decode_tool_call(tool_call: WireResponseToolCall) -> ContentBlock {
    ContentBlock::ToolUse(ToolUse::from_raw(
        tool_call.id,
        tool_call.function.name,
        tool_call.function.arguments,
    ))
}

/// 将 `WireUsage` 转换为 domain 层的 `Usage`。
fn decode_usage(usage: WireUsage) -> Usage {
    // 1. `prompt_tokens_details.cached_tokens`（OpenAI / zhipu / deepseek / kimi）
    // 2. `cached_tokens`（kimi 顶层冗余字段）
    // 3. `prompt_cache_hit_tokens`（deepseek 冗余字段）
    let reported = [
        usage.prompt_tokens_details.and_then(|d| d.cached_tokens),
        usage.cached_tokens,
        usage.prompt_cache_hit_tokens,
    ];
    let cache_read_tokens = reported
        .into_iter()
        .flatten()
        .find(|v| *v > 0)
        .or_else(|| reported.into_iter().flatten().next());
    Usage {
        input_tokens: usage.prompt_tokens,
        output_tokens: usage.completion_tokens,
        cache_read_tokens,
        reasoning_tokens: usage
            .completion_tokens_details
            .and_then(|d| d.reasoning_tokens)
            .or_else(|| usage.prompt_tokens_details.and_then(|d| d.reasoning_tokens))
            .unwrap_or(0),
    }
}

// ---------------------------------------------------------------------------
// 流式 StreamDecoder
// ---------------------------------------------------------------------------

/// 将 OpenAI Chat Completions 流式响应的扁平 delta 升维为 Anthropic 风格的
/// 块事件序列（`ContentBlockStart → ContentBlockDelta* → ContentBlockStop`）。
///
/// 参见设计文档 "decoder：wire → domain（`decoder.rs`）" 一节与需求文档
/// Requirement 5。状态机转换：`Initial → Streaming → AwaitingDone →
/// Stopped`。
#[derive(Debug, Default)]
pub(crate) struct StreamDecoder {
    phase: StreamPhase,
    /// OpenAI 的工具调用 `index` → 本解码器分配的内容块索引。
    tool_block_map: HashMap<u32, usize>,
    blocks: OpenBlocks,
    /// 文本块（若已开启）对应的内容块索引；文本块全局只会开启一次。
    text_block_index: Option<usize>,
    /// 思维块（若已开启）对应的内容块索引；思维块全局只会开启一次。
    thinking_block_index: Option<usize>,
    /// `finish_reason` 映射出的 `StopReason`。`include_usage` 的用量在
    /// 其后的空 `choices` chunk 才到达，那时要再发一条 `MessageDelta`，
    /// 并带上同一个 `stop_reason`（collector 会整段覆盖）。
    stop_reason: Option<StopReason>,
}

impl StreamDecoder {
    /// 处理一个 SSE chunk，返回本次调用产出的事件列表（可能为空）。
    ///
    /// - `Stopped` 阶段调用 → `DecodeError::DataAfterStop`
    /// - `AwaitingDone` 阶段收到非空 `choices` → `DecodeError::DataAfterFinish`
    /// - `AwaitingDone` 阶段收到空 `choices` 且带 `usage` → 再产出一条
    ///   `MessageDelta`（`stop_reason` 与 `finish_reason` chunk 相同）。
    ///   `stream_options.include_usage` 的用量在 `finish_reason` 之后单独到达，
    ///   各 provider 都不把它填进 `finish_reason` chunk
    /// - `AwaitingDone` 阶段收到空 `choices` 且无 `usage` → 无操作
    /// - `Initial` 阶段的首个 chunk 会先产出 `MessageStart`，再转入
    ///   `Streaming`
    pub(crate) fn decode_chunk(
        &mut self,
        chunk: ChatCompletionChunk,
    ) -> Result<Vec<StreamEvent>, CompletionsDecodeError> {
        if self.phase == StreamPhase::Stopped {
            return Err(CompletionsDecodeError::DataAfterStop);
        }

        if self.phase == StreamPhase::AwaitingDone {
            if !chunk.choices.is_empty() {
                return Err(CompletionsDecodeError::DataAfterFinish);
            }
            return Ok(match chunk.usage.map(decode_usage) {
                Some(usage) => vec![StreamEvent::MessageDelta {
                    stop_reason: self.stop_reason,
                    usage: Some(usage),
                }],
                None => Vec::new(),
            });
        }

        let mut events = Vec::new();

        if self.phase == StreamPhase::Initial {
            events.push(StreamEvent::MessageStart {
                id: chunk.id,
                model: chunk.model,
            });
            self.phase = StreamPhase::Streaming;
        }

        // 与非流式一致：只处理第一个 choice，忽略多余的 choice。
        let Some(choice) = chunk.choices.into_iter().next() else {
            return Ok(events);
        };

        self.decode_delta(choice.delta, &mut events);

        if let Some(finish_reason) = choice.finish_reason {
            self.blocks.close_all(&mut events);
            let stop_reason = map_stop_reason(&finish_reason);
            self.stop_reason = stop_reason;
            events.push(StreamEvent::MessageDelta {
                stop_reason,
                usage: chunk.usage.map(decode_usage),
            });
            self.phase = StreamPhase::AwaitingDone;
        }

        Ok(events)
    }

    /// 结束流式解码。
    ///
    /// - `Initial` 阶段（从未收到任何 chunk）→ `DecodeError::MissingChoice`
    /// - `Stopped` 阶段 → `DecodeError::DataAfterStop`
    /// - `AwaitingDone` 阶段：块已在 `finish_reason` 到达时关闭，
    ///   `MessageDelta` 也已发出，此处只需产出 `MessageStop`
    /// - `Streaming` 阶段（流结束前从未收到 `finish_reason`）：回复停在半句，
    ///   报 `DecodeError::IncompleteStream`，不伪造一个 `MessageStop`
    pub(crate) fn finish(&mut self) -> Result<Vec<StreamEvent>, CompletionsDecodeError> {
        match self.phase {
            StreamPhase::Initial => Err(CompletionsDecodeError::MissingChoice),
            StreamPhase::Stopped => Err(CompletionsDecodeError::DataAfterStop),
            StreamPhase::AwaitingDone => {
                self.phase = StreamPhase::Stopped;
                Ok(vec![StreamEvent::MessageStop])
            }
            StreamPhase::Streaming => Err(CompletionsDecodeError::IncompleteStream),
        }
    }

    /// 处理单个 choice 的 delta：分派文本内容、思维内容与工具调用增量。
    fn decode_delta(&mut self, delta: WireStreamDelta, events: &mut Vec<StreamEvent>) {
        // 空占位符不能提前占用块索引，否则收集后的块顺序会与实际输出顺序不符。
        if let Some(thinking) = delta.reasoning_content
            && !thinking.is_empty()
        {
            let index = self.ensure_thinking_block(events);
            events.push(StreamEvent::ContentBlockDelta {
                index,
                delta: Delta::ThinkingDelta { thinking },
            });
        }

        if let Some(text) = delta.content
            && !text.is_empty()
        {
            let index = self.ensure_text_block(events);
            events.push(StreamEvent::ContentBlockDelta {
                index,
                delta: Delta::TextDelta { text },
            });
        }

        for tool_call in delta.tool_calls.into_iter().flatten() {
            self.decode_tool_call_delta(tool_call, events);
        }
    }

    /// 首次出现文本 delta 时开启文本块并返回其索引；已开启时直接返回既有
    /// 索引（文本块全局只开启一次，Requirement 5.2）。
    fn ensure_text_block(&mut self, events: &mut Vec<StreamEvent>) -> usize {
        *self
            .text_block_index
            .get_or_insert_with(|| self.blocks.start(ContentBlock::text(""), events))
    }

    /// 首次出现思维 delta 时开启思维块并返回其索引；已开启时直接返回既有
    /// 索引（思维块全局只开启一次）。
    fn ensure_thinking_block(&mut self, events: &mut Vec<StreamEvent>) -> usize {
        *self
            .thinking_block_index
            .get_or_insert_with(|| self.blocks.start(ContentBlock::thinking(""), events))
    }

    /// 处理单个工具调用增量：首次出现某个 `index` 时开启对应块，随后的
    /// `arguments` 片段以 `ContentBlockDelta` 产出（Requirement 5.3）。
    fn decode_tool_call_delta(
        &mut self,
        tool_call: WireStreamToolCall,
        events: &mut Vec<StreamEvent>,
    ) {
        let function = tool_call.function.unwrap_or_default();
        let index = self.ensure_tool_block(tool_call.index, tool_call.id, function.name, events);
        if let Some(arguments) = function.arguments
            && !arguments.is_empty()
        {
            events.push(StreamEvent::ContentBlockDelta {
                index,
                delta: Delta::InputJsonDelta {
                    partial_json: arguments,
                },
            });
        }
    }

    /// 查找或分配 `wire_index` 对应的内容块索引；首次分配时产出
    /// `ContentBlockStart` 事件。
    ///
    /// `input` 使用空字符串 `serde_json::Value::String(String::new())` 作为
    /// 占位：流式阶段 `arguments` 只是逐步拼接的原始字符串片段，尚不构成
    /// 合法 JSON，无法解析为最终的参数对象；真正的参数值由上层在收集完所
    /// 有 `InputJsonDelta` 片段后自行拼接解析。
    fn ensure_tool_block(
        &mut self,
        wire_index: u32,
        id: Option<String>,
        name: Option<String>,
        events: &mut Vec<StreamEvent>,
    ) -> usize {
        *self.tool_block_map.entry(wire_index).or_insert_with(|| {
            let block = ContentBlock::tool_use(
                id.unwrap_or_default(),
                name.unwrap_or_default(),
                serde_json::Value::String(String::new()),
            );
            self.blocks.start(block, events)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::completions::types::{
        WireChoice, WireResponseMessage, WireResponseToolCallFunction, WireTokenDetails,
    };

    fn choice(message: WireResponseMessage, finish_reason: Option<&str>) -> WireChoice {
        WireChoice {
            index: 0,
            message,
            finish_reason: finish_reason.map(|s| s.to_string()),
        }
    }

    fn assistant_message(content: Option<&str>) -> WireResponseMessage {
        WireResponseMessage {
            title: None,
            role: "assistant".to_string(),
            content: content.map(|s| s.to_string()),
            reasoning_content: None,
            tool_calls: None,
        }
    }

    fn wire_response(choices: Vec<WireChoice>, usage: Option<WireUsage>) -> ChatCompletionResponse {
        ChatCompletionResponse {
            id: "chatcmpl-1".to_string(),
            model: "gpt-4".to_string(),
            choices,
            usage,
        }
    }

    // --- choices 数量处理 ---

    #[test]
    fn empty_choices_returns_missing_choice() {
        let wire = wire_response(vec![], None);
        let err = decode_response(wire).unwrap_err();
        assert!(matches!(err, CompletionsDecodeError::MissingChoice));
    }

    #[test]
    fn multiple_choices_uses_first_choice_and_ignores_rest() {
        let wire = wire_response(
            vec![
                choice(assistant_message(Some("first")), Some("stop")),
                choice(assistant_message(Some("second")), Some("length")),
            ],
            None,
        );
        let response = decode_response(wire).unwrap();
        assert_eq!(response.content.len(), 1);
        assert_eq!(response.expect_text(0), "first");
        // 第二个 choice 的文本与 finish_reason 均被忽略。
        assert_eq!(response.stop_reason, Some(StopReason::EndTurn));
    }

    // --- role check (Requirement 4.3) ---

    #[test]
    fn non_assistant_role_returns_unexpected_role() {
        let message = WireResponseMessage {
            role: "system".to_string(),
            content: Some("hi".to_string()),
            ..Default::default()
        };
        let wire = wire_response(vec![choice(message, Some("stop"))], None);
        let err = decode_response(wire).unwrap_err();
        match err {
            CompletionsDecodeError::UnexpectedRole { role } => assert_eq!(role, "system"),
            other => panic!("expected UnexpectedRole, got {other:?}"),
        }
    }

    fn weather_response(text: Option<&str>, arguments: &str) -> Response {
        let mut message = assistant_message(text);
        message.tool_calls = Some(vec![WireResponseToolCall {
            id: "call_1".into(),
            kind: "function".into(),
            function: WireResponseToolCallFunction {
                name: "get_weather".into(),
                arguments: arguments.into(),
            },
        }]);
        let wire = wire_response(vec![choice(message, Some("tool_calls"))], None);
        decode_response(wire).unwrap()
    }

    // --- invalid tool arguments ---

    #[test]
    fn invalid_tool_arguments_json_keeps_the_tool_call() {
        let response = weather_response(None, "{");
        let call = response.expect_tool(0);
        assert_eq!(call.id(), "call_1");
        assert_eq!(call.input(), &serde_json::json!({}));
        assert_eq!(call.raw_arguments(), Some("{"));
    }

    // --- finish_reason mapping (Requirement 4.5) ---

    #[test]
    fn map_stop_reason_stop_maps_to_end_turn() {
        assert_eq!(map_stop_reason("stop"), Some(StopReason::EndTurn));
    }

    #[test]
    fn map_stop_reason_tool_calls_maps_to_tool_use() {
        assert_eq!(map_stop_reason("tool_calls"), Some(StopReason::ToolUse));
    }

    #[test]
    fn map_stop_reason_length_maps_to_max_tokens() {
        assert_eq!(map_stop_reason("length"), Some(StopReason::MaxTokens));
    }

    #[test]
    fn map_stop_reason_other_maps_to_none() {
        assert_eq!(map_stop_reason("content_filter"), None);
        assert_eq!(map_stop_reason("unknown_value"), None);
    }

    #[test]
    fn decode_response_maps_finish_reason_via_map_stop_reason() {
        let response = text_reply("hi", Some("length"), None);
        assert_eq!(response.stop_reason, Some(StopReason::MaxTokens));
    }

    #[test]
    fn decode_response_with_no_finish_reason_has_none_stop_reason() {
        let response = text_reply("hi", None, None);
        assert_eq!(response.stop_reason, None);
    }

    // --- usage conversion (Requirement 4.6) ---

    fn text_reply(text: &str, finish: Option<&str>, usage: Option<WireUsage>) -> Response {
        let reply = choice(assistant_message(Some(text)), finish);
        decode_response(wire_response(vec![reply], usage)).unwrap()
    }

    fn wire_usage(prompt_tokens: u32, completion_tokens: u32) -> WireUsage {
        WireUsage {
            prompt_tokens,
            completion_tokens,
            total_tokens: prompt_tokens + completion_tokens,
            ..Default::default()
        }
    }

    fn details(cached_tokens: Option<u32>, reasoning_tokens: Option<u32>) -> WireTokenDetails {
        WireTokenDetails {
            cached_tokens,
            reasoning_tokens,
        }
    }

    fn reply_with_usage(usage: WireUsage) -> Response {
        text_reply("hi", Some("stop"), Some(usage))
    }

    #[test]
    fn decode_response_converts_usage_field() {
        let response = reply_with_usage(wire_usage(10, 5));
        assert_eq!(response.usage, Some(Usage::counts(10, 5, None, 0)));
    }

    #[test]
    fn cache_usage_preserves_explicit_zero_and_nonzero_fallback() {
        let mut wire = WireUsage::default();
        assert_eq!(decode_usage(wire.clone()).cache_read_tokens, None);
        wire.cached_tokens = Some(0);
        assert_eq!(decode_usage(wire.clone()).cache_read_tokens, Some(0));
        wire.prompt_cache_hit_tokens = Some(8);
        assert_eq!(decode_usage(wire).cache_read_tokens, Some(8));
    }

    #[test]
    fn decode_usage_extracts_cache_read_tokens_from_prompt_tokens_details() {
        // zhipu / OpenAI 兼容形态
        let response = reply_with_usage(WireUsage {
            prompt_tokens_details: Some(details(Some(40), None)),
            completion_tokens_details: Some(details(None, Some(84))),
            ..wire_usage(100, 50)
        });
        assert_eq!(response.usage, Some(Usage::counts(100, 50, Some(40), 84)));
    }

    #[test]
    fn decode_usage_falls_back_to_prompt_tokens_details_reasoning_tokens() {
        // 部分 provider 把 reasoning_tokens 放在 prompt_tokens_details 下
        let response = reply_with_usage(WireUsage {
            prompt_tokens_details: Some(details(None, Some(33))),
            completion_tokens_details: Some(details(None, None)),
            ..wire_usage(100, 50)
        });
        assert_eq!(response.usage, Some(Usage::counts(100, 50, None, 33)));
    }

    #[test]
    fn decode_usage_falls_back_to_kimi_top_level_cached_tokens() {
        // kimi：顶层 cached_tokens 与 prompt_tokens_details.cached_tokens 同时出现
        let response = reply_with_usage(WireUsage {
            cached_tokens: Some(58),
            prompt_tokens_details: Some(details(Some(58), None)),
            completion_tokens_details: Some(details(None, Some(19))),
            ..wire_usage(58, 37)
        });
        assert_eq!(response.usage, Some(Usage::counts(58, 37, Some(58), 19)));
    }

    #[test]
    fn decode_usage_falls_back_to_deepseek_prompt_cache_hit_tokens() {
        // deepseek：缺少 prompt_tokens_details.cached_tokens 时退化到
        // `prompt_cache_hit_tokens` 顶层冗余字段。
        let response = reply_with_usage(WireUsage {
            prompt_tokens_details: Some(details(None, None)),
            completion_tokens_details: Some(details(None, Some(12))),
            prompt_cache_hit_tokens: Some(256),
            prompt_cache_miss_tokens: Some(52),
            ..wire_usage(308, 62)
        });
        assert_eq!(response.usage, Some(Usage::counts(308, 62, Some(256), 12)));
    }

    #[test]
    fn decode_response_with_no_usage_has_none_usage() {
        let response = text_reply("hi", Some("stop"), None);
        assert_eq!(response.usage, None);
    }

    // --- successful decode paths ---

    #[test]
    fn decode_response_with_text_content_succeeds() {
        let response = text_reply("hello there", Some("stop"), None);
        assert_eq!(response.id, "chatcmpl-1");
        assert_eq!(response.model, "gpt-4");
        assert_eq!(response.role, Role::Assistant);
        assert_eq!(response.content.len(), 1);
        assert_eq!(response.expect_text(0), "hello there");
        assert_eq!(response.stop_reason, Some(StopReason::EndTurn));
    }

    #[test]
    fn decode_response_with_tool_calls_content_succeeds() {
        let response = weather_response(None, "{\"city\":\"Beijing\"}");
        assert_eq!(response.content.len(), 1);
        let call = response.expect_tool(0);
        assert_eq!(call.id(), "call_1");
        assert_eq!(call.name(), "get_weather");
        assert_eq!(call.input(), &serde_json::json!({"city": "Beijing"}));
        assert_eq!(response.stop_reason, Some(StopReason::ToolUse));
    }

    /// 非流式响应里的 `arguments` 原文同样要逐字节留下，供重放时回传。
    #[test]
    fn decode_response_keeps_raw_tool_arguments() {
        let raw = r#"{"city": "Beijing", "unit": "c"}"#;
        let response = weather_response(None, raw);
        let call = response.expect_tool(0);
        assert_eq!(call.raw_arguments(), Some(raw));
    }

    #[test]
    fn decode_response_with_text_and_tool_calls_produces_both_blocks() {
        let response = weather_response(Some("let me check"), "{}");
        assert_eq!(response.content.len(), 2);
        assert_eq!(response.expect_text(0), "let me check");
        assert_eq!(response.expect_tool(1).name(), "get_weather");
    }

    // -----------------------------------------------------------------------
    // StreamDecoder（任务 11，Requirement 5）
    // -----------------------------------------------------------------------

    use crate::domain::stream::StreamCollector;
    use crate::provider::completions::types::{WireStreamChoice, WireStreamToolCallFunction};

    fn stream_chunk(
        choices: Vec<WireStreamChoice>,
        usage: Option<WireUsage>,
    ) -> ChatCompletionChunk {
        ChatCompletionChunk {
            id: "chatcmpl-1".to_string(),
            model: "gpt-4".to_string(),
            choices,
            usage,
        }
    }

    impl StreamDecoder {
        fn decode_choice(&mut self, choice: WireStreamChoice) -> Vec<StreamEvent> {
            self.decode_chunk(stream_chunk(vec![choice], None)).unwrap()
        }
    }

    fn collect(chunks: impl IntoIterator<Item = ChatCompletionChunk>) -> Response {
        let mut decoder = StreamDecoder::default();
        let mut collector = StreamCollector::new();
        for chunk in chunks {
            for event in decoder.decode_chunk(chunk).unwrap() {
                collector.push(&event);
            }
        }
        for event in decoder.finish().unwrap() {
            collector.push(&event);
        }
        collector.finish().unwrap()
    }

    fn text_delta_choice(text: &str, finish_reason: Option<&str>) -> WireStreamChoice {
        let mut choice = empty_choice(finish_reason);
        choice.delta.content = Some(text.into());
        choice
    }

    fn tool_delta_choice(
        index: u32,
        identity: Option<(&str, &str)>,
        arguments: Option<&str>,
    ) -> WireStreamChoice {
        let mut choice = empty_choice(None);
        choice.delta.tool_calls = Some(vec![WireStreamToolCall {
            index,
            id: identity.map(|(id, _)| id.into()),
            kind: identity.map(|_| "function".into()),
            function: Some(WireStreamToolCallFunction {
                name: identity.map(|(_, name)| name.into()),
                arguments: arguments.map(str::to_owned),
            }),
        }]);
        choice
    }

    fn empty_choice(finish_reason: Option<&str>) -> WireStreamChoice {
        WireStreamChoice {
            index: 0,
            delta: WireStreamDelta::default(),
            finish_reason: finish_reason.map(|s| s.to_string()),
        }
    }

    // --- MessageStart (Requirement 5.1) ---

    #[test]
    fn first_chunk_produces_message_start() {
        let mut decoder = StreamDecoder::default();
        let chunk = stream_chunk(vec![text_delta_choice("hi", None)], None);
        let events = decoder.decode_chunk(chunk).unwrap();
        match &events[0] {
            StreamEvent::MessageStart { id, model } => {
                assert_eq!(id, "chatcmpl-1");
                assert_eq!(model, "gpt-4");
            }
            other => panic!("expected MessageStart first, got {other:?}"),
        }
    }

    // --- text block lifecycle (Requirement 5.2) ---

    #[test]
    fn empty_initial_content_does_not_put_text_before_reasoning() {
        let mut first = text_delta_choice("", None);
        first.delta.role = Some("assistant".into());
        let mut reasoning = empty_choice(None);
        reasoning.delta.reasoning_content = Some("plan".into());
        let choices = [first, reasoning, text_delta_choice("answer", Some("stop"))];
        let response = collect(choices.map(|choice| stream_chunk(vec![choice], None)));
        assert!(matches!(
            response.content.as_slice(),
            [ContentBlock::Thinking { thinking }, ContentBlock::Text { text }]
                if thinking == "plan" && text == "answer"
        ));
    }

    #[test]
    fn empty_reasoning_does_not_create_a_phantom_step() {
        let mut decoder = StreamDecoder::default();
        let mut choice = text_delta_choice("answer", None);
        choice.delta.reasoning_content = Some(String::new());
        let events = decoder.decode_choice(choice);
        assert!(matches!(
            &events[1],
            StreamEvent::ContentBlockStart {
                index: 0,
                block: ContentBlock::Text { .. }
            }
        ));
    }

    #[test]
    fn text_delta_opens_block_once_then_emits_deltas() {
        let mut decoder = StreamDecoder::default();
        let events1 = decoder.decode_choice(text_delta_choice("Hel", None));
        // MessageStart + ContentBlockStart + ContentBlockDelta
        assert_eq!(events1.len(), 3);
        assert!(matches!(
            events1[1],
            StreamEvent::ContentBlockStart {
                index: 0,
                block: ContentBlock::Text { .. }
            }
        ));
        assert!(matches!(
            &events1[2],
            StreamEvent::ContentBlockDelta { index: 0, delta: Delta::TextDelta { text } } if text == "Hel"
        ));

        let events2 = decoder.decode_choice(text_delta_choice("lo", None));
        // no MessageStart, no ContentBlockStart, only a delta this time.
        assert_eq!(events2.len(), 1);
        assert!(matches!(
            &events2[0],
            StreamEvent::ContentBlockDelta { index: 0, delta: Delta::TextDelta { text } } if text == "lo"
        ));
    }

    // --- tool call block lifecycle (Requirement 5.3) ---

    #[test]
    fn tool_call_delta_opens_block_per_distinct_index() {
        let mut decoder = StreamDecoder::default();
        let events1 = decoder.decode_choice(tool_delta_choice(
            0,
            Some(("call_1", "get_weather")),
            Some("{\"c"),
        ));
        // MessageStart + ContentBlockStart + ContentBlockDelta
        assert_eq!(events1.len(), 3);
        let StreamEvent::ContentBlockStart { index, block } = &events1[1] else {
            panic!("expected ContentBlockStart, got {:?}", events1[1]);
        };
        assert_eq!(*index, 0);
        let call = block.as_tool_use().expect("expected ToolUse block");
        assert_eq!(call.id(), "call_1");
        assert_eq!(call.name(), "get_weather");

        // Same wire index -> should reuse block 0, only emit a delta.
        let events2 = decoder.decode_choice(tool_delta_choice(0, None, Some("ity\":1}")));
        assert_eq!(events2.len(), 1);
        assert!(matches!(
            &events2[0],
            StreamEvent::ContentBlockDelta { index: 0, .. }
        ));

        // Different wire index -> a new block (index 1).
        let events3 =
            decoder.decode_choice(tool_delta_choice(1, Some(("call_2", "other_tool")), None));
        assert_eq!(events3.len(), 1);
        assert!(matches!(
            &events3[0],
            StreamEvent::ContentBlockStart { index: 1, .. }
        ));
    }

    // --- finish_reason closes open blocks (Requirement 5.4) ---

    #[test]
    fn finish_reason_closes_open_blocks_then_emits_message_delta() {
        let mut decoder = StreamDecoder::default();
        decoder.decode_choice(text_delta_choice("hi", None));
        decoder.decode_choice(tool_delta_choice(
            0,
            Some(("call_1", "get_weather")),
            Some("{}"),
        ));

        let events = decoder.decode_choice(empty_choice(Some("stop")));

        // Both open blocks (text=0, tool=1) should be closed, in ascending order,
        // followed by exactly one MessageDelta.
        assert!(
            matches!(
                events.as_slice(),
                [
                    StreamEvent::ContentBlockStop { index: 0 },
                    StreamEvent::ContentBlockStop { index: 1 },
                    StreamEvent::MessageDelta {
                        stop_reason: Some(StopReason::EndTurn),
                        ..
                    }
                ]
            ),
            "{events:?}"
        );
    }

    // --- AwaitingDone behavior (Requirement 5.5, 5.7) ---

    fn awaiting_done() -> StreamDecoder {
        let mut decoder = StreamDecoder::default();
        let choice = text_delta_choice("hi", Some("stop"));
        decoder.decode_choice(choice);
        decoder
    }

    #[test]
    fn awaiting_done_with_nonempty_choices_returns_data_after_finish() {
        let mut decoder = awaiting_done();

        let err = decoder
            .decode_chunk(stream_chunk(vec![text_delta_choice("more", None)], None))
            .unwrap_err();
        assert!(matches!(err, CompletionsDecodeError::DataAfterFinish));
    }

    #[test]
    fn awaiting_done_with_empty_choices_and_no_usage_is_noop() {
        let mut decoder = awaiting_done();

        let events = decoder.decode_chunk(stream_chunk(vec![], None)).unwrap();
        assert!(events.is_empty());
    }

    #[test]
    fn trailing_usage_chunk_reaches_response_usage() {
        let response = collect([
            stream_chunk(vec![text_delta_choice("hi", None)], None),
            stream_chunk(vec![empty_choice(Some("stop"))], None),
            stream_chunk(vec![], Some(wire_usage(7, 11))),
        ]);
        assert_eq!(response.stop_reason, Some(StopReason::EndTurn));
        assert_eq!(response.usage, Some(Usage::counts(7, 11, None, 0)));
        assert_eq!(response.expect_text(0), "hi");
    }

    // --- finish() (Requirement 5.6) ---

    #[test]
    fn finish_from_streaming_reports_the_reply_was_cut_off() {
        let mut decoder = StreamDecoder::default();
        decoder.decode_choice(text_delta_choice("hi", None));

        let err = decoder.finish().unwrap_err();
        assert!(matches!(err, CompletionsDecodeError::IncompleteStream));
    }

    #[test]
    fn finish_from_awaiting_done_emits_only_message_stop() {
        let mut decoder = awaiting_done();

        let events = decoder.finish().unwrap();
        assert_eq!(events.len(), 1);
        assert!(matches!(events[0], StreamEvent::MessageStop));
    }

    #[test]
    fn finish_from_initial_returns_missing_choice() {
        let mut decoder = StreamDecoder::default();
        let err = decoder.finish().unwrap_err();
        assert!(matches!(err, CompletionsDecodeError::MissingChoice));
    }

    // --- Stopped rejects everything (Requirement 5.7) ---

    #[test]
    fn stopped_decode_chunk_and_finish_return_data_after_stop() {
        let mut decoder = awaiting_done();
        decoder.finish().unwrap();

        let err1 = decoder
            .decode_chunk(stream_chunk(vec![text_delta_choice("more", None)], None))
            .unwrap_err();
        assert!(matches!(err1, CompletionsDecodeError::DataAfterStop));

        let err2 = decoder.finish().unwrap_err();
        assert!(matches!(err2, CompletionsDecodeError::DataAfterStop));
    }
}
