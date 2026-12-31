//! encoder: turns the domain `Request` into the OpenAI Responses API wire
//! format `CreateResponseRequest`.
//!
//! Pure functions, no I/O. `options.provider_options` is not read here — the
//! transport layer merges it.

use std::sync::Arc;

use serde::Serializer;
use thiserror::Error;

use super::types::{
    InputContentPart, InputMessageContent, ResponseInputItem, ResponseRequest, ResponseTool,
    WireReasoning,
};
use crate::domain::message::{ContentBlock, Message, Role};
use crate::domain::options::CallOptions;
use crate::domain::request::Request;
use crate::domain::tool::{Tool, ToolChoice};
use crate::provider::message::{WireMessages, encode_user_or_tool, system_text};
use crate::provider::vendor::Channels;

/// `encode_request` 及其子函数的编码失败原因。
#[derive(Debug, Error, PartialEq, Eq, Clone)]
pub enum EncodeError {
    /// 消息角色与内容块组合不受支持（例如 `Role::System` 消息中出现非
    /// `Text` 块，或 `Role::User` 消息中出现 `ToolUse` 块）。
    #[error("invalid content block: {0}")]
    InvalidContent(String),
    /// `ContentBlock::ToolResult.content` 中出现无法编码的内容块。
    #[error("unsupported tool result content for tool_use_id {0}")]
    UnsupportedToolResultContent(String),
}

/// Encodes a `Request` into the OpenAI Responses API wire request body.
///
/// - `req.system` → the top level `instructions`
/// - every message in `messages` goes to `encode_message` by its role
/// - `tools` / `tool_choice` / `reasoning` map one by one
/// - `sampling.stop` is not supported by the Responses API and is ignored
/// - `stream = true` sets the wire `stream` field to `true`
///
/// `options.provider_options` is not read here — the transport layer merges it.
#[cfg(test)]
fn encode_request(
    req: &Request,
    options: &CallOptions,
    reasoning: Channels,
    stream: bool,
) -> Result<ResponseRequest, EncodeError> {
    let mut input: Vec<ResponseInputItem> = Vec::new();

    for message in &req.messages {
        encode_message(message, &mut input)?;
    }

    Ok(request(
        req,
        options,
        reasoning,
        stream,
        (!input.is_empty()).then_some(input),
    ))
}

pub(super) fn serialize_request<S: Serializer<Error = serde_json::Error>>(
    req: &Request,
    options: &CallOptions,
    reasoning: Channels,
    stream: bool,
    serializer: S,
) -> Result<S::Ok, EncodeError> {
    let messages = WireMessages::new(Vec::new(), &req.messages, encode_message)?;
    let wire = request(
        req,
        options,
        reasoning,
        stream,
        (!messages.is_empty()).then_some(&messages),
    );
    messages.write(&wire, serializer, EncodeError::InvalidContent)
}

fn request<M>(
    req: &Request,
    options: &CallOptions,
    reasoning: Channels,
    stream: bool,
    input: Option<M>,
) -> ResponseRequest<M> {
    let tools = (!req.tools.is_empty()).then(|| req.tools.iter().map(encode_tool).collect());

    ResponseRequest {
        model: options.model.wire_id().to_owned(),
        instructions: req.system.clone(),
        input,
        tools,
        tool_choice: encode_tool_choice(&req.tool_choice),
        reasoning: reasoning.level.map(|effort| WireReasoning {
            effort: effort.to_string(),
        }),
        temperature: options.sampling.temperature,
        top_p: options.sampling.top_p,
        max_output_tokens: options.sampling.max_tokens,
        stream,
    }
}

/// 按消息角色分发到具体的编码函数，将结果追加到 `out`。
///
/// `Role::User` / `Role::Assistant` / `Role::Tool` 消息可能展开为多个输入项
/// （消息项 + 独立的 `function_call` / `function_call_output` 项），因此该
/// 函数接收 `&mut Vec<ResponseInputItem>` 而非返回单个输入项。
fn encode_message(message: &Message, out: &mut Vec<ResponseInputItem>) -> Result<(), EncodeError> {
    match message.role {
        Role::System => out.push(encode_system_message(message)?),
        Role::User | Role::Tool => encode_user_or_tool(
            message,
            out,
            EncodeError::InvalidContent,
            encode_user_parts,
            encode_tool_result,
        )?,
        Role::Assistant => encode_assistant_message(message, out)?,
    }
    Ok(())
}

/// 编码一条 `Role::System` 消息：仅允许 `Text` 内容块（拼接为单一文本），
/// 产出 `{"type":"message","role":"system","content":"..."}` 输入项；其余
/// 内容块返回 `EncodeError::InvalidContent`。
fn encode_system_message(message: &Message) -> Result<ResponseInputItem, EncodeError> {
    let text = system_text(message).map_err(EncodeError::InvalidContent)?;
    Ok(ResponseInputItem::Message {
        role: "system".to_string(),
        content: InputMessageContent::Text(text),
    })
}

fn encode_user_parts(pending: &[ContentBlock]) -> Result<ResponseInputItem, EncodeError> {
    let content = match pending {
        [ContentBlock::Text { text }] => InputMessageContent::Text(text.clone()),
        _ => {
            let parts = pending
                .iter()
                .map(|block| {
                    Ok(match block {
                        ContentBlock::Text { text } => {
                            InputContentPart::InputText { text: text.clone() }
                        }
                        ContentBlock::Image { source } => InputContentPart::InputImage {
                            image_url: source.wire_url().map_err(EncodeError::InvalidContent)?,
                        },
                        _ => unreachable!("pending only contains Text/Image blocks"),
                    })
                })
                .collect::<Result<Vec<_>, EncodeError>>()?;
            InputMessageContent::Parts(parts)
        }
    };

    Ok(ResponseInputItem::Message {
        role: "user".to_string(),
        content,
    })
}

fn encode_tool_result(
    tool_use_id: &str,
    content: &[ContentBlock],
    is_error: bool,
) -> Result<ResponseInputItem, EncodeError> {
    let mut output = String::new();
    for block in content {
        match block {
            ContentBlock::Text { text } => output.push_str(text),
            other => {
                let serialized = serde_json::to_string(other).map_err(|_| {
                    EncodeError::UnsupportedToolResultContent(tool_use_id.to_string())
                })?;
                output.push_str(&serialized);
            }
        }
    }

    if is_error {
        output = format!("Error: {output}");
    }

    Ok(ResponseInputItem::FunctionCallOutput {
        call_id: tool_use_id.to_string(),
        output,
    })
}

/// 编码一条 `Role::Assistant` 消息：将连续的 `Text` 块合并为一个 message
/// 输入项（`output_text` 内容部分），将 `ToolUse` 块转换为独立的
/// `function_call` 输入项，保持相对顺序。`Thinking` 块 v1 不回传、直接丢弃。
///
/// `Image` / `ToolResult` 块返回 `EncodeError::InvalidContent`。
fn encode_assistant_message(
    message: &Message,
    out: &mut Vec<ResponseInputItem>,
) -> Result<(), EncodeError> {
    let mut text_parts: Vec<String> = Vec::new();

    for block in &message.content {
        match block {
            ContentBlock::Thinking { .. } => { /* 不回传思维内容 */ }
            ContentBlock::Text { text } => text_parts.push(text.clone()),
            ContentBlock::ToolUse(call) => {
                flush_assistant_text(&mut text_parts, out);
                out.push(ResponseInputItem::FunctionCall {
                    call_id: call.id().to_owned(),
                    name: call.name().to_owned(),
                    // 优先原样回传 wire 原始文本，见 [`ToolUse::wire_arguments`]。
                    arguments: call.wire_arguments(),
                });
            }
            other => {
                return Err(EncodeError::InvalidContent(format!(
                    "assistant message may only contain text, thinking and tool_use blocks, found {other:?}"
                )));
            }
        }
    }

    flush_assistant_text(&mut text_parts, out);
    Ok(())
}

/// 将累积的 assistant 文本部分合并为一个 message 输入项（每个 `Text` 块
/// 对应一个 `output_text` 内容部分）并追加到 `out`；无累积时不产生输入项。
fn flush_assistant_text(text_parts: &mut Vec<String>, out: &mut Vec<ResponseInputItem>) {
    if text_parts.is_empty() {
        return;
    }

    let parts = text_parts
        .drain(..)
        .map(|text| InputContentPart::OutputText { text })
        .collect();
    out.push(ResponseInputItem::Message {
        role: "assistant".to_string(),
        content: InputMessageContent::Parts(parts),
    });
}

/// 编码一个 `Tool` 定义为 wire 格式的 `{"type":"function","name":...,
/// "parameters":{...}}`。工具 schema 键统一使用 `parameters`。
fn encode_tool(tool: &Tool) -> ResponseTool {
    ResponseTool {
        kind: "function".to_string(),
        name: tool.name.clone(),
        description: tool.description.clone(),
        parameters: Arc::clone(&tool.input_schema),
    }
}

/// 编码 `ToolChoice` 为 wire 格式：`Auto→省略`、`None→"none"`、
/// `Any→"required"`、`Tool(name)→{"type":"function","name":name}`。
fn encode_tool_choice(choice: &ToolChoice) -> Option<serde_json::Value> {
    match choice {
        ToolChoice::Auto => None,
        ToolChoice::Any => Some(serde_json::json!("required")),
        ToolChoice::None => Some(serde_json::json!("none")),
        ToolChoice::Tool(name) => Some(serde_json::json!({
            "type": "function",
            "name": name
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::message::ToolUse;
    use crate::domain::message::test_blocks::{png, remote_image, tool_result};
    use crate::domain::options::CallOptions;
    use serde_json::{Value, json};

    #[test]
    fn incremental_json_matches_full_encoding_including_errors() {
        let options = CallOptions::sample();
        for req in crate::provider::message::serialization_cases() {
            for stream in [false, true] {
                let expected = encode_request(&req, &options, Channels::default(), stream)
                    .map(|wire| serde_json::to_vec(&wire).unwrap());
                let mut bytes = Vec::new();
                let written = serialize_request(
                    &req,
                    &options,
                    Channels::default(),
                    stream,
                    &mut serde_json::Serializer::new(&mut bytes),
                );
                assert_eq!(written.map(|()| bytes), expected);
            }
        }
    }

    fn wire(req: Request) -> ResponseRequest {
        encode_request(&req, &CallOptions::sample(), Channels::default(), false).unwrap()
    }

    fn encoded_choice(choice: ToolChoice) -> Option<Value> {
        wire(Request::builder().tool_choice(choice).build()).tool_choice
    }

    fn encode(message: Message) -> Vec<ResponseInputItem> {
        let mut out = Vec::new();
        encode_message(&message, &mut out).unwrap();
        out
    }

    fn text_item(role: &str, text: &str) -> ResponseInputItem {
        ResponseInputItem::Message {
            role: role.into(),
            content: InputMessageContent::Text(text.into()),
        }
    }

    #[track_caller]
    fn call_output(item: &ResponseInputItem) -> &str {
        let ResponseInputItem::FunctionCallOutput { call_id, output } = item else {
            panic!("expected FunctionCallOutput, got {item:?}");
        };
        assert_eq!(call_id, "call_1");
        output
    }

    #[track_caller]
    fn assert_user_parts(blocks: Vec<ContentBlock>, parts: Vec<InputContentPart>) {
        assert_eq!(
            encode(Message::user(blocks)),
            [ResponseInputItem::Message {
                role: "user".into(),
                content: InputMessageContent::Parts(parts),
            }]
        );
    }

    // --- 纯文本请求 ---

    #[test]
    fn system_field_becomes_instructions() {
        let req = Request::builder().system("be helpful").prompt("hi").build();
        let wire = wire(req);
        assert_eq!(wire.instructions.as_deref(), Some("be helpful"));
        assert_eq!(wire.input.as_ref().unwrap().len(), 1);
    }

    #[test]
    fn user_text_message_encodes_as_string_content() {
        let wire = wire(Request::builder().prompt("hello").build());
        assert_eq!(wire.input.unwrap(), [text_item("user", "hello")]);
    }

    #[test]
    fn empty_messages_omit_input() {
        let wire = wire(Request::default());
        assert!(wire.input.is_none());
        assert!(wire.instructions.is_none());
    }

    // --- 多轮：assistant 文本 + ToolUse、ToolResult ---

    /// 重放 `function_call` 时同样原样回传 wire 原始 `arguments`，否则
    /// provider 的模型输出边界缓存单元失配。
    #[test]
    fn encode_replays_raw_function_call_arguments() {
        let raw = r#"{ "city": "Hangzhou" }"#;
        let req = Request {
            messages: vec![Arc::new(Message::assistant(vec![ContentBlock::ToolUse(
                ToolUse::from_raw("call_1", "get_weather", raw.to_string()),
            )]))],
            ..Default::default()
        };
        let wire = wire(req);
        let input = wire.input.unwrap();
        match &input[0] {
            ResponseInputItem::FunctionCall { arguments, .. } => assert_eq!(arguments, raw),
            other => panic!("expected FunctionCall, got {other:?}"),
        }
    }

    #[test]
    fn multi_turn_encodes_items_in_order() {
        let req = Request {
            messages: vec![
                Arc::new(Message::user_text("what's the weather?")),
                Arc::new(Message::assistant(vec![
                    ContentBlock::thinking("let me check"),
                    ContentBlock::text("I'll check."),
                    ContentBlock::tool_use("call_1", "get_weather", json!({"city": "Hangzhou"})),
                ])),
                Arc::new(Message::tool_result("call_1", "sunny", false)),
            ],
            ..Default::default()
        };
        let wire = wire(req);
        let input = wire.input.unwrap();
        assert_eq!(input.len(), 4);

        // 1. user message
        assert_eq!(input[0], text_item("user", "what's the weather?"));

        // 2. assistant message（Thinking 丢弃，文本 → output_text parts）
        assert_eq!(
            input[1],
            ResponseInputItem::Message {
                role: "assistant".into(),
                content: InputMessageContent::Parts(vec![InputContentPart::OutputText {
                    text: "I'll check.".into()
                }])
            }
        );

        // 3. assistant function_call
        let ResponseInputItem::FunctionCall {
            call_id,
            name,
            arguments,
        } = &input[2]
        else {
            panic!("expected FunctionCall, got {:?}", input[2]);
        };
        assert_eq!(call_id, "call_1");
        assert_eq!(name, "get_weather");
        assert_eq!(
            serde_json::from_str::<Value>(arguments).unwrap(),
            json!({"city": "Hangzhou"})
        );

        // 4. function_call_output
        assert_eq!(call_output(&input[3]), "sunny");
    }

    #[test]
    fn assistant_thinking_blocks_are_dropped() {
        let message = Message::assistant(vec![
            ContentBlock::thinking("hidden reasoning"),
            ContentBlock::text("answer"),
        ]);
        let mut out = Vec::new();
        encode_assistant_message(&message, &mut out).unwrap();
        assert_eq!(out.len(), 1);
        match &out[0] {
            ResponseInputItem::Message { content, .. } => {
                let serialized = serde_json::to_string(content).unwrap();
                assert!(!serialized.contains("hidden reasoning"));
            }
            other => panic!("expected Message item, got {other:?}"),
        }
    }

    // --- Role::System 消息 ---

    #[test]
    fn system_message_encodes_as_system_input_item() {
        let req = Request::builder()
            .push_message(Message::system("be terse"))
            .build();
        assert_eq!(wire(req).input.unwrap(), [text_item("system", "be terse")]);
    }

    #[test]
    fn system_message_with_non_text_block_errors() {
        let message = Message {
            role: Role::System,
            content: vec![ContentBlock::tool_use("id1", "f", json!({}))],
        };
        let err = encode_system_message(&message).unwrap_err();
        assert!(matches!(err, EncodeError::InvalidContent(_)));
    }

    // --- 用户消息：多部分与图片 ---

    #[test]
    fn user_text_and_image_become_parts() {
        let image = png("AAAA");
        assert_user_parts(
            vec![ContentBlock::text("what is this?"), image],
            vec![
                InputContentPart::InputText {
                    text: "what is this?".into(),
                },
                InputContentPart::InputImage {
                    image_url: "data:image/png;base64,AAAA".into(),
                },
            ],
        );
    }

    #[test]
    fn user_url_image_passes_through() {
        assert_user_parts(
            vec![remote_image("https://example.com/a.png")],
            vec![InputContentPart::InputImage {
                image_url: "https://example.com/a.png".into(),
            }],
        );
    }

    #[test]
    fn user_tool_result_expands_to_function_call_output() {
        let message = Message::user(vec![
            ContentBlock::text("here is the result:"),
            tool_result("call_1", "42", false),
        ]);
        let out = encode(message);
        assert_eq!(out.len(), 2);
        assert!(matches!(&out[0], ResponseInputItem::Message { .. }));
        assert_eq!(call_output(&out[1]), "42");
    }

    #[test]
    fn tool_result_error_prefixes_output() {
        let message = Message::tool_result("call_1", "boom", true);
        let out = encode(message);
        assert_eq!(call_output(&out[0]), "Error: boom");
    }

    #[test]
    fn tool_result_non_text_block_is_json_serialized() {
        let message = Message::tool(vec![ContentBlock::ToolResult {
            tool_use_id: "call_1".to_string(),
            images: Vec::new(),
            content: vec![ContentBlock::tool_use("inner", "nested", json!({"a": 1}))],
            is_error: false,
        }]);
        let out = encode(message);
        let parsed: Value = serde_json::from_str(call_output(&out[0])).unwrap();
        assert_eq!(parsed["name"], "nested");
        assert_eq!(parsed["input"]["a"], 1);
    }

    #[test]
    fn user_message_with_tool_use_errors() {
        let message = Message::user(vec![ContentBlock::tool_use("id1", "f", json!({}))]);
        let mut out = Vec::new();
        let err = encode_message(&message, &mut out).unwrap_err();
        assert!(matches!(err, EncodeError::InvalidContent(_)));
    }

    // --- tools / tool_choice ---

    #[test]
    fn tools_encode_with_parameters_key() {
        let req = Request {
            tools: vec![Tool {
                name: "get_weather".to_string(),
                description: Some("query weather".to_string()),
                input_schema: Arc::new(json!({"type": "object"})),
            }],
            ..Default::default()
        };
        let wire = wire(req);
        let tools = wire.tools.unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].kind, "function");
        assert_eq!(tools[0].name, "get_weather");
        assert_eq!(tools[0].description.as_deref(), Some("query weather"));
        assert_eq!(tools[0].parameters, Arc::new(json!({"type": "object"})));

        let json = serde_json::to_value(&tools[0]).unwrap();
        assert!(json.get("parameters").is_some());
        assert!(json.get("input_schema").is_none());
    }

    #[test]
    fn tool_choice_auto_is_omitted() {
        assert!(encoded_choice(ToolChoice::Auto).is_none());
    }

    #[test]
    fn tool_choice_none_is_none_string() {
        assert_eq!(encoded_choice(ToolChoice::None), Some(json!("none")));
    }

    #[test]
    fn tool_choice_any_is_required_string() {
        assert_eq!(encoded_choice(ToolChoice::Any), Some(json!("required")));
    }

    #[test]
    fn tool_choice_tool_is_function_object() {
        assert_eq!(
            encoded_choice(ToolChoice::Tool("get_weather".to_string())),
            Some(json!({"type": "function", "name": "get_weather"}))
        );
    }

    // --- reasoning ---

    #[test]
    fn each_level_word_reaches_the_reasoning_field() {
        for word in ["none", "minimal", "low", "medium", "high", "xhigh", "max"] {
            let req = Request::default();
            let wire = encode_request(
                &req,
                &CallOptions::sample(),
                Channels {
                    budget_tokens: None,
                    level: Some(word),
                    toggle: None,
                },
                false,
            )
            .unwrap();
            assert_eq!(wire.reasoning.unwrap().effort, word);
        }
    }

    #[test]
    fn unset_sends_no_reasoning_field() {
        let wire = wire(Request::default());
        assert!(wire.reasoning.is_none());
    }

    // --- sampling ---

    #[test]
    fn sampling_maps_temperature_top_p_max_output_tokens() {
        let req = Request::default();
        let options = CallOptions::sample()
            .temperature(0.5)
            .top_p(0.9)
            .max_tokens(100)
            .stop(vec!["STOP".to_string()]);
        let wire = encode_request(&req, &options, Channels::default(), true).unwrap();
        assert_eq!(wire.temperature, Some(0.5));
        assert_eq!(wire.top_p, Some(0.9));
        assert_eq!(wire.max_output_tokens, Some(100));
        assert!(wire.stream);

        let json = serde_json::to_value(&wire).unwrap();
        assert!(
            json.get("stop").is_none(),
            "stop is not supported and must be ignored"
        );
        assert_eq!(json["stream"], true);
    }

    #[test]
    fn stream_false_by_default() {
        let wire = wire(Request::default());
        assert!(!wire.stream);
    }

    #[test]
    fn assistant_message_with_image_errors() {
        let message = Message::assistant(vec![remote_image("https://example.com/a.png")]);
        let mut out = Vec::new();
        let err = encode_assistant_message(&message, &mut out).unwrap_err();
        assert!(matches!(err, EncodeError::InvalidContent(_)));
    }
}
