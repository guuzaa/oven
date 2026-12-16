//! Run in an empty fixture directory. No provider or network required.
use oven_agent::{CancellationToken, Selection, Tool, TurnContext};
use oven_app::{AgentMode, FileReadTool, GlobTool, GrepTool, TurnId};
use oven_llm::ModelId;
use serde_json::json;
use std::time::Instant;
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("fixture.txt"), "test line\n".repeat(100)).unwrap();
    let ctx = TurnContext::new(
        TurnId::next(),
        CancellationToken::new(),
        Selection::new(AgentMode::Agent, ModelId::new("default"), None),
    );
    let tools: [(Box<dyn Tool>, _); 3] = [
        (
            Box::new(FileReadTool::new(dir.path())),
            json!({"path":"fixture.txt"}),
        ),
        (
            Box::new(GlobTool::new(dir.path())),
            json!({"pattern":"*.txt"}),
        ),
        (
            Box::new(GrepTool::new(dir.path())),
            json!({"pattern":"test"}),
        ),
    ];
    for (tool, args) in tools {
        let mut times = Vec::new();
        for _ in 0..101 {
            let start = Instant::now();
            let result = tool.run(&args, &ctx).await.unwrap();
            times.push(start.elapsed().as_nanos());
            assert!(result.output.contains("fixture.txt"));
        }
        let cold = times[0];
        times.sort_unstable();
        println!("{} {cold} {} {}", tool.name(), times[50], times[95]);
    }
}
