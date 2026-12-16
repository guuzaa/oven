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
    let ToolOutcome { output: out, .. } = tool(vec![
        model("deepseek-v4-flash", 1_000_000, 384_000),
        model("model", 0, 0),
    ])
    .run(&json!({}), &test_context())
    .await
    .unwrap();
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
    let ToolOutcome { output: out, .. } = tool(Vec::new())
        .run(&json!({}), &test_context())
        .await
        .unwrap();
    assert_eq!(out, NO_MODELS);
}

#[test]
fn the_schema_takes_no_arguments() {
    let schema = tool(Vec::new()).schema();
    assert!(schema["properties"].as_object().unwrap().is_empty());
}
