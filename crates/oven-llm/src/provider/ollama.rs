//! Ollama native chat. Each NDJSON record carries a message fragment and
//! complete tool calls. The last record also carries usage and the stop reason.
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Value, json};

use super::completions::types::{
    ChatCompletionChunk, WireMessage, WireStreamChoice, WireStreamDelta, WireStreamToolCall,
    WireStreamToolCallFunction, WireUsage,
};
use super::completions::{
    CompletionsDecodeError, CompletionsEncodeError, decoder::StreamDecoder, encoder,
};
use super::transport::{Frame, HttpProvider, Protocol};
use super::vendor::Channels;
use super::{ProviderError, ProviderKind, Result};
use crate::domain::{
    CallOptions, Request, Response, StreamCollector, StreamCollectorError, StreamEvent, ToolChoice,
};

pub(super) type OllamaProvider = HttpProvider<Ollama>;
pub(super) struct Ollama;

static NEXT_CALL: AtomicU64 = AtomicU64::new(1);

fn message(wire: WireMessage, names: &mut HashMap<String, String>) -> Result<Value> {
    let mut msg = json!({"role":wire.role,"content":""});
    match wire.content {
        Some(Value::Array(parts)) => {
            let mut text = String::new();
            let mut images = Vec::new();
            for part in parts {
                if let Some(t) = part["text"].as_str() {
                    text.push_str(t);
                } else if let Some(url) = part["image_url"]["url"].as_str() {
                    let (_, data) = url.split_once(";base64,").ok_or_else(|| {
                        CompletionsEncodeError::InvalidContent(
                            "Ollama requires inline base64 images".into(),
                        )
                    })?;
                    images.push(data.to_owned());
                }
            }
            msg["content"] = text.into();
            msg["images"] = images.into();
        }
        Some(content) => msg["content"] = content,
        None => {}
    }
    if let Some(thinking) = wire.reasoning_content {
        msg["thinking"] = thinking.into();
    }
    if let Some(calls) = wire.tool_calls {
        let mut tools = Vec::new();
        for call in calls {
            let function = call.function;
            let arguments: Value =
                serde_json::from_str(&function.arguments).map_err(Ollama::encode_error)?;
            names.insert(call.id.clone(), function.name.clone());
            tools.push(json!({"id":call.id,"type":"function","function":{"name":function.name,"arguments":arguments}}));
        }
        msg["tool_calls"] = tools.into();
    }
    if let Some(id) = wire.tool_call_id {
        if let Some(name) = names.remove(&id) {
            msg["tool_name"] = name.into();
        }
        msg["tool_call_id"] = id.into();
    }
    Ok(msg)
}

#[derive(Deserialize)]
pub(super) struct Record {
    #[serde(default)]
    model: String,
    #[serde(default)]
    created_at: String,
    message: Option<ChatMessage>,
    #[serde(default)]
    done: bool,
    done_reason: Option<String>,
    prompt_eval_count: Option<u32>,
    eval_count: Option<u32>,
    prompt_eval_cached_count: Option<u32>,
    error: Option<String>,
}

#[derive(Default, Deserialize)]
struct ChatMessage {
    role: Option<String>,
    content: Option<String>,
    thinking: Option<String>,
    tool_calls: Option<Vec<Call>>,
}

#[derive(Deserialize)]
struct Call {
    id: Option<String>,
    function: Function,
}

#[derive(Deserialize)]
struct Function {
    name: String,
    arguments: Value,
}

#[derive(Default)]
pub(super) struct Decoder {
    stream: StreamDecoder,
    calls: u32,
}

impl Decoder {
    fn record(&mut self, record: Record) -> Result<Frame> {
        if let Some(error) = record.error {
            return Err(StreamCollectorError::Stream(error).into());
        }
        if record.message.is_none() && !record.done {
            return Err(CompletionsDecodeError::MissingChoice.into());
        }
        let message = record.message.unwrap_or_default();
        if let Some(role) = message.role
            && role != "assistant"
        {
            return Err(CompletionsDecodeError::UnexpectedRole { role }.into());
        }
        let mut calls = Vec::new();
        for call in message.tool_calls.unwrap_or_default() {
            let id = call
                .id
                .filter(|id| !id.is_empty())
                .unwrap_or_else(|| format!("ollama-{}", NEXT_CALL.fetch_add(1, Ordering::Relaxed)));
            calls.push(WireStreamToolCall {
                index: self.calls,
                id: Some(id),
                kind: Some("function".into()),
                function: Some(WireStreamToolCallFunction {
                    name: Some(call.function.name),
                    arguments: Some(match call.function.arguments {
                        Value::String(raw) => raw,
                        value => value.to_string(),
                    }),
                }),
            });
            self.calls += 1;
        }
        let finish_reason = record.done.then(|| {
            if record.done_reason.as_deref() == Some("length") {
                "length"
            } else if self.calls > 0 {
                "tool_calls"
            } else {
                "stop"
            }
            .to_owned()
        });
        let usage =
            (record.eval_count.is_some() || record.prompt_eval_count.is_some()).then(|| {
                WireUsage {
                    prompt_tokens: record.prompt_eval_count.unwrap_or_default(),
                    completion_tokens: record.eval_count.unwrap_or_default(),
                    cached_tokens: record.prompt_eval_cached_count,
                    ..Default::default()
                }
            });
        let events = self.stream.decode_chunk(ChatCompletionChunk {
            id: record.created_at,
            model: record.model,
            choices: vec![WireStreamChoice {
                index: 0,
                finish_reason,
                delta: WireStreamDelta {
                    title: None,
                    role: None,
                    content: message.content.filter(|s| !s.is_empty()),
                    reasoning_content: message.thinking.filter(|s| !s.is_empty()),
                    tool_calls: Some(calls),
                },
            }],
            usage,
        })?;
        Ok(Frame {
            title: None,
            events,
            terminal: record.done,
        })
    }
}

impl Protocol for Ollama {
    const KIND: ProviderKind = ProviderKind::Ollama;
    const PATH: &'static str = "chat";
    const EARLY_EOF: &'static str = "Ollama stream ended before done";
    type WireResponse = Record;
    type Decoder = Decoder;

    fn encode<S: Serializer<Error = serde_json::Error>>(
        req: &Request,
        options: &CallOptions,
        reasoning: Channels,
        stream: bool,
        serializer: S,
    ) -> Result<S::Ok> {
        let wire = encoder::encode_request(req, options, reasoning, stream)?;
        let mut names = HashMap::new();
        let messages = wire
            .messages
            .into_iter()
            .map(|m| message(m, &mut names))
            .collect::<Result<Vec<_>>>()?;
        let mut body = json!({"model":wire.model,"messages":messages,"stream":stream});
        if let Some(mut tools) = wire.tools
            && !matches!(req.tool_choice, ToolChoice::None)
        {
            if let ToolChoice::Tool(name) = &req.tool_choice {
                tools.retain(|tool| tool.function.name == *name);
            }
            body["tools"] = json!(tools);
        }
        if let Some(level) = reasoning.level {
            body["think"] = if level == "none" {
                Value::Bool(false)
            } else {
                level.into()
            };
        } else if let Some(enabled) = reasoning.toggle {
            body["think"] = Value::Bool(enabled);
        }
        let mut sampling = json!({});
        if let Some(limit) = wire.max_tokens {
            sampling["num_predict"] = limit.into();
        }
        if let Some(t) = wire.temperature {
            sampling["temperature"] = t.into();
        }
        if let Some(p) = wire.top_p {
            sampling["top_p"] = p.into();
        }
        if let Some(stop) = &options.sampling.stop {
            sampling["stop"] = json!(stop);
        }
        if sampling != json!({}) {
            body["options"] = sampling;
        }
        body.serialize(serializer).map_err(Self::encode_error)
    }

    fn encode_error(error: serde_json::Error) -> ProviderError {
        CompletionsEncodeError::InvalidContent(error.to_string()).into()
    }
    fn decode_error(error: serde_json::Error) -> ProviderError {
        CompletionsDecodeError::Json(error).into()
    }
    fn decode(record: Record) -> Result<Response> {
        let mut decoder = Decoder::default();
        let mut collector = StreamCollector::new();
        let frame = decoder.record(record)?;
        if !frame.terminal {
            return Err(StreamCollectorError::Stream(Self::EARLY_EOF.into()).into());
        }
        for event in frame.events.into_iter().chain(Self::finish(&mut decoder)?) {
            collector.push(&event);
        }
        Ok(collector.finish()?)
    }
    fn decode_data(decoder: &mut Decoder, data: &str) -> Result<Frame> {
        decoder.record(serde_json::from_str(data).map_err(Self::decode_error)?)
    }
    fn finish(decoder: &mut Decoder) -> Result<Vec<StreamEvent>> {
        Ok(decoder.stream.finish()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ProviderBuilder, ProviderName, StopReason};
    use futures::{StreamExt, TryStreamExt};
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{body_partial_json, header, method, path},
    };

    #[tokio::test]
    async fn native_chat_preserves_namespaces_tags_tools_and_usage() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/tags"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"models":[{"name":"team/model:8b"}]})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let records = [
            json!({"model":"team/model:8b","message":{"thinking":"check"}}),
            json!({"model":"team/model:8b","message":{"content":"你好"}}),
            json!({"model":"team/model:8b","message":{"tool_calls":[{"function":{"name":"lookup","arguments":{"query":"oven"}}}]}}),
            json!({"model":"team/model:8b","done":true,"done_reason":"stop","prompt_eval_count":9,"eval_count":7}),
        ];
        let body = records
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\r\n\n");
        Mock::given(method("POST"))
            .and(path("/api/chat"))
            .and(body_partial_json(json!({
                "model":"team/model:8b","stream":true,"options":{"num_predict":16},
                "messages":[{"role":"user","content":"hi"}]
            })))
            .respond_with(ResponseTemplate::new(200).set_body_raw(body, "application/x-ndjson"))
            .expect(1)
            .mount(&server)
            .await;
        let provider = ProviderBuilder::new(ProviderKind::Ollama)
            .provider_name(ProviderName::from("ollama"))
            .base_url(format!("{}/api/", server.uri()))
            .build()
            .unwrap();
        let slug = provider.list_models().await.unwrap()[0].slug();
        assert_eq!(slug, "ollama/team/model:8b");
        let mut stream = provider
            .stream(
                &Request::builder().prompt("hi").build(),
                &CallOptions::new(slug).max_tokens(16),
            )
            .await
            .unwrap();
        let mut collector = StreamCollector::new();
        while let Some(event) = stream.next().await {
            collector.push(&event.unwrap());
        }
        let output = collector.finish().unwrap();
        assert_eq!(output.text(), "你好");
        assert_eq!(output.stop_reason, Some(StopReason::ToolUse));
        let call = output.tool_calls().next().unwrap();
        assert_eq!(call.name, "lookup");
        assert_eq!(call.input, json!({"query":"oven"}));
        assert!(!call.id.is_empty());
        let usage = output.usage.unwrap();
        assert_eq!((usage.input_tokens, usage.output_tokens), (9, 7));
        assert!(
            server
                .received_requests()
                .await
                .unwrap()
                .iter()
                .all(|r| !r.headers.contains_key("authorization"))
        );
    }

    #[tokio::test]
    async fn rejects_truncated_and_error_records() {
        let server = MockServer::start().await;
        Mock::given(path("/api/chat"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "model":"test","message":{"content":"partial"},"done":false
            })))
            .mount(&server)
            .await;
        let provider = ProviderBuilder::provider()
            .provider_name(ProviderName::from("ollama"))
            .base_url(server.uri())
            .build()
            .unwrap();
        let request = Request::builder().prompt("hi").build();
        let options = CallOptions::new("ollama/test");
        assert!(provider.complete(&request, &options).await.is_err());
        let stream = provider.stream(&request, &options).await.unwrap();
        assert!(
            stream
                .try_collect::<Vec<_>>()
                .await
                .unwrap_err()
                .to_string()
                .contains(Ollama::EARLY_EOF)
        );
        assert!(Ollama::decode_data(&mut Decoder::default(), r#"{"error":"bad model"}"#).is_err());
    }

    #[tokio::test]
    async fn llama_cpp_accepts_versioned_base_and_optional_auth() {
        let server = MockServer::start().await;
        Mock::given(path("/v1/models"))
            .and(header("authorization", "Bearer test"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data":[{"id":"tiny"}]})))
            .mount(&server)
            .await;
        Mock::given(path("/v1/chat/completions")).and(body_partial_json(json!({"model":"tiny"})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id":"c","model":"tiny","choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}]
            }))).mount(&server).await;
        let provider = ProviderBuilder::provider()
            .provider_name(ProviderName::from("llama.cpp"))
            .base_url(format!("{}/v1/", server.uri()))
            .api_key("test")
            .build()
            .unwrap();
        assert_eq!(provider.protocol(), Some(ProviderKind::LlamaCpp));
        let slug = provider.list_models().await.unwrap()[0].slug();
        assert_eq!(slug, "llamacpp/tiny");
        let response = provider
            .complete(
                &Request::builder().prompt("hi").build(),
                &CallOptions::new(slug),
            )
            .await
            .unwrap();
        assert_eq!(response.text(), "ok");
    }
}
