use serde_json::json;

const INPUT_ID: &str = "proxy-requires-http2";

fn summary(name: &str) -> String {
    crate::present_tool(name, &json!({ "scope": "workspace", "id": INPUT_ID })).summary
}

#[test]
fn memory_calls_read_as_human_actions() {
    assert_eq!(
        summary("memory_write"),
        format!("{} workspace/{INPUT_ID}", "Memorized")
    );
    assert_eq!(
        summary("memory_read"),
        format!("{} workspace/{INPUT_ID}", "Recalled")
    );
    assert_eq!(
        summary("memory_forget"),
        format!("{} workspace/{INPUT_ID}", "Forgot")
    );
}

#[test]
fn incomplete_input_falls_back_to_the_verb() {
    let view = crate::present_tool("memory_write", &json!({ "id": INPUT_ID }));
    assert_eq!(view.summary, "Memorized");
}

#[test]
fn other_tools_are_not_memory_tools() {
    assert_eq!(crate::present_tool("bash", &json!({})).summary, "Ran");
}
