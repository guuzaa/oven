use oven_llm::{ContentBlock, Message};
use oven_proto::PTC_TOOL;
use serde_json::Value;

/// Project a provider-only copy. History and undo still need the published paths and edits.
pub(super) fn compact(assistant: &Message, message: &Message) -> Option<Message> {
    let [
        ContentBlock::ToolResult {
            tool_use_id,
            content,
            is_error: false,
            ..
        },
    ] = message.content.as_slice()
    else {
        return None;
    };
    let [ContentBlock::Text { text }] = content.as_slice() else {
        return None;
    };
    if !assistant.content.iter().any(|block|
        matches!(block, ContentBlock::ToolUse(call) if call.name() == PTC_TOOL && call.id() == tool_use_id))
        || !text.contains("\"changes\"") {
        return None;
    }
    let mut data: Value = serde_json::from_str(text).ok()?;
    let apply = data["execution"]["apply"].as_object()?;
    let repeated = data["result"].as_object().is_some_and(|result| {
        result.contains_key("verified")
            && result.contains_key("failed")
            && result.iter().all(|(k, v)| apply.get(k) == Some(v))
    });
    let object = data.as_object_mut()?;
    object.remove("changes")?;
    if repeated {
        object.remove("result");
    }
    Some(Message::tool_result(tool_use_id, data.to_string(), false))
}

#[cfg(test)]
mod tests {
    use super::compact;
    use oven_llm::{ContentBlock, Message};
    use serde_json::{Value, json};

    #[test]
    fn preserve_history_failures_and_test_results() {
        let assistant =
            Message::assistant(vec![ContentBlock::tool_use("a", "run_code", json!({}))]);
        let failed = json!([{"path":"b","written":false}]);
        let raw = json!({
            "changes":[{"paths":["a"],"old_string":"before","new_string":"after"}],
            "result":{"test":{"exitCode":7}},
            "execution":{"apply":{"verified":1,"failed":failed},"program_error":"later"}
        })
        .to_string();
        let history = Message::tool_result("a", &raw, false);
        let copy = compact(&assistant, &history).unwrap();
        let [ContentBlock::ToolResult { content, .. }] = copy.content.as_slice() else {
            panic!()
        };
        let [ContentBlock::Text { text }] = content.as_slice() else {
            panic!()
        };
        let data: Value = serde_json::from_str(text).unwrap();
        assert!(data.get("changes").is_none());
        assert_eq!(data["execution"]["apply"]["failed"], failed);
        assert_eq!(data["execution"]["program_error"], "later");
        assert_eq!(data["result"]["test"]["exitCode"], 7);
        assert!(serde_json::to_string(&history).unwrap().contains("before"));
        assert!(compact(&assistant, &Message::tool_result("other", &raw, false)).is_none());
        assert!(compact(&assistant, &Message::tool_result("a", &raw, true)).is_none());
        let other = Message::assistant(vec![ContentBlock::tool_use("a", "other_tool", json!({}))]);
        assert!(compact(&other, &history).is_none());
    }
}
