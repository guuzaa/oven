//! 录放式回归测试：把录到的一次 HTTP 交互重放一遍。
//!
//! 一个录制文件是一次交互的正文（不含请求头）：
//! - `request`：发给厂商的 wire body
//! - `response`：厂商回的原始响应
//!
//! 重放时用同一份输入重新编码，断言 wire body 与录制的一致；再把录到的响应
//! 喂给解码器，断言得到的是预期的领域对象。encoder 或 decoder 一改，这里就红。
//!
//! fixture 按厂商文档的响应形状手写；拿到真实 key 后可以用录到的响应替换，
//! 测试本身不用改。

use std::path::Path;
use std::sync::Arc;

use serde::Deserialize;

use super::completions::CompletionsProvider;
use super::responses::ResponsesProvider;
use super::transport::{HttpProvider, Protocol};
use crate::domain::{CallOptions, Message, ReasoningEffort, Request, Response};
use crate::provider::Provider;

/// 一条录制：请求正文与响应正文。
#[derive(Debug, Deserialize)]
struct Recording {
    request: serde_json::Value,
    response: serde_json::Value,
}

/// 读取 `yakbak/` 下的录制（测试用）。
///
/// 运行期读取而非 `include_str!` 嵌入，录制变更不需要重编译。
fn load(name: &str) -> Recording {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/provider/yakbak")
        .join(name);
    let raw = std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("failed to read yakbak recording {path:?}: {err}"));
    serde_json::from_str(&raw)
        .unwrap_or_else(|err| panic!("failed to parse yakbak recording {path:?}: {err}"))
}

fn replay<P: Protocol>(file: &str, provider: HttpProvider<P>, options: CallOptions) -> Response {
    let recording = load(file);
    let request = Request {
        messages: vec![Arc::new(Message::user_text("求 1+1。"))],
        ..Default::default()
    };
    let model = provider.resolve_model(&options.model);
    let body = provider
        .build_body(&request, &options, model, false)
        .unwrap();
    assert_eq!(body, recording.request);
    let wire = serde_json::from_value(recording.response).unwrap();
    P::decode(wire).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kimi_k3_takes_the_level_and_reads_the_thinking_back() {
        let response = replay(
            "kimi_k3.json",
            CompletionsProvider::moonshot("k"),
            CallOptions::new("kimi-k3").reasoning_effort(ReasoningEffort::High),
        );
        assert_eq!(response.thinking(), "用户问的是加法，结果是 2。");
        assert_eq!(response.text(), "1+1=2。");
    }

    #[test]
    fn kimi_k2_6_takes_the_switch_and_thinks_nothing() {
        let response = replay(
            "kimi_k2_6.json",
            CompletionsProvider::moonshot("k"),
            CallOptions::new("kimi-k2.6").reasoning_effort(ReasoningEffort::Off),
        );
        assert_eq!(response.thinking(), "");
        assert_eq!(response.text(), "1+1=2。");
    }

    #[test]
    fn minimax_splits_the_thinking_out_and_reads_it_back() {
        let response = replay(
            "minimax_m3.json",
            CompletionsProvider::minimax("k"),
            CallOptions::new("MiniMax-M3").reasoning_effort(ReasoningEffort::High),
        );
        assert_eq!(response.thinking(), "用户问的是加法，结果是 2。");
        assert_eq!(response.text(), "1+1=2。");
    }

    #[test]
    fn grok_takes_the_level_and_reads_the_summary_back() {
        let response = replay(
            "grok_4_6.json",
            ResponsesProvider::grok("k"),
            CallOptions::new("grok-4.6").reasoning_effort(ReasoningEffort::XHigh),
        );
        assert_eq!(response.thinking(), "用户问的是加法，结果是 2。");
        assert_eq!(response.text(), "1+1=2。");
        assert_eq!(response.usage.map(|usage| usage.reasoning_tokens), Some(9));
    }
}
