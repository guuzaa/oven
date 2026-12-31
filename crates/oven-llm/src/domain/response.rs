//! `Usage` / `StopReason` / `Response`：provider 无关的非流式响应模型。

use std::ops::{Add, AddAssign, Sub, SubAssign};

use serde::{Deserialize, Serialize};

use super::message::{ContentBlock, Role, ToolUse, collect_text};

/// 一次调用的 token 用量统计。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct Usage {
    pub input_tokens: u32,
    pub output_tokens: u32,
    /// None means the provider omitted cache details. Some(0) is a measured miss.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub reasoning_tokens: u32,
}

fn is_zero(v: &u32) -> bool {
    *v == 0
}

impl Usage {
    #[cfg(test)]
    pub(crate) fn counts(
        input_tokens: u32,
        output_tokens: u32,
        cache_read_tokens: Option<u32>,
        reasoning_tokens: u32,
    ) -> Self {
        Self {
            input_tokens,
            output_tokens,
            cache_read_tokens,
            reasoning_tokens,
        }
    }

    pub fn reset(&mut self) {
        *self = Default::default();
    }
}

impl Sub for Usage {
    type Output = Usage;
    fn sub(self, rhs: Self) -> Self::Output {
        Usage {
            input_tokens: self.input_tokens.saturating_sub(rhs.input_tokens),
            output_tokens: self.output_tokens.saturating_sub(rhs.output_tokens),
            cache_read_tokens: match (self.cache_read_tokens, rhs.cache_read_tokens) {
                (Some(a), Some(b)) => Some(a.saturating_sub(b)),
                (a, None) if rhs.input_tokens == 0 => a,
                _ => None,
            },
            reasoning_tokens: self.reasoning_tokens.saturating_sub(rhs.reasoning_tokens),
        }
    }
}

impl SubAssign for Usage {
    fn sub_assign(&mut self, rhs: Self) {
        *self = *self - rhs;
    }
}

impl Add for Usage {
    type Output = Usage;

    fn add(self, rhs: Usage) -> Usage {
        Usage {
            input_tokens: self.input_tokens.saturating_add(rhs.input_tokens),
            output_tokens: self.output_tokens.saturating_add(rhs.output_tokens),
            cache_read_tokens: match (self.cache_read_tokens, rhs.cache_read_tokens) {
                (Some(a), Some(b)) => Some(a.saturating_add(b)),
                (None, b) if self.input_tokens == 0 => b,
                (a, None) if rhs.input_tokens == 0 => a,
                _ => None,
            },
            reasoning_tokens: self.reasoning_tokens.saturating_add(rhs.reasoning_tokens),
        }
    }
}

impl AddAssign for Usage {
    fn add_assign(&mut self, rhs: Usage) {
        *self = *self + rhs;
    }
}

/// 停止原因的可读形式：日志和界面上都用这个名字。
impl std::fmt::Display for StopReason {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Self::EndTurn => "end_turn",
            Self::StopSequence => "stop_sequence",
            Self::ToolUse => "tool_use",
            Self::MaxTokens => "max_tokens",
        };
        formatter.write_str(name)
    }
}

/// 响应终止原因，与具体 provider 无关。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    /// 模型自然结束本轮生成。
    EndTurn,
    /// 命中了请求中指定的停止序列。
    StopSequence,
    /// 模型请求调用工具。
    ToolUse,
    /// 达到了 `max_tokens` 限制。
    MaxTokens,
}

/// 一次 LLM 调用的完整非流式响应，与具体 provider 无关。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Response {
    pub id: String,
    pub model: String,
    pub role: Role,
    pub content: Vec<ContentBlock>,
    pub stop_reason: Option<StopReason>,
    pub usage: Option<Usage>,
}

impl Response {
    /// 按出现顺序拼接所有 `Text` 内容块。
    pub fn text(&self) -> String {
        collect_text(&self.content)
    }

    /// 按出现顺序拼接所有 `Thinking` 内容块。
    pub fn thinking(&self) -> String {
        self.content
            .iter()
            .filter_map(|block| match block {
                ContentBlock::Thinking { thinking } => Some(thinking.as_str()),
                _ => None,
            })
            .collect()
    }

    #[cfg(test)]
    #[track_caller]
    pub(crate) fn expect_text(&self, index: usize) -> &str {
        let ContentBlock::Text { text } = &self.content[index] else {
            panic!("expected Text at {index}, got {:?}", self.content[index]);
        };
        text
    }

    #[cfg(test)]
    #[track_caller]
    pub(crate) fn expect_tool(&self, index: usize) -> &ToolUse {
        self.content[index]
            .as_tool_use()
            .expect("expected ToolUse block")
    }

    pub fn tool_calls(&self) -> impl Iterator<Item = &ToolUse> + '_ {
        self.content.iter().filter_map(ContentBlock::as_tool_use)
    }

    pub fn has_tool_calls(&self) -> bool {
        self.tool_calls().next().is_some()
    }

    /// 模型是不是因为要调工具才停下的。
    ///
    /// 严格判定：终止原因还必须是 `ToolUse`。provider 未必报成 `tool_calls`
    /// ——缺字段、报成 `stop`、被 token 上限截断都不算数。「响应里有工具调用
    /// 就跑」的循环应该问 [`has_tool_calls`](Self::has_tool_calls)。
    pub fn stopped_for_tools(&self) -> bool {
        self.stop_reason == Some(StopReason::ToolUse) && self.has_tool_calls()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_default_is_zero() {
        let usage = Usage::default();
        assert_eq!(usage.input_tokens, 0);
        assert_eq!(usage.output_tokens, 0);
        assert_eq!(usage.cache_read_tokens, None);
        assert_eq!(usage.reasoning_tokens, 0);
    }

    #[test]
    fn missing_cache_is_distinct_from_a_reported_zero() {
        let unknown = Usage {
            input_tokens: 10,
            ..Default::default()
        };
        let miss = Usage {
            cache_read_tokens: Some(0),
            ..unknown
        };
        assert_eq!(serde_json::to_value(miss).unwrap()["cache_read_tokens"], 0);
        assert_eq!(
            serde_json::from_value::<Usage>(serde_json::to_value(unknown).unwrap())
                .unwrap()
                .cache_read_tokens,
            None
        );
        assert_eq!((Usage::default() + miss).cache_read_tokens, Some(0));
        assert_eq!((unknown + miss).cache_read_tokens, None);
        assert_eq!((miss + unknown).cache_read_tokens, None);
        assert_eq!((miss - unknown).cache_read_tokens, None);
    }

    #[test]
    fn usage_reset_fields() {
        let mut usage = Usage::counts(10, 20, Some(1), 2);
        usage.reset();
        assert_eq!(usage, Usage::default());
    }

    #[test]
    fn usage_serializes_fields() {
        let usage = Usage::counts(10, 20, None, 0);
        let json = serde_json::to_value(usage).unwrap();
        assert_eq!(json["input_tokens"], 10);
        assert_eq!(json["output_tokens"], 20);
        assert!(json.get("cache_read_tokens").is_none());
        assert!(json.get("reasoning_tokens").is_none());
    }

    #[test]
    fn usage_serializes_cache_read_tokens_when_nonzero() {
        let usage = Usage::counts(10, 20, Some(5), 0);
        let json = serde_json::to_value(usage).unwrap();
        assert_eq!(json["cache_read_tokens"], 5);
    }

    #[test]
    fn usage_serializes_reasoning_tokens_when_nonzero() {
        let usage = Usage::counts(10, 20, None, 8);
        let json = serde_json::to_value(usage).unwrap();
        assert_eq!(json["reasoning_tokens"], 8);
    }

    #[test]
    fn usage_add_sub_all_fields() {
        let a = Usage::counts(10, 20, Some(3), 4);
        let b = Usage::counts(5, 7, Some(1), 2);
        assert_eq!(a + b, Usage::counts(15, 27, Some(4), 6));
        assert_eq!(a - b, Usage::counts(5, 13, Some(2), 2))
    }

    #[test]
    fn usage_add_sub_assign_accumulates() {
        let mut total = Usage::default();
        total += Usage::counts(1, 2, Some(3), 4);
        total += Usage::counts(10, 20, Some(30), 40);
        assert_eq!(total, Usage::counts(11, 22, Some(33), 44));
        total -= Usage::counts(10, 20, Some(30), 40);
        assert_eq!(total, Usage::counts(1, 2, Some(3), 4));
    }

    #[test]
    fn usage_add_saturates_on_overflow() {
        let a = Usage::counts(u32::MAX, u32::MAX - 1, Some(u32::MAX), 0);
        let b = Usage::counts(1, 5, Some(0), u32::MAX);
        assert_eq!(
            a + b,
            Usage::counts(u32::MAX, u32::MAX, Some(u32::MAX), u32::MAX)
        );
    }

    const STOP_REASONS: [(StopReason, &str); 4] = [
        (StopReason::EndTurn, "end_turn"),
        (StopReason::StopSequence, "stop_sequence"),
        (StopReason::ToolUse, "tool_use"),
        (StopReason::MaxTokens, "max_tokens"),
    ];

    #[test]
    fn stop_reason_serializes_snake_case() {
        for (reason, wire) in STOP_REASONS {
            assert_eq!(
                serde_json::to_string(&reason).unwrap(),
                format!(r#""{wire}""#)
            );
        }
    }

    #[test]
    fn stop_reason_round_trips() {
        for (reason, _) in STOP_REASONS {
            crate::assert_json_roundtrip(&reason);
        }
    }

    #[test]
    fn response_serializes_with_optional_fields_present() {
        let response = Response {
            id: "msg_1".to_string(),
            model: "gpt-4".to_string(),
            role: Role::Assistant,
            content: vec![ContentBlock::text("hi")],
            stop_reason: Some(StopReason::EndTurn),
            usage: Some(Usage::counts(5, 7, None, 0)),
        };
        let json = serde_json::to_value(&response).unwrap();
        assert_eq!(json["id"], "msg_1");
        assert_eq!(json["model"], "gpt-4");
        assert_eq!(json["role"], "assistant");
        assert_eq!(json["content"][0]["type"], "text");
        assert_eq!(json["stop_reason"], "end_turn");
        assert_eq!(json["usage"]["input_tokens"], 5);
        assert_eq!(json["usage"]["output_tokens"], 7);
    }

    #[test]
    fn response_allows_none_stop_reason_and_usage() {
        let response = Response {
            id: "msg_2".to_string(),
            model: "gpt-4".to_string(),
            role: Role::Assistant,
            content: vec![],
            stop_reason: None,
            usage: None,
        };
        let json = serde_json::to_value(&response).unwrap();
        assert_eq!(json["stop_reason"], serde_json::Value::Null);
        assert_eq!(json["usage"], serde_json::Value::Null);
    }

    #[test]
    fn response_round_trips_through_json() {
        let response = Response {
            id: "msg_3".to_string(),
            model: "claude-3".to_string(),
            role: Role::Assistant,
            content: vec![ContentBlock::text("42")],
            stop_reason: Some(StopReason::ToolUse),
            usage: Some(Usage::counts(1, 2, None, 0)),
        };
        let json = serde_json::to_string(&response).unwrap();
        let decoded: Response = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.id, response.id);
        assert_eq!(decoded.model, response.model);
        assert_eq!(decoded.role, response.role);
        assert_eq!(decoded.stop_reason, response.stop_reason);
        assert_eq!(decoded.usage, response.usage);
    }

    fn sample_response(content: Vec<ContentBlock>) -> Response {
        Response {
            id: "msg".into(),
            model: "m".into(),
            role: Role::Assistant,
            content,
            stop_reason: None,
            usage: None,
        }
    }

    #[test]
    fn response_text_concatenates_text_blocks_in_order() {
        let response = sample_response(vec![
            ContentBlock::thinking("skip"),
            ContentBlock::text("Hello"),
            ContentBlock::text(" "),
            ContentBlock::text("world"),
            ContentBlock::tool_use("t1", "f", serde_json::json!({})),
        ]);
        assert_eq!(response.text(), "Hello world");
    }

    #[test]
    fn response_text_empty_when_no_text_blocks() {
        let response = sample_response(vec![ContentBlock::thinking("only thinking")]);
        assert_eq!(response.text(), "");
    }

    #[test]
    fn response_thinking_concatenates_thinking_blocks_in_order() {
        let response = sample_response(vec![
            ContentBlock::thinking("let me "),
            ContentBlock::text("ignore"),
            ContentBlock::thinking("think"),
            ContentBlock::tool_use("t1", "f", serde_json::json!({})),
        ]);
        assert_eq!(response.thinking(), "let me think");
    }

    #[test]
    fn response_thinking_empty_when_no_thinking_blocks() {
        let response = sample_response(vec![ContentBlock::text("hi")]);
        assert_eq!(response.thinking(), "");
    }

    #[test]
    fn response_tool_calls_iterates_only_tool_use_blocks() {
        let response = sample_response(vec![
            ContentBlock::text("hi"),
            ContentBlock::tool_use("t1", "a", serde_json::json!({"x": 1})),
            ContentBlock::thinking("..."),
            ContentBlock::tool_use("t2", "b", serde_json::json!({"y": 2})),
        ]);
        let calls: Vec<_> = response.tool_calls().collect();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].id(), "t1");
        assert_eq!(calls[0].name(), "a");
        assert_eq!(calls[1].id(), "t2");
        assert_eq!(calls[1].name(), "b");
    }

    #[test]
    fn response_has_tool_calls() {
        let with = sample_response(vec![ContentBlock::tool_use(
            "t1",
            "f",
            serde_json::json!({}),
        )]);
        let without = sample_response(vec![ContentBlock::text("hi")]);
        assert!(with.has_tool_calls());
        assert!(!without.has_tool_calls());
    }

    #[test]
    fn stopped_for_tools_needs_both_the_reason_and_a_call() {
        let mut response = sample_response(vec![ContentBlock::tool_use(
            "t1",
            "f",
            serde_json::json!({}),
        )]);
        response.stop_reason = Some(StopReason::ToolUse);
        assert!(response.stopped_for_tools());

        response.stop_reason = Some(StopReason::EndTurn);
        assert!(!response.stopped_for_tools());

        response.stop_reason = Some(StopReason::ToolUse);
        response.content = vec![ContentBlock::text("hi")];
        assert!(!response.stopped_for_tools());
    }
}
