//! decoder：将 OpenAI Responses API 的 wire 格式响应转换为 domain 层的
//! `Response` / `StreamEvent`。
//!
//! 非流式部分：`decode_response`。
//! 流式部分：`StreamDecoder`，把 Responses API 的按 `output_index` 组织的
//! 事件流升维为 Anthropic 风格的块事件序列。

use crate::provider::blocks::OpenBlocks;
use std::collections::HashMap;

use thiserror::Error;

use super::types::{
    ResponseEvent, ResponseObject, ResponseOutputItem, WireError, WireOutputContentPart, WireUsage,
};
use crate::domain::message::{ContentBlock, Role, ToolUse};
use crate::domain::response::{Response, StopReason, Usage};
use crate::domain::stream::{Delta, StreamEvent, StreamPhase};

/// `decode_response`（及流式 `StreamDecoder`）的解码失败原因。
#[derive(Debug, Error)]
pub enum DecodeError {
    /// wire 响应的 `status == "failed"`（`response.error` 已填）。
    #[error("response failed: {message}")]
    Failed { message: String },
    /// 通用 JSON 反序列化错误（例如 SSE 事件解析失败）。
    #[error("JSON deserialization error: {0}")]
    Json(#[source] serde_json::Error),
    /// 流式状态机在收到终止事件（`response.completed` /
    /// `response.incomplete`）之后又收到了内容事件。
    #[error("received data after finish")]
    DataAfterFinish,
    /// 流式状态机在 `Stopped` 之后又被调用。
    #[error("received data after stream stopped")]
    DataAfterStop,
    /// 流式状态机从未收到 `response.created` 就结束。
    #[error("stream ended before response.created")]
    MissingStart,
}

/// 将 `WireUsage` 转换为 domain 层的 `Usage`：
/// `input_tokens_details.cached_tokens` → `cache_read_tokens`，
/// `output_tokens_details.reasoning_tokens` → `reasoning_tokens`。
pub(crate) fn decode_usage(usage: WireUsage) -> Usage {
    Usage {
        input_tokens: usage.input_tokens,
        output_tokens: usage.output_tokens,
        cache_read_tokens: usage.input_tokens_details.and_then(|d| d.cached_tokens),
        reasoning_tokens: usage
            .output_tokens_details
            .and_then(|d| d.reasoning_tokens)
            .unwrap_or(0),
    }
}

fn error_message(error: Option<WireError>) -> String {
    error.and_then(|error| error.message).unwrap_or_default()
}

/// 计算 domain 层的 `StopReason`：
///
/// - 输出中出现任意 function_call → `ToolUse`；
/// - 否则 `status == "completed"` → `EndTurn`；
/// - `status == "incomplete"` 且 `incomplete_details.reason ==
///   "max_output_tokens"` → `MaxTokens`；
/// - 其余（`content_filter` 等）→ `None`。
fn map_stop_reason(
    status: Option<&str>,
    incomplete_reason: Option<&str>,
    saw_function_call: bool,
) -> Option<StopReason> {
    if saw_function_call {
        return Some(StopReason::ToolUse);
    }
    match status {
        Some("completed") => Some(StopReason::EndTurn),
        Some("incomplete") if incomplete_reason == Some("max_output_tokens") => {
            Some(StopReason::MaxTokens)
        }
        _ => None,
    }
}

/// 将 OpenAI Responses API 的非流式响应体解码为 domain 层的 `Response`。
///
/// - `status == "failed"` → `DecodeError::Failed`
/// - `output` 按顺序转换：message → `Text`、reasoning → `Thinking`、
///   function_call → `ToolUse`（`arguments` 不是合法 JSON 时仍产出，原文留在
///   `raw_arguments`，`input` 为 `{}`）、web_search_call / 未知类型跳过
/// - `usage`（若存在）转换为 `Usage`
/// - `stop_reason` 按 `map_stop_reason` 计算
pub(crate) fn decode_response(wire: ResponseObject) -> Result<Response, DecodeError> {
    if wire.status.as_deref() == Some("failed") {
        return Err(DecodeError::Failed {
            message: error_message(wire.error),
        });
    }

    let mut content = Vec::new();
    let mut saw_function_call = false;

    for item in wire.output {
        match item {
            ResponseOutputItem::Message { content: parts, .. } => {
                for part in parts {
                    if let WireOutputContentPart::OutputText { text } = part
                        && !text.is_empty()
                    {
                        content.push(ContentBlock::Text { text });
                    }
                }
            }
            ResponseOutputItem::Reasoning { summary, .. } => {
                let thinking: String = summary.into_iter().map(|summary| summary.text).collect();
                if !thinking.is_empty() {
                    content.push(ContentBlock::Thinking { thinking });
                }
            }
            ResponseOutputItem::FunctionCall {
                call_id,
                name,
                arguments,
                ..
            } => {
                // 原样保留 wire 上的 `arguments` 文本，供重放时逐字节回传
                // （provider 隐式上下文缓存要求完整匹配缓存单元）。非法 JSON
                // 同样留下，`input` 为 `{}`，由 agent 作为工具错误交回模型。
                content.push(ContentBlock::ToolUse(ToolUse::from_raw(
                    call_id, name, arguments,
                )));
                saw_function_call = true;
            }
            ResponseOutputItem::WebSearchCall { .. } | ResponseOutputItem::Other => {}
        }
    }

    let stop_reason = map_stop_reason(
        wire.status.as_deref(),
        wire.incomplete_details
            .as_ref()
            .and_then(|details| details.reason.as_deref()),
        saw_function_call,
    );

    Ok(Response {
        id: wire.id,
        model: wire.model,
        role: Role::Assistant,
        content,
        stop_reason,
        usage: wire.usage.map(decode_usage),
    })
}

// ---------------------------------------------------------------------------
// 流式 StreamDecoder
// ---------------------------------------------------------------------------

/// 将 OpenAI Responses API 流式事件升维为 Anthropic 风格的块事件序列
/// （`ContentBlockStart → ContentBlockDelta* → ContentBlockStop`）。
///
/// 状态机转换：`Initial → Streaming → AwaitingDone → Stopped`。终止事件由
/// `response.completed` / `response.incomplete` 触发；`response.failed` 直接
/// 返回 `DecodeError::Failed` 并终止。
#[derive(Debug, Default)]
pub(crate) struct StreamDecoder {
    phase: StreamPhase,
    /// wire 的 `output_index` → 本解码器分配的内容块索引。一个输出项只对应
    /// 一个内容块（`content_index` 被忽略）。
    item_block_map: HashMap<u64, usize>,
    blocks: OpenBlocks,
    /// 是否出现过 function_call 输出项（决定终止时的 `stop_reason`）。
    saw_tool_call: bool,
}

impl StreamDecoder {
    /// 当前是否已收到终止事件（等待 `finish()` 产出 `MessageStop`）。
    pub(crate) fn is_awaiting_done(&self) -> bool {
        self.phase == StreamPhase::AwaitingDone
    }

    /// 处理一个 SSE 事件，返回本次调用产出的事件列表（可能为空）。
    ///
    /// - `Stopped` 阶段调用 → `DecodeError::DataAfterStop`
    /// - `AwaitingDone` 阶段收到内容事件 → `DecodeError::DataAfterFinish`
    /// - `response.created`（仅 `Initial`）→ 产出 `MessageStart`
    /// - `response.completed` / `response.incomplete` → 关闭剩余块 +
    ///   `MessageDelta`（`stop_reason` 按响应体的 `status` 计算），转入
    ///   `AwaitingDone`
    /// - `response.failed`，以及 `response.completed` 且 `status == "failed"`
    ///   → `DecodeError::Failed`
    pub(crate) fn decode_event(
        &mut self,
        event: ResponseEvent,
    ) -> Result<Vec<StreamEvent>, DecodeError> {
        if self.phase == StreamPhase::Stopped {
            return Err(DecodeError::DataAfterStop);
        }
        if self.phase == StreamPhase::AwaitingDone {
            return Err(DecodeError::DataAfterFinish);
        }

        let mut events = Vec::new();

        match event {
            ResponseEvent::ResponseCreated { response } => {
                if self.phase == StreamPhase::Initial {
                    events.push(StreamEvent::MessageStart {
                        id: response.id,
                        model: response.model,
                    });
                    self.phase = StreamPhase::Streaming;
                }
            }
            ResponseEvent::ResponseInProgress { .. } => {}
            ResponseEvent::ResponseOutputItemAdded { output_index, item } => {
                self.dispatch_item_added(output_index, item, &mut events);
            }
            ResponseEvent::ResponseOutputItemDone { output_index, .. } => {
                if let Some(index) = self.item_block_map.remove(&output_index) {
                    self.blocks.close(index, &mut events);
                }
            }
            ResponseEvent::ResponseContentPartAdded { .. }
            | ResponseEvent::ResponseContentPartDone { .. }
            | ResponseEvent::ResponseOutputTextDone { .. }
            | ResponseEvent::ResponseReasoningTextDone { .. }
            | ResponseEvent::ResponseReasoningSummaryTextDone { .. }
            | ResponseEvent::ResponseFunctionCallArgumentsDone { .. } => {}
            ResponseEvent::ResponseOutputTextDelta {
                output_index,
                delta,
            } => {
                let index = self.ensure_text_block(output_index, &mut events);
                if !delta.is_empty() {
                    events.push(StreamEvent::ContentBlockDelta {
                        index,
                        delta: Delta::TextDelta { text: delta },
                    });
                }
            }
            ResponseEvent::ResponseReasoningTextDelta {
                output_index,
                delta,
            }
            | ResponseEvent::ResponseReasoningSummaryTextDelta {
                output_index,
                delta,
            } => {
                let index = self.ensure_thinking_block(output_index, &mut events);
                if !delta.is_empty() {
                    events.push(StreamEvent::ContentBlockDelta {
                        index,
                        delta: Delta::ThinkingDelta { thinking: delta },
                    });
                }
            }
            ResponseEvent::ResponseFunctionCallArgumentsDelta {
                output_index,
                delta,
            } => {
                let index = self.ensure_tool_block(output_index, None, None, &mut events);
                self.saw_tool_call = true;
                if !delta.is_empty() {
                    events.push(StreamEvent::ContentBlockDelta {
                        index,
                        delta: Delta::InputJsonDelta {
                            partial_json: delta,
                        },
                    });
                }
            }
            ResponseEvent::ResponseCompleted { response }
                if response.status.as_deref() != Some("failed") =>
            {
                self.push_terminal(response, "completed", &mut events);
            }
            ResponseEvent::ResponseIncomplete { response } => {
                self.push_terminal(response, "incomplete", &mut events);
            }
            ResponseEvent::ResponseCompleted { response }
            | ResponseEvent::ResponseFailed { response } => {
                self.phase = StreamPhase::Stopped;
                return Err(DecodeError::Failed {
                    message: error_message(response.error),
                });
            }
            ResponseEvent::Other => {}
        }

        Ok(events)
    }

    /// 结束流式解码，产出 `MessageStop` 并转入 `Stopped`。
    ///
    /// - `Initial` 阶段（从未收到 `response.created`）→
    ///   `DecodeError::MissingStart`
    /// - `Stopped` 阶段 → `DecodeError::DataAfterStop`
    /// - `AwaitingDone` 阶段：`MessageDelta` 已发出，此处只需产出
    ///   `MessageStop`
    /// - `Streaming` 阶段（流结束前从未收到终止事件）：补齐未关闭块的
    ///   `ContentBlockStop` 与一个 `stop_reason`/`usage` 均为 `None` 的
    ///   `MessageDelta`，再产出 `MessageStop`
    pub(crate) fn finish(&mut self) -> Result<Vec<StreamEvent>, DecodeError> {
        match self.phase {
            StreamPhase::Initial => Err(DecodeError::MissingStart),
            StreamPhase::Stopped => Err(DecodeError::DataAfterStop),
            StreamPhase::AwaitingDone => {
                self.phase = StreamPhase::Stopped;
                Ok(vec![StreamEvent::MessageStop])
            }
            StreamPhase::Streaming => {
                let mut events = Vec::new();
                self.blocks.close_all(&mut events);
                events.push(StreamEvent::MessageDelta {
                    stop_reason: None,
                    usage: None,
                });
                events.push(StreamEvent::MessageStop);
                self.phase = StreamPhase::Stopped;
                Ok(events)
            }
        }
    }

    /// 关闭剩余块并产出终止 `MessageDelta`。`status` 缺省时用
    /// `fallback_status`（事件名本身：`completed` / `incomplete`）。
    fn push_terminal(
        &mut self,
        response: ResponseObject,
        fallback_status: &str,
        events: &mut Vec<StreamEvent>,
    ) {
        self.blocks.close_all(events);
        let status = response.status.as_deref().unwrap_or(fallback_status);
        let reason = response
            .incomplete_details
            .as_ref()
            .and_then(|details| details.reason.as_deref());
        events.push(StreamEvent::MessageDelta {
            stop_reason: map_stop_reason(Some(status), reason, self.saw_tool_call),
            usage: response.usage.map(decode_usage),
        });
        self.phase = StreamPhase::AwaitingDone;
    }

    /// 分派 `response.output_item.added`：按输出项类型开启对应内容块。
    ///
    /// message → `Text`、reasoning → `Thinking`、function_call → `ToolUse`
    /// （id 取 `call_id`，input 用空字符串占位，由上层 `StreamCollector`
    /// 拼接 `InputJsonDelta` 后解析）；web_search_call / 未知类型跳过。
    fn dispatch_item_added(
        &mut self,
        output_index: u64,
        item: ResponseOutputItem,
        events: &mut Vec<StreamEvent>,
    ) {
        match item {
            ResponseOutputItem::Message { .. } => {
                self.ensure_text_block(output_index, events);
            }
            ResponseOutputItem::Reasoning { .. } => {
                self.ensure_thinking_block(output_index, events);
            }
            ResponseOutputItem::FunctionCall { call_id, name, .. } => {
                self.ensure_tool_block(output_index, Some(call_id), Some(name), events);
                self.saw_tool_call = true;
            }
            ResponseOutputItem::WebSearchCall { .. } | ResponseOutputItem::Other => {}
        }
    }

    /// 查找或分配 `output_index` 对应的文本块；首次分配时产出
    /// `ContentBlockStart` 事件。
    fn ensure_text_block(&mut self, output_index: u64, events: &mut Vec<StreamEvent>) -> usize {
        self.ensure_block(output_index, ContentBlock::text(""), events)
    }

    /// 查找或分配 `output_index` 对应的思维块；首次分配时产出
    /// `ContentBlockStart` 事件。
    fn ensure_thinking_block(&mut self, output_index: u64, events: &mut Vec<StreamEvent>) -> usize {
        self.ensure_block(output_index, ContentBlock::thinking(""), events)
    }

    /// 查找或分配 `output_index` 对应的工具调用块；首次分配时产出
    /// `ContentBlockStart` 事件。
    ///
    /// `input` 使用空字符串 `serde_json::Value::String(String::new())` 作为
    /// 占位：流式阶段 `arguments` 只是逐步到达的原始字符串片段，尚不构成
    /// 合法 JSON，无法解析为最终的参数对象；真正的参数值由上层在收集完所有
    /// `InputJsonDelta` 片段后自行拼接解析。
    fn ensure_tool_block(
        &mut self,
        output_index: u64,
        id: Option<String>,
        name: Option<String>,
        events: &mut Vec<StreamEvent>,
    ) -> usize {
        let block = ContentBlock::ToolUse(ToolUse::new(
            id.unwrap_or_default(),
            name.unwrap_or_default(),
            serde_json::Value::String(String::new()),
        ));
        self.ensure_block(output_index, block, events)
    }

    /// 查找或分配 `output_index` 对应的内容块索引；首次分配时产出
    /// `ContentBlockStart` 事件。
    fn ensure_block(
        &mut self,
        output_index: u64,
        block: ContentBlock,
        events: &mut Vec<StreamEvent>,
    ) -> usize {
        *self
            .item_block_map
            .entry(output_index)
            .or_insert_with(|| self.blocks.start(block, events))
    }
}

#[cfg(test)]
mod tests {
    use super::super::testdata::{assert_deepseek_response, deepseek_sse, grok_sse};
    use super::*;
    use crate::domain::stream::StreamCollector;
    use serde_json::{Value, json};

    fn wire_response(
        status: &str,
        output: Value,
        usage: Option<WireUsage>,
        incomplete_reason: Option<&str>,
    ) -> ResponseObject {
        ResponseObject {
            title: None,
            id: "resp_1".to_string(),
            model: "deepseek-v4-flash".to_string(),
            status: Some(status.to_string()),
            error: None,
            incomplete_details: incomplete_reason.map(|reason| {
                crate::provider::responses::types::WireIncompleteDetails {
                    reason: Some(reason.to_string()),
                }
            }),
            output: serde_json::from_value(output).unwrap(),
            usage,
        }
    }

    #[test]
    fn cache_usage_preserves_explicit_zero() {
        let mut wire = sample_usage();
        wire.input_tokens_details.as_mut().unwrap().cached_tokens = Some(0);
        assert_eq!(decode_usage(wire).cache_read_tokens, Some(0));
    }

    fn sample_usage() -> WireUsage {
        WireUsage {
            input_tokens: 268,
            output_tokens: 41,
            input_tokens_details: Some(crate::provider::responses::types::WireInputTokensDetails {
                cached_tokens: Some(256),
            }),
            output_tokens_details: Some(
                crate::provider::responses::types::WireOutputTokensDetails {
                    reasoning_tokens: Some(0),
                },
            ),
        }
    }

    /// 解析内联的 SSE 文本为事件序列（测试用）。
    ///
    /// `str::lines()` 按 `\n` 切分并剥离行尾 `\r`，因此同时兼容 LF 与
    /// Windows CRLF，无需手动替换换行符；空行表示事件边界。每个事件块取
    /// 第一条 `data: ` 行的载荷。
    fn log_events_from_sse(sse: &str) -> Vec<ResponseEvent> {
        let mut blocks = vec![String::new()];
        for line in sse.lines() {
            if line.is_empty() {
                blocks.push(String::new());
            } else if let Some(block) = blocks.last_mut() {
                block.push_str(line);
                block.push('\n');
            }
        }

        blocks
            .iter()
            .filter_map(|block| {
                let data = block.lines().find(|line| line.starts_with("data: "))?;
                let json: Value = serde_json::from_str(data.trim_start_matches("data: ")).ok()?;
                serde_json::from_value(json).ok()
            })
            .collect()
    }

    // --- 非流式 decode_response ---

    #[test]
    fn decode_response_with_reasoning_message_and_usage() {
        let wire = wire_response(
            "completed",
            json!([
                {
                    "type": "reasoning",
                    "id": "rs_1",
                    "summary": [
                        {"type": "summary_text", "text": "let me think"},
                        {"type": "summary_text", "text": " carefully"}
                    ]
                },
                {
                    "type": "message",
                    "id": "msg_1",
                    "role": "assistant",
                    "content": [{"type": "output_text", "text": "the answer"}]
                }
            ]),
            Some(sample_usage()),
            None,
        );
        let response = decode_response(wire).unwrap();
        assert_eq!(response.id, "resp_1");
        assert_eq!(response.model, "deepseek-v4-flash");
        assert_eq!(response.role, Role::Assistant);
        assert_eq!(response.content.len(), 2);
        assert!(matches!(
            &response.content[0],
            ContentBlock::Thinking { thinking } if thinking == "let me think carefully"
        ));
        assert_eq!(response.expect_text(1), "the answer");
        assert_eq!(response.stop_reason, Some(StopReason::EndTurn));
        assert_eq!(response.usage, Some(Usage::counts(268, 41, Some(256), 0)));
    }

    fn weather_response(arguments: &str) -> Response {
        let output = json!([{
            "type": "function_call",
            "id": "fc_1",
            "call_id": "call_1",
            "name": "get_weather",
            "arguments": arguments
        }]);
        decode_response(wire_response("completed", output, None, None)).unwrap()
    }

    #[test]
    fn decode_response_function_call_parses_arguments() {
        let response = weather_response("{\"city\":\"Hangzhou\"}");
        assert_eq!(response.content.len(), 1);
        let call = response.expect_tool(0);
        assert_eq!(call.id(), "call_1");
        assert_eq!(call.name(), "get_weather");
        assert_eq!(call.input(), &json!({"city": "Hangzhou"}));
        assert_eq!(response.stop_reason, Some(StopReason::ToolUse));
    }

    /// 非流式 `function_call` 的 `arguments` 原文同样要逐字节留下。
    #[test]
    fn decode_response_keeps_raw_function_call_arguments() {
        let raw = r#"{ "city": "Hangzhou" }"#;
        let response = weather_response(raw);
        let call = response.expect_tool(0);
        assert_eq!(call.raw_arguments(), Some(raw));
    }

    #[test]
    fn decode_response_invalid_arguments_keeps_the_tool_call() {
        let response = weather_response("{");
        let call = response.expect_tool(0);
        assert_eq!(call.id(), "call_1");
        assert_eq!(call.input(), &json!({}));
        assert_eq!(call.raw_arguments(), Some("{"));
    }

    #[test]
    fn decode_response_incomplete_max_output_tokens_maps_to_max_tokens() {
        let wire = wire_response(
            "incomplete",
            json!([
                {
                    "type": "message",
                    "id": "msg_1",
                    "role": "assistant",
                    "content": [{"type": "output_text", "text": "partial"}]
                }
            ]),
            None,
            Some("max_output_tokens"),
        );
        let response = decode_response(wire).unwrap();
        assert_eq!(response.stop_reason, Some(StopReason::MaxTokens));
    }

    #[test]
    fn decode_response_incomplete_content_filter_maps_to_none() {
        let wire = wire_response("incomplete", json!([]), None, Some("content_filter"));
        let response = decode_response(wire).unwrap();
        assert_eq!(response.stop_reason, None);
    }

    #[track_caller]
    fn assert_failed(err: DecodeError) {
        let DecodeError::Failed { message } = err else {
            panic!("expected Failed, got {err:?}");
        };
        assert_eq!(message, "boom");
    }

    #[test]
    fn decode_response_failed_errors() {
        let mut wire = wire_response("failed", json!([]), None, None);
        wire.error = Some(crate::provider::responses::types::WireError {
            code: Some("server_error".to_string()),
            message: Some("boom".to_string()),
            param: None,
        });
        let err = decode_response(wire).unwrap_err();
        assert_failed(err);
    }

    #[test]
    fn decode_response_skips_web_search_call_and_unknown_items() {
        let wire = wire_response(
            "completed",
            json!([
                {"type": "web_search_call", "id": "ws_1"},
                {"type": "message", "id": "msg_1", "role": "assistant",
                 "content": [{"type": "output_text", "text": "hi"}]},
                {"type": "future_item_type", "id": "x"}
            ]),
            None,
            None,
        );
        let response = decode_response(wire).unwrap();
        assert_eq!(response.content.len(), 1);
        assert_eq!(response.expect_text(0), "hi");
    }

    // --- 流式：deepseek 日志重放 ---

    #[test]
    fn deepseek_log_replay_produces_expected_event_sequence() {
        let events = log_events_from_sse(&deepseek_sse());
        assert!(!events.is_empty());
        assert!(matches!(events[0], ResponseEvent::ResponseCreated { .. }));

        let decoded = decode_events(events);

        // MessageStart from response.created
        // 文本块：ContentBlockStart(0, Text) → 14 × TextDelta → ContentBlockStop(0)
        // 工具块：ContentBlockStart(1, ToolUse{call_id, name}) →
        // InputJsonDelta("{}") → ContentBlockStop(1)
        // 终止：MessageDelta{stop_reason: ToolUse, usage} + MessageStop
        let [
            StreamEvent::MessageStart { id, model },
            StreamEvent::ContentBlockStart {
                index: 0,
                block: ContentBlock::Text { .. },
            },
            deltas @ ..,
            StreamEvent::ContentBlockStop { index: 0 },
            StreamEvent::ContentBlockStart {
                index: 1,
                block: ContentBlock::ToolUse(call),
            },
            StreamEvent::ContentBlockDelta {
                index: 1,
                delta: Delta::InputJsonDelta { partial_json },
            },
            StreamEvent::ContentBlockStop { index: 1 },
            StreamEvent::MessageDelta { stop_reason, usage },
            StreamEvent::MessageStop,
        ] = decoded.as_slice()
        else {
            panic!("unexpected event sequence: {decoded:?}");
        };
        assert_eq!(id, "be91d05d-ff00-4efb-b63a-a1a96d13c7a8");
        assert_eq!(model, "deepseek-v4-flash");
        assert_eq!(deltas.len(), 14);
        assert!(
            deltas.iter().all(|event| matches!(
                event,
                StreamEvent::ContentBlockDelta {
                    index: 0,
                    delta: Delta::TextDelta { .. }
                }
            )),
            "{deltas:?}"
        );
        assert_eq!(call.id(), "call_00_C3qv97zqcLotY0gqaJxB7908");
        assert_eq!(call.name(), "get_weather");
        assert_eq!(partial_json, "{}");
        assert_eq!(*stop_reason, Some(StopReason::ToolUse));
        assert_eq!(*usage, Some(Usage::counts(268, 41, Some(256), 0)));
    }

    fn decode_events(events: impl IntoIterator<Item = ResponseEvent>) -> Vec<StreamEvent> {
        let mut decoder = StreamDecoder::default();
        let mut decoded = Vec::new();
        for event in events {
            decoded.extend(decoder.decode_event(event).unwrap());
        }
        decoded.extend(decoder.finish().unwrap());
        decoded
    }

    fn collect(events: impl IntoIterator<Item = ResponseEvent>) -> Response {
        let mut collector = StreamCollector::new();
        for decoded in decode_events(events) {
            collector.push(&decoded);
        }
        collector.finish().unwrap()
    }

    #[test]
    fn deepseek_log_replay_collects_into_response() {
        let events = log_events_from_sse(&deepseek_sse());
        let response = collect(events);
        assert_deepseek_response(&response);
    }

    // --- 流式：grok 日志重放 ---

    #[test]
    fn grok_log_replay_produces_thinking_block() {
        let events = log_events_from_sse(&grok_sse());
        assert!(!events.is_empty());

        let response = collect(events);
        assert_eq!(response.model, "grok-build-0.1");
        assert_eq!(response.stop_reason, Some(StopReason::ToolUse));
        assert_eq!(
            response.usage,
            Some(Usage::counts(304, 149, Some(256), 137))
        );
        assert_eq!(response.content.len(), 2);
        assert!(matches!(
            &response.content[0],
            ContentBlock::Thinking { thinking } if thinking == "The question is: \"What is the temperature in San Francisco?\"\n"
        ));
        let call = response.expect_tool(1);
        assert_eq!(call.id(), "call-b9f824e6-aba8-4c03-865d-e9c485976c0f-0");
        assert_eq!(call.name(), "get_temperature");
        assert_eq!(call.input(), &json!({"location": "San Francisco"}));
    }

    // --- 流式：终止与状态机 ---

    fn response_event(kind: &str, mut response: Value) -> ResponseEvent {
        response["id"] = "r1".into();
        response["model"] = "m1".into();
        response["output"] = json!([]);
        serde_json::from_value(json!({ "type": kind, "response": response })).unwrap()
    }

    fn text_delta(text: &str) -> ResponseEvent {
        serde_json::from_value(json!({
            "type": "response.output_text.delta",
            "output_index": 0,
            "delta": text
        }))
        .unwrap()
    }

    fn started_decoder() -> StreamDecoder {
        let mut decoder = StreamDecoder::default();
        decoder
            .decode_event(response_event("response.created", json!({})))
            .unwrap();
        decoder
    }

    #[test]
    fn streaming_incomplete_terminates_with_max_tokens() {
        let mut decoder = started_decoder();
        let events = decoder
            .decode_event(response_event(
                "response.incomplete",
                json!({
                    "status": "incomplete",
                    "incomplete_details": {"reason": "max_output_tokens"}
                }),
            ))
            .unwrap();
        assert_eq!(events.len(), 1);
        match &events[0] {
            StreamEvent::MessageDelta { stop_reason, .. } => {
                assert_eq!(*stop_reason, Some(StopReason::MaxTokens));
            }
            other => panic!("expected MessageDelta, got {other:?}"),
        }
        assert!(decoder.is_awaiting_done());
        assert!(matches!(
            decoder.finish().unwrap()[0],
            StreamEvent::MessageStop
        ));
    }

    #[test]
    fn streaming_failed_returns_failed_error() {
        let mut decoder = started_decoder();
        let err = decoder
            .decode_event(response_event(
                "response.failed",
                json!({
                    "status": "failed",
                    "error": {"code": "server_error", "message": "boom", "param": null}
                }),
            ))
            .unwrap_err();
        assert_failed(err);
        // 失败后状态机处于 Stopped，后续事件报 DataAfterStop。
        let err = decoder.decode_event(text_delta("x")).unwrap_err();
        assert!(matches!(err, DecodeError::DataAfterStop));
    }

    #[test]
    fn streaming_data_after_finish_errors() {
        let mut decoder = started_decoder();
        decoder
            .decode_event(response_event(
                "response.completed",
                json!({"status": "completed"}),
            ))
            .unwrap();
        let err = decoder.decode_event(text_delta("x")).unwrap_err();
        assert!(matches!(err, DecodeError::DataAfterFinish));
    }

    #[test]
    fn finish_closes_open_text_without_inventing_usage_or_stop_reason() {
        let mut decoder = started_decoder();
        decoder.decode_event(text_delta("partial")).unwrap();
        assert!(matches!(
            decoder.finish().unwrap().as_slice(),
            [
                StreamEvent::ContentBlockStop { index: 0 },
                StreamEvent::MessageDelta {
                    stop_reason: None,
                    usage: None
                },
                StreamEvent::MessageStop,
            ]
        ));
        assert!(matches!(decoder.finish(), Err(DecodeError::DataAfterStop)));
    }

    #[test]
    fn finish_without_start_errors() {
        let mut decoder = StreamDecoder::default();
        let err = decoder.finish().unwrap_err();
        assert!(matches!(err, DecodeError::MissingStart));
    }

    #[test]
    fn completed_with_partial_usage_still_terminates() {
        let response = collect([
            response_event("response.created", json!({})),
            text_delta("hi"),
            response_event(
                "response.completed",
                json!({
                    "status": "completed",
                    "usage": {"output_tokens": 5}
                }),
            ),
        ]);
        assert_eq!(response.stop_reason, Some(StopReason::EndTurn));
        assert_eq!(response.usage, Some(Usage::counts(0, 5, None, 0)));
        assert_eq!(response.expect_text(0), "hi");
    }

    #[test]
    fn completed_with_failed_status_returns_failed_error() {
        let mut decoder = started_decoder();
        let err = decoder
            .decode_event(response_event(
                "response.completed",
                json!({
                    "status": "failed",
                    "error": {"message": "boom"},
                    "usage": {"input_tokens": 3, "output_tokens": 1}
                }),
            ))
            .unwrap_err();
        assert_failed(err);
        let err = decoder.finish().unwrap_err();
        assert!(matches!(err, DecodeError::DataAfterStop));
    }
}
