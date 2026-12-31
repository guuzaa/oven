//! `Delta` / `StreamEvent`：统一流式事件模型。
//!
//! `StreamEvent` 镜像 Anthropic 的事件粒度；每个 provider 的原生流都被翻译成
//! 这套表示，harness 代码无需关心底层 provider 是谁。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::message::{ContentBlock, Role, ToolUse};
use super::response::{Response, StopReason, Usage};

/// `StreamDecoder` 的生命周期阶段。
///
/// - `Initial`：尚未收到 `response.created`，下一个事件会触发 `MessageStart`。
/// - `Streaming`：已发出 `MessageStart`，正在接收内容事件。
/// - `AwaitingDone`：已收到终止事件（`response.completed` /
///   `response.incomplete`）并发出 `MessageDelta`，等待上层调用 `finish()`
///   产出 `MessageStop`。
/// - `Stopped`：已发出 `MessageStop`，流已结束。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StreamPhase {
    #[default]
    Initial,
    Streaming,
    AwaitingDone,
    Stopped,
}

/// 内容块的增量更新片段。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Delta {
    ThinkingDelta { thinking: String },
    TextDelta { text: String },
    InputJsonDelta { partial_json: String },
}

/// 统一流式事件。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamEvent {
    MessageStart {
        id: String,
        model: String,
    },
    ContentBlockStart {
        index: usize,
        block: ContentBlock,
    },
    ContentBlockDelta {
        index: usize,
        delta: Delta,
    },
    ContentBlockStop {
        index: usize,
    },
    MessageDelta {
        stop_reason: Option<StopReason>,
        usage: Option<Usage>,
    },
    MessageStop,
}

impl StreamEvent {
    /// 事件里的文本增量；不是文本事件时为 `None`。
    pub fn text_delta(&self) -> Option<&str> {
        match self {
            StreamEvent::ContentBlockDelta {
                delta: Delta::TextDelta { text },
                ..
            } => Some(text),
            _ => None,
        }
    }

    /// 事件里的思考增量；不是思考事件时为 `None`。
    pub fn thinking_delta(&self) -> Option<&str> {
        match self {
            StreamEvent::ContentBlockDelta {
                delta: Delta::ThinkingDelta { thinking },
                ..
            } => Some(thinking),
            _ => None,
        }
    }

    /// 事件里的工具参数增量；不是工具参数事件时为 `None`。
    pub fn tool_input_delta(&self) -> Option<&str> {
        match self {
            StreamEvent::ContentBlockDelta {
                delta: Delta::InputJsonDelta { partial_json },
                ..
            } => Some(partial_json),
            _ => None,
        }
    }
}

/// [`StreamCollector::finish`] 可能返回的错误。
#[derive(Debug, Error)]
pub enum StreamCollectorError {
    #[error("{0}")]
    Stream(String),
}

/// 将流式事件累积为一条完整的 [`Response`]。
///
/// 逐条喂入 [`StreamEvent`]，流结束后调用 [`finish`](Self::finish) 拼装成
/// 与 [`Provider::complete`](crate::Provider::complete) 返回的同构 `Response`。
///
/// ```rust
/// # use oven_llm::*;
/// # fn example(stream: impl futures::Stream<Item = std::result::Result<StreamEvent, ProviderError>>) {
/// # futures::executor::block_on(async {
/// use futures::StreamExt;
/// let mut collector = StreamCollector::new();
/// let mut stream = Box::pin(stream);
/// while let Some(event) = stream.next().await {
///     collector.push(&event?);
/// }
/// let response = collector.finish()?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// # });
/// # }
/// ```
#[derive(Default)]
pub struct StreamCollector {
    id: Option<String>,
    model: Option<String>,
    blocks: BTreeMap<usize, ContentBlock>,
    tool_arguments: BTreeMap<usize, String>,
    stop_reason: Option<StopReason>,
    usage: Option<Usage>,
}

impl StreamCollector {
    /// 创建空的收集器。
    pub fn new() -> Self {
        Self::default()
    }

    /// 喂入一条流式事件。
    ///
    /// 调用方可在调用前检查事件内容（例如将文本 delta 打印到终端），
    /// 因为参数为 `&StreamEvent`。
    pub fn push(&mut self, event: &StreamEvent) {
        match event {
            StreamEvent::MessageStart { id, model } => {
                self.id = Some(id.clone());
                self.model = Some(model.clone());
            }
            StreamEvent::ContentBlockStart { index, block } => {
                if let ContentBlock::ToolUse(call) = block {
                    // 起始块可能已经带着 wire 原始文本（有的 provider 一次给全
                    // 参数），否则退回占位 `input`：流式阶段它只是一个空串或已到
                    // 达的参数片段，`InputJsonDelta` 会继续往后拼。
                    let initial_arguments = match call.raw_arguments() {
                        Some(raw) => raw.to_owned(),
                        None => match call.input() {
                            serde_json::Value::String(arguments) => arguments.clone(),
                            arguments => arguments.to_string(),
                        },
                    };
                    self.tool_arguments.insert(*index, initial_arguments);
                }
                self.blocks.insert(*index, block.clone());
            }
            StreamEvent::ContentBlockDelta { index, delta } => match delta {
                Delta::ThinkingDelta { thinking } => {
                    if let Some(ContentBlock::Thinking {
                        thinking: accumulated,
                    }) = self.blocks.get_mut(index)
                    {
                        accumulated.push_str(thinking);
                    }
                }
                Delta::TextDelta { text } => {
                    if let Some(ContentBlock::Text { text: accumulated }) =
                        self.blocks.get_mut(index)
                    {
                        accumulated.push_str(text);
                    }
                }
                Delta::InputJsonDelta { partial_json } => {
                    if let Some(arguments) = self.tool_arguments.get_mut(index) {
                        arguments.push_str(partial_json);
                    }
                }
            },
            StreamEvent::MessageDelta { stop_reason, usage } => {
                self.stop_reason = *stop_reason;
                self.usage = *usage;
            }
            StreamEvent::ContentBlockStop { .. } | StreamEvent::MessageStop => {}
        }
    }

    /// 将收集到的流式事件拼装为一条完整的 [`Response`]。
    ///
    /// 此方法同步执行，会解析分片的工具参数 JSON。
    pub fn finish(self) -> Result<Response, StreamCollectorError> {
        let id = self
            .id
            .ok_or_else(|| StreamCollectorError::Stream("missing MessageStart event".into()))?;
        let model = self.model.unwrap_or_default();

        let mut blocks = self.blocks;

        for (index, raw_arguments) in self.tool_arguments {
            // 空串没有可回传的原文。合法 JSON 逐字节保留，供缓存命中。非法
            // JSON（模型把参数截断在 `{` 之类）不让整轮失败：原文留下，由
            // agent 把它作为这次工具调用的错误交回模型。
            let Some(ContentBlock::ToolUse(call)) = blocks.get_mut(&index) else {
                return Err(StreamCollectorError::Stream(format!(
                    "tool arguments collected for non-tool block {index}"
                )));
            };
            let (id, name) = (call.id.clone(), call.name.clone());
            *call = ToolUse::from_raw(id, name, raw_arguments);
        }

        Ok(Response {
            id,
            model,
            role: Role::Assistant,
            content: blocks.into_values().collect(),
            stop_reason: self.stop_reason,
            usage: self.usage,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delta_text_serializes_correctly() {
        let delta = Delta::TextDelta {
            text: "hello".to_string(),
        };
        let json = serde_json::to_value(&delta).unwrap();
        assert_eq!(json["type"], "text_delta");
        assert_eq!(json["text"], "hello");
        let decoded: Delta = serde_json::from_value(json).unwrap();
        assert_eq!(decoded, delta);
    }

    #[test]
    fn delta_thinking_serializes_correctly() {
        let delta = Delta::ThinkingDelta {
            thinking: "let me reason...".to_string(),
        };
        let json = serde_json::to_value(&delta).unwrap();
        assert_eq!(json["type"], "thinking_delta");
        assert_eq!(json["thinking"], "let me reason...");
        let decoded: Delta = serde_json::from_value(json).unwrap();
        assert_eq!(decoded, delta);
    }

    #[test]
    fn delta_input_json_round_trips() {
        let delta = Delta::InputJsonDelta {
            partial_json: "{\"a\":1}".to_string(),
        };
        crate::assert_json_roundtrip(&delta);
    }

    #[track_caller]
    fn serialized(event: StreamEvent, kind: &str) -> serde_json::Value {
        let json = serde_json::to_value(event).unwrap();
        assert_eq!(json["type"], kind);
        json
    }

    #[test]
    fn stream_event_message_start_serializes_correctly() {
        let event = StreamEvent::MessageStart {
            id: "msg_1".to_string(),
            model: "gpt-4".to_string(),
        };
        let json = serialized(event, "message_start");
        assert_eq!(json["id"], "msg_1");
        assert_eq!(json["model"], "gpt-4");
    }

    #[test]
    fn stream_event_content_block_start_serializes_correctly() {
        let event = StreamEvent::ContentBlockStart {
            index: 0,
            block: ContentBlock::text("hi"),
        };
        let json = serialized(event, "content_block_start");
        assert_eq!(json["index"], 0);
        assert_eq!(json["block"]["type"], "text");
        assert_eq!(json["block"]["text"], "hi");
    }

    #[test]
    fn stream_event_content_block_delta_serializes_correctly() {
        let event = StreamEvent::ContentBlockDelta {
            index: 1,
            delta: Delta::TextDelta {
                text: "chunk".to_string(),
            },
        };
        let json = serialized(event, "content_block_delta");
        assert_eq!(json["index"], 1);
    }

    #[test]
    fn stream_event_content_block_stop_serializes_correctly() {
        let event = StreamEvent::ContentBlockStop { index: 2 };
        let json = serialized(event, "content_block_stop");
        assert_eq!(json["index"], 2);
    }

    #[test]
    fn stream_event_message_delta_serializes_with_optional_fields() {
        let event = StreamEvent::MessageDelta {
            stop_reason: Some(StopReason::EndTurn),
            usage: Some(Usage::counts(3, 4, None, 0)),
        };
        let json = serialized(event, "message_delta");
        assert_eq!(json["stop_reason"], "end_turn");
        assert_eq!(json["usage"]["input_tokens"], 3);
        assert_eq!(json["usage"]["output_tokens"], 4);
    }

    #[test]
    fn stream_event_message_delta_allows_none_fields() {
        let event = StreamEvent::MessageDelta {
            stop_reason: None,
            usage: None,
        };
        let json = serialized(event, "message_delta");
        assert_eq!(json["stop_reason"], serde_json::Value::Null);
        assert_eq!(json["usage"], serde_json::Value::Null);
    }

    #[test]
    fn stream_event_message_stop_serializes_correctly() {
        serialized(StreamEvent::MessageStop, "message_stop");
    }

    #[test]
    fn stream_event_round_trips_through_json() {
        let event = StreamEvent::ContentBlockDelta {
            index: 5,
            delta: Delta::InputJsonDelta {
                partial_json: "{\"x\":1}".to_string(),
            },
        };
        let json = serde_json::to_string(&event).unwrap();
        let decoded: StreamEvent = serde_json::from_str(&json).unwrap();
        let StreamEvent::ContentBlockDelta { index, delta } = decoded else {
            panic!("expected ContentBlockDelta");
        };
        assert_eq!(index, 5);
        assert_eq!(
            delta,
            Delta::InputJsonDelta {
                partial_json: r#"{"x":1}"#.into()
            }
        );
    }

    fn collector(id: &str, model: &str) -> StreamCollector {
        let mut c = StreamCollector::new();
        c.push(&StreamEvent::MessageStart {
            id: id.into(),
            model: model.into(),
        });
        c
    }

    fn push_text(c: &mut StreamCollector, index: usize, parts: &[&str]) {
        c.push(&StreamEvent::ContentBlockStart {
            index,
            block: ContentBlock::text(""),
        });
        for &text in parts {
            c.push(&StreamEvent::ContentBlockDelta {
                index,
                delta: Delta::TextDelta { text: text.into() },
            });
        }
    }

    fn start_tool(c: &mut StreamCollector, index: usize, id: &str, name: &str) {
        c.push(&StreamEvent::ContentBlockStart {
            index,
            block: ContentBlock::tool_use(id, name, serde_json::Value::String(String::new())),
        });
    }

    fn push_arguments(c: &mut StreamCollector, index: usize, fragment: &str) {
        c.push(&StreamEvent::ContentBlockDelta {
            index,
            delta: Delta::InputJsonDelta {
                partial_json: fragment.into(),
            },
        });
    }

    fn finish_tools(mut c: StreamCollector) -> Response {
        c.push(&StreamEvent::MessageDelta {
            stop_reason: Some(StopReason::ToolUse),
            usage: None,
        });
        c.finish().unwrap()
    }

    #[test]
    fn collector_text_only_stream() {
        let mut c = collector("msg_1", "gpt-4");
        push_text(&mut c, 0, &["Hello", " world"]);
        c.push(&StreamEvent::ContentBlockStop { index: 0 });
        c.push(&StreamEvent::MessageDelta {
            stop_reason: Some(StopReason::EndTurn),
            usage: Some(Usage::counts(10, 5, None, 0)),
        });
        c.push(&StreamEvent::MessageStop);

        let resp = c.finish().unwrap();
        assert_eq!(resp.id, "msg_1");
        assert_eq!(resp.model, "gpt-4");
        assert_eq!(resp.stop_reason, Some(StopReason::EndTurn));
        assert_eq!(resp.usage, Some(Usage::counts(10, 5, None, 0)));
        assert!(
            matches!(resp.content.as_slice(), [ContentBlock::Text { text }] if text == "Hello world")
        );
    }

    #[test]
    fn collector_thinking_and_text_blocks() {
        let mut c = collector("msg_2", "claude-3");
        c.push(&StreamEvent::ContentBlockStart {
            index: 0,
            block: ContentBlock::thinking(""),
        });
        for thinking in ["let me", " think"] {
            c.push(&StreamEvent::ContentBlockDelta {
                index: 0,
                delta: Delta::ThinkingDelta {
                    thinking: thinking.into(),
                },
            });
        }
        push_text(&mut c, 1, &["answer"]);
        c.push(&StreamEvent::MessageDelta {
            stop_reason: Some(StopReason::EndTurn),
            usage: None,
        });

        let resp = c.finish().unwrap();
        assert!(matches!(
            resp.content.as_slice(),
            [ContentBlock::Thinking { thinking }, ContentBlock::Text { text }]
                if thinking == "let me think" && text == "answer"
        ));
    }

    #[test]
    fn collector_tool_use_with_json_arguments() {
        let mut c = collector("msg_3", "gpt-4");
        start_tool(&mut c, 0, "tool_1", "read_file");
        push_arguments(&mut c, 0, "{\"path\":");
        push_arguments(&mut c, 0, "\"src/main.rs\"}");
        let resp = finish_tools(c);
        assert_eq!(resp.stop_reason, Some(StopReason::ToolUse));
        assert_eq!(resp.content.len(), 1);
        let call = resp.expect_tool(0);
        assert_eq!(call.id(), "tool_1");
        assert_eq!(call.name(), "read_file");
        assert_eq!(call.input()["path"], "src/main.rs");
    }

    /// deepseek 生成的是 `{"location": "Hangzhou"}`（冒号后有空格）。重放必须
    /// 逐字节保留这段文本：provider 的隐式缓存按「完整匹配缓存单元」判定，重新
    /// 序列化会让「模型输出结束位置」的单元永远失配。
    #[test]
    fn collector_preserves_raw_tool_arguments_byte_for_byte() {
        let raw = r#"{"location": "Hangzhou, Zhejiang"}"#;
        let mut c = collector("msg_raw", "deepseek-flash");
        start_tool(&mut c, 0, "call_1", "probe");
        // 与真实 SSE 一致：参数是分片到达的。
        let fragments = [
            "{",
            r#""location""#,
            r#": "#,
            r#""Hang"#,
            "zhou",
            r#", Zhejiang""#,
            "}",
        ];
        assert_eq!(fragments.concat(), raw);
        for fragment in fragments {
            push_arguments(&mut c, 0, fragment);
        }
        let resp = finish_tools(c);
        let call = resp.expect_tool(0);
        assert_eq!(call.raw_arguments(), Some(raw));
        assert_eq!(call.input()["location"], "Hangzhou, Zhejiang");
    }

    /// 起始块已经带着 wire 原始文本时，以它为准（部分 provider 一次给全参数）。
    #[test]
    fn collector_prefers_raw_arguments_from_block_start() {
        let raw = r#"{ "path": "a.rs" }"#;
        let mut c = collector("msg_start_raw", "gpt-4");
        c.push(&StreamEvent::ContentBlockStart {
            index: 0,
            block: ContentBlock::ToolUse(ToolUse::from_raw("call_1", "read_file", raw.to_string())),
        });
        let resp = finish_tools(c);
        let call = resp.expect_tool(0);
        assert_eq!(call.raw_arguments(), Some(raw));
    }

    /// 模型一个参数都没吐时没有可回传的原文，交给 encoder 紧凑序列化 `{}`。
    #[test]
    fn collector_empty_arguments_leave_no_raw_text() {
        let mut c = collector("msg_empty_args", "gpt-4");
        start_tool(&mut c, 0, "call_1", "noop");
        let resp = finish_tools(c);
        let call = resp.expect_tool(0);
        assert_eq!(call.raw_arguments(), None);
        assert_eq!(call.input(), &serde_json::json!({}));
    }

    #[test]
    fn collector_missing_message_start_errors() {
        let c = StreamCollector::new();
        let err = c.finish().unwrap_err();
        assert!(err.to_string().contains("missing MessageStart"));
    }

    /// 参数被截断成 `{` 时（serde：EOF while parsing an object at line 1 column 1）
    /// 不能让整条响应失败，否则这一轮里其它已经拼好的工具调用也会被丢掉。
    #[test]
    fn collector_invalid_tool_json_keeps_the_call() {
        let mut c = collector("msg_4", "gpt-4");
        start_tool(&mut c, 0, "tool_ok", "read_file");
        push_arguments(&mut c, 0, r#"{"path":"a.rs"}"#);
        start_tool(&mut c, 3, "tool_bad", "read_file");
        push_arguments(&mut c, 3, "{");
        let resp = finish_tools(c);
        assert_eq!(resp.content.len(), 2);
        let call = resp.expect_tool(0);
        assert_eq!(call.id(), "tool_ok");
        assert_eq!(call.input()["path"], "a.rs");
        let call = resp.expect_tool(1);
        assert_eq!(call.id(), "tool_bad");
        assert_eq!(call.input(), &serde_json::json!({}));
        assert_eq!(call.raw_arguments(), Some("{"));
    }

    #[test]
    fn collector_default_is_same_as_new() {
        let c = StreamCollector::default();
        assert!(c.id.is_none());
        assert!(c.blocks.is_empty());
    }
}
