//! 测试 fixture 加载：运行期读取 `testdata/` 下的日志文件。

use crate::{Response, StopReason, Usage};
use serde_json::json;
use std::path::Path;

/// 读取 `testdata/` 下的 SSE fixture（测试用）。
///
/// 运行期读取而非 `include_str!` 嵌入，fixture 变更不需要重编译。路径基于
/// `CARGO_MANIFEST_DIR` 拼出，与测试运行时的 CWD 无关。
pub(crate) fn load(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/provider/responses/testdata")
        .join(name);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("failed to read test fixture {path:?}: {err}"))
}

pub(crate) fn deepseek_sse() -> String {
    load("deepseek_responses.log")
}

#[track_caller]
pub(super) fn assert_deepseek_response(response: &Response) {
    assert_eq!(response.id, "be91d05d-ff00-4efb-b63a-a1a96d13c7a8");
    assert_eq!(response.model, "deepseek-v4-flash");
    assert_eq!(response.stop_reason, Some(StopReason::ToolUse));
    assert_eq!(response.usage, Some(Usage::counts(268, 41, Some(256), 0)));
    assert_eq!(response.content.len(), 2);
    assert_eq!(
        response.expect_text(0),
        "I'll check the weather in Hangzhou, Zhejiang for you."
    );
    let call = response.expect_tool(1);
    assert_eq!(call.id(), "call_00_C3qv97zqcLotY0gqaJxB7908");
    assert_eq!(call.name(), "get_weather");
    assert_eq!(call.input(), &json!({}));
}

pub(crate) fn grok_sse() -> String {
    load("grok_response.log")
}
