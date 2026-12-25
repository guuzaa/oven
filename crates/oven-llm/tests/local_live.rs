use futures::StreamExt;
use oven_llm::{
    CallOptions, ProviderBuilder, ProviderKind, ProviderName, Request, StreamCollector,
};

#[tokio::test]
#[ignore = "requires a running local server and model"]
async fn local_live() {
    let name = std::env::var("OVEN_TEST_PROVIDER").unwrap();
    let model = std::env::var("OVEN_TEST_MODEL").unwrap();
    let url = std::env::var("OVEN_TEST_URL").unwrap();
    let kind = ProviderKind::local_preset(&name).unwrap();
    let provider = ProviderBuilder::new(kind)
        .provider_name(ProviderName::from(name.as_str()))
        .base_url(url)
        .build()
        .unwrap();
    let models = provider.list_models().await.unwrap();
    assert!(models.iter().any(|m| m.slug() == format!("{name}/{model}")));
    println!("{name} discovery OK");
    let request = Request::builder().prompt("Reply with hello.").build();
    let options = CallOptions::new(format!("{name}/{model}"))
        .max_tokens(32)
        .reasoning_effort(oven_llm::ReasoningEffort::Off);
    let response = provider.complete(&request, &options).await.unwrap();
    assert!(!response.text().trim().is_empty());
    assert!(response.stop_reason.is_some());
    println!("{name} complete OK {:?}", response.stop_reason);
    let mut stream = provider.stream(&request, &options).await.unwrap();
    let mut collector = StreamCollector::new();
    while let Some(event) = stream.next().await {
        collector.push(&event.unwrap());
    }
    let response = collector.finish().unwrap();
    assert!(!response.text().trim().is_empty());
    assert!(response.stop_reason.is_some());
    println!("{name} stream OK {:?}", response.stop_reason);
}
