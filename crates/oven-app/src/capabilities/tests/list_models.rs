const NO_MODELS: &str = "no models are available; configure a provider with /setup";

use super::*;

use oven_llm::{EffortSupport, ModelCapabilities, ProviderName};

struct Catalog(Vec<ModelInfo>);

impl ModelCatalog for Catalog {
    fn models(&self) -> Vec<ModelInfo> {
        self.0.clone()
    }
}

fn model(id: &str, context_window: u32, max_output_tokens: u32) -> ModelInfo {
    ModelInfo {
        id: id.to_string(),
        provider: ProviderName::DeepSeek,
        context_window,
        max_output_tokens,
        capabilities: ModelCapabilities::default(),
        effort_support: EffortSupport::default(),
        pricing: None,
        protocols: Vec::new(),
    }
}

fn tool(models: Vec<ModelInfo>) -> ListModelsTool {
    ListModelsTool::new(Arc::new(Catalog(models)))
}

#[tokio::test]
async fn lists_each_model_with_its_limits() {
    let out = tool(vec![
        model("deepseek-v4-flash", 1_000_000, 384_000),
        model("model", 0, 0),
    ])
    .output(&json!({}))
    .await;
    assert!(
        out.contains("deepseek/deepseek-v4-flash — context 1000000, max output 384000"),
        "{out}"
    );
    assert!(
        out.contains("deepseek/model — context unknown, max output unknown"),
        "{out}"
    );
}

#[tokio::test]
async fn says_so_when_nothing_is_available() {
    let out = tool(Vec::new()).output(&json!({})).await;
    assert_eq!(out, NO_MODELS);
}

#[test]
fn only_the_optional_activity_title_is_declared() {
    let schema = tool(Vec::new()).schema();
    assert_eq!(schema["properties"].as_object().unwrap().len(), 1);
    assert_eq!(schema["properties"]["activity_title"]["type"], "string");
    assert!(schema.get("required").is_none());
}
