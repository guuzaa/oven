const NO_SUBAGENTS: &str = "no subagents have run in this session";
const PLAN_MODE_NOTE: &str = " In plan mode only the read-only roles may run.";
const MODEL_NOTE: &str = " New subagents inherit your model. Follow-ups keep the subagent's \
                          model. Use `list_models` to choose an override.";
const DETACH_NOTE: &str = " If the user writes to you while you wait on one, it moves to the \
                           background so you can answer, and its report reaches you when it \
                           finishes.";
const REPORT_FOLLOWS: &str = "You will be told when it finishes, with its report.";
pub(crate) const MOVED_TO_BACKGROUND: &str =
    "is still running: the user wrote to you, so it moved to the background.";

use super::*;
use crate::capabilities::report::TRUNCATION_MARK;

use crate::runtime::scheduler::Scheduler;
use oven_agent::NodeHandle;
use oven_llm::Usage;
use oven_proto::{AgentId, NodeInfo, NodeStatus, TurnId};
use serde_json::json;
use std::sync::Mutex;
use tokio::sync::oneshot;

const REPORT: &str = "found it in runtime/mod.rs";

fn role(name: &str, read_only: bool) -> RoleSpec {
    RoleSpec {
        name: name.to_string(),
        description: format!("{name} things"),
        read_only,
    }
}

fn usage(input: u32, output: u32) -> Usage {
    Usage {
        input_tokens: input,
        output_tokens: output,
        cache_read_tokens: None,
        reasoning_tokens: 0,
    }
}

fn info(name: &str, status: NodeStatus) -> NodeInfo {
    NodeInfo {
        dialog: Default::default(),
        id: AgentId::next(),
        name: name.to_string(),
        role: "explore".into(),
        label: "find it".into(),
        background: false,
        parent: AgentId::next(),
        status,
        usage: usage(1000, 40),
        tool_calls: 3,
        steps: 4,
        started_at: oven_host::now_ms(),
        finished_at: None,
    }
}

struct MockSpawner {
    seen: Mutex<Vec<SpawnRequest>>,
    outcome: NodeOutcome,
    reports: Vec<NodeReport>,
    /// Returned instead of `reports` when set, to exercise the tool's own
    /// error wording.
    reports_error: Option<String>,
    /// Set to keep the subagent running after `spawn`: its outcome is
    /// only sent when `detach` finds it already finished.
    running: Option<Running>,
}

struct Running {
    /// Whether `detach` finds it still running.
    detachable: bool,
    outcome: Mutex<Option<oneshot::Sender<NodeOutcome>>>,
    detached: Mutex<Vec<AgentId>>,
}

impl MockSpawner {
    fn new(outcome: NodeOutcome) -> Arc<Self> {
        Arc::new(Self::base(outcome))
    }

    fn base(outcome: NodeOutcome) -> Self {
        Self {
            seen: Mutex::new(Vec::new()),
            outcome,
            reports: Vec::new(),
            reports_error: None,
            running: None,
        }
    }

    fn with_reports(outcome: NodeOutcome, reports: Vec<NodeReport>) -> Arc<Self> {
        Arc::new(Self {
            reports,
            ..Self::base(outcome)
        })
    }

    fn with_reports_error(message: &str) -> Arc<Self> {
        Arc::new(Self {
            reports_error: Some(message.to_string()),
            ..Self::base(completed())
        })
    }

    fn running(detachable: bool) -> Arc<Self> {
        Arc::new(Self {
            running: Some(Running {
                detachable,
                outcome: Mutex::new(None),
                detached: Mutex::new(Vec::new()),
            }),
            ..Self::base(completed())
        })
    }

    fn detached(&self) -> usize {
        self.running
            .as_ref()
            .map_or(0, |running| running.detached.lock().unwrap().len())
    }
}

#[async_trait]
impl SubagentSpawner for MockSpawner {
    async fn spawn(&self, request: SpawnRequest) -> Result<NodeHandle, AgentError> {
        self.seen.lock().unwrap().push(request);
        let (tx, rx) = oneshot::channel();
        match &self.running {
            Some(running) => *running.outcome.lock().unwrap() = Some(tx),
            None => tx.send(self.outcome.clone()).unwrap(),
        }
        Ok(NodeHandle::new(AgentId::next(), "explore#1".into(), rx))
    }

    fn detach(&self, id: AgentId) -> bool {
        let Some(running) = &self.running else {
            return false;
        };
        if running.detachable {
            running.detached.lock().unwrap().push(id);
            return true;
        }
        if let Some(tx) = running.outcome.lock().unwrap().take() {
            let _ = tx.send(self.outcome.clone());
        }
        false
    }

    fn reports(&self, _name: Option<&str>) -> Result<Vec<NodeReport>, AgentError> {
        match &self.reports_error {
            Some(message) => Err(AgentError::from(message.clone())),
            None => Ok(self.reports.clone()),
        }
    }
}

fn tool(spawner: Arc<MockSpawner>) -> TaskTool {
    TaskTool::new(spawner, vec![role("explore", true), role("general", false)])
}

fn completed() -> NodeOutcome {
    NodeOutcome {
        status: NodeStatus::Completed,
        report: REPORT.to_string(),
        tool_calls: 6,
        steps: 3,
        usage: usage(8000, 400),
        duration_ms: 32_400,
    }
}

#[tokio::test]
async fn task_propagates_spawn_failure_and_lost_outcome() {
    use crate::capabilities::subagent::Subagents;
    use oven_agent::Agent;
    use oven_llm::Router;

    let agent = Agent::new(Router::new(), vec![]);
    let bare = Subagents::bare(agent.id(), agent.router_handle());
    let unavailable = TaskTool::new(bare, vec![role("explore", true)]);
    let args = json!({"description":"find it","prompt":"go"});
    let ctx = test_context();
    let err = unavailable.run(&args, &ctx).await.unwrap_err();
    assert!(err.message.contains("unknown role 'explore'"), "{err}");

    let spawner = MockSpawner::running(false);
    let task = tool(spawner.clone());
    let call = task.run(&args, &ctx);
    tokio::pin!(call);
    let running = spawner.running.as_ref().unwrap();
    let started = async {
        while running.outcome.lock().unwrap().is_none() {
            tokio::task::yield_now().await;
        }
    };
    tokio::select! {
        result=&mut call=>panic!("task ended before spawn: {result:?}"),
        ()=started=>{}
    }
    drop(running.outcome.lock().unwrap().take().unwrap());
    let err = call.await.unwrap_err();
    assert!(
        err.message.contains(&AgentError::cancelled().message),
        "{err}"
    );
}

#[tokio::test]
async fn foreground_returns_the_report_with_a_tally() {
    let spawner = MockSpawner::new(completed());
    let ToolOutcome { output: out, .. } = tool(spawner.clone())
        .run(
            &json!({"description": "find it", "prompt": "go"}),
            &test_context(),
        )
        .await
        .unwrap();
    assert!(out.contains("explore#1"), "{out}");
    assert!(out.contains("3 steps, 6 tool calls"), "{out}");
    assert!(out.contains("8400 tokens"), "{out}");
    assert!(out.contains("32.4s"), "{out}");
    assert!(out.ends_with(REPORT), "{out}");

    let seen = spawner.seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].role, "explore", "the first role is the default");
    assert!(!seen[0].background);
    assert_eq!(seen[0].label, "find it");
}

#[tokio::test]
async fn long_running_task_returns_a_name_while_the_turn_is_still_active() {
    let spawner = MockSpawner::running(true);
    let response = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        tool(spawner.clone()).run(
            &json!({"description":"run checks", "prompt":"verify", "long_running":true}),
            &test_context(),
        ),
    )
    .await
    .expect("the tool must not join a long-running child")
    .unwrap();
    assert!(
        response
            .output
            .contains("explore#1 started in the background")
    );
    let seen = spawner.seen.lock().unwrap();
    assert!(seen[0].background && seen[0].long_running);
}

#[tokio::test]
async fn background_returns_without_waiting() {
    let spawner = MockSpawner::new(completed());
    let ToolOutcome { output: out, .. } = tool(spawner.clone())
        .run(
            &json!({"description": "find it", "prompt": "go", "background": true}),
            &test_context(),
        )
        .await
        .unwrap();
    assert!(out.contains("explore#1 started in the background"), "{out}");
    assert!(out.contains(REPORT_FOLLOWS), "{out}");
    assert!(spawner.seen.lock().unwrap()[0].background);
}

/// A turn the user has already written to.
fn written_to() -> TurnContext {
    let inbox = Arc::new(Scheduler::default());
    inbox.push_chat("use the other file".into());
    test_context().with_inbox(inbox)
}

#[tokio::test]
async fn the_user_writing_moves_a_waited_on_subagent_to_the_background() {
    let spawner = MockSpawner::running(true);
    let ToolOutcome { output: out, .. } = tool(spawner.clone())
        .run(
            &json!({"description": "find it", "prompt": "go"}),
            &written_to(),
        )
        .await
        .unwrap();
    assert_eq!(
        out,
        format!("[explore#1 {MOVED_TO_BACKGROUND} {REPORT_FOLLOWS}]")
    );
    assert_eq!(spawner.detached(), 1);
}

#[tokio::test]
async fn a_subagent_that_finished_as_the_user_wrote_returns_its_report() {
    let spawner = MockSpawner::running(false);
    let ToolOutcome { output: out, .. } = tool(spawner.clone())
        .run(
            &json!({"description": "find it", "prompt": "go"}),
            &written_to(),
        )
        .await
        .unwrap();
    assert!(out.ends_with(REPORT), "{out}");
    assert_eq!(spawner.detached(), 0);
}

#[tokio::test]
async fn a_model_argument_overrides_the_callers_model() {
    let spawner = MockSpawner::new(completed());
    tool(spawner.clone())
        .run(
            &json!({"description": "find it", "prompt": "go", "model": "deepseek/deepseek-v4-pro"}),
            &test_context(),
        )
        .await
        .unwrap();
    assert_eq!(
        spawner.seen.lock().unwrap()[0].model.as_str(),
        "deepseek/deepseek-v4-pro"
    );
}

#[tokio::test]
async fn task_model_defaults_to_the_current_parent_only_for_bare_default_or_blank() {
    let spawner = MockSpawner::new(completed());
    let task = tool(spawner.clone());
    let cx = test_context_with_model(AgentMode::Agent, "split/driver-a");
    for (model, expected) in [
        (None, "split/driver-a"),
        (Some("   "), "split/driver-a"),
        (Some("default"), "split/driver-a"),
        (Some(" default "), "split/driver-a"),
        (Some(" vendor/default "), "vendor/default"),
        (Some("Default"), "Default"),
    ] {
        let mut args = json!({"description": "find it", "prompt": "go"});
        if let Some(model) = model {
            args["model"] = model.into();
        }
        task.run(&args, &cx).await.unwrap();
        assert_eq!(
            spawner.seen.lock().unwrap().pop().unwrap().model.as_str(),
            expected,
            "{model:?}"
        );
    }
}

#[tokio::test]
async fn invalid_subagent_commands_never_spawn() {
    let spawner = MockSpawner::new(completed());
    for args in [
        json!({"description":"x","prompt":"go","reasoning_effort":"invalid"}),
        json!({"description":"x","prompt":"go","interrupt":true}),
        json!({"description":"x","prompt":"  "}),
        json!({"name":"  ","prompt":"go"}),
        json!({"name":"explore#1","interrupt":true,"prompt":"  "}),
        json!({"name":"explore#1","interrupt":true,"model":"another"}),
        json!({"name":"explore#1","interrupt":true,"model":"default","reasoning_effort":"default"}),
    ] {
        tool(spawner.clone())
            .run(&args, &test_context())
            .await
            .unwrap_err();
    }
    assert!(spawner.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_unknown_role_lists_the_available_ones() {
    let err = tool(MockSpawner::new(completed()))
        .run(
            &json!({"description": "x", "prompt": "y", "role": "nope"}),
            &test_context(),
        )
        .await
        .unwrap_err();
    assert!(
        err.message.contains("unknown role 'nope'"),
        "{}",
        err.message
    );
    assert!(err.message.contains("explore, general"), "{}", err.message);
}

#[tokio::test]
async fn plan_mode_refuses_a_writing_role() {
    let cx = test_context_in(AgentMode::Plan);
    let err = tool(MockSpawner::new(completed()))
        .run(
            &json!({"description": "x", "prompt": "y", "role": "general"}),
            &cx,
        )
        .await
        .unwrap_err();
    assert!(
        err.message.contains("plan mode allows only explore"),
        "{}",
        err.message
    );

    tool(MockSpawner::new(completed()))
        .run(
            &json!({"description": "x", "prompt": "y", "role": "explore"}),
            &cx,
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn a_failed_subagent_reports_its_error_instead_of_a_report() {
    let outcome = NodeOutcome {
        status: NodeStatus::Failed {
            error: "provider exploded".into(),
        },
        ..completed()
    };
    let ToolOutcome { output: out, .. } = tool(MockSpawner::new(outcome))
        .run(
            &json!({"description": "find it", "prompt": "go"}),
            &test_context(),
        )
        .await
        .unwrap();
    assert!(out.contains("failed"), "{out}");
    assert!(out.contains("provider exploded"), "{out}");
    assert!(!out.contains(REPORT), "{out}");
}

#[tokio::test]
async fn a_long_report_is_clamped() {
    let outcome = NodeOutcome {
        report: "x".repeat(MAX_REPORT_BYTES * 2),
        ..completed()
    };
    let ToolOutcome { output: out, .. } = tool(MockSpawner::new(outcome))
        .run(
            &json!({"description": "find it", "prompt": "go"}),
            &test_context(),
        )
        .await
        .unwrap();
    assert!(out.ends_with(TRUNCATION_MARK), "{}", out.len());
    assert!(out.len() < MAX_REPORT_BYTES + 200, "{}", out.len());
}

#[tokio::test]
async fn missing_arguments_are_refused() {
    let err = tool(MockSpawner::new(completed()))
        .run(&json!({"description": "x"}), &test_context())
        .await
        .unwrap_err();
    assert!(err.message.contains("missing 'prompt'"), "{}", err.message);
}

#[tokio::test]
async fn task_output_lists_subagents() {
    let reports = vec![NodeReport {
        info: info(
            "explore#1",
            NodeStatus::Running {
                turn_id: TurnId::next(),
            },
        ),
        report: None,
    }];
    let ToolOutcome { output: out, .. } =
        TaskOutputTool::new(MockSpawner::with_reports(completed(), reports))
            .run(&json!({}), &test_context())
            .await
            .unwrap();
    assert!(out.contains("explore#1 · running"), "{out}");
    assert!(out.contains("4 steps, 3 tool calls"), "{out}");
}

#[tokio::test]
async fn task_output_trims_finished_reports_and_omits_blank_ones() {
    let reports = vec![
        NodeReport {
            info: info("explore#1", NodeStatus::Completed),
            report: Some("   ".into()),
        },
        NodeReport {
            info: info("explore#2", NodeStatus::Completed),
            report: Some("  result\n".into()),
        },
    ];
    let tool = TaskOutputTool::new(MockSpawner::with_reports(completed(), reports));
    let text = tool.run(&json!({}), &test_context()).await.unwrap().output;
    assert_eq!(text.lines().count(), 3);
    assert!(text.ends_with("\n  result"), "{text}");
}

#[tokio::test]
async fn task_output_says_so_when_nothing_ran() {
    let ToolOutcome { output: out, .. } = TaskOutputTool::new(MockSpawner::new(completed()))
        .run(&json!({"name": "explore#1"}), &test_context())
        .await
        .unwrap();
    assert_eq!(out, NO_SUBAGENTS);
}

#[tokio::test]
async fn task_output_names_itself_in_an_error() {
    let err = TaskOutputTool::new(MockSpawner::with_reports_error("unknown subagent 'nope'"))
        .run(&json!({"name": "nope"}), &test_context())
        .await
        .unwrap_err();
    assert_eq!(err.message, "task_output: unknown subagent 'nope'");
}

#[test]
fn description_lists_every_role() {
    let roles = serde_json::json!([{"name":"explore","description":"explore things"},{"name":"general","description":"general things"}]);
    let text = oven_js::bundled::configure("task", &roles)
        .unwrap()
        .description;
    assert!(text.contains("`explore` — explore things"), "{text}");
    assert!(text.contains("`general` — general things"), "{text}");
    assert!(text.contains(MODEL_NOTE), "{text}");
    assert!(text.contains(DETACH_NOTE), "{text}");
    assert!(text.contains(PLAN_MODE_NOTE), "{text}");
}

#[test]
fn view_names_the_role_and_label() {
    let view = TaskTool::view_input(&json!({"description": "find it", "role": "explore"}));
    assert_eq!(view.summary, "Agent explore: find it");
    assert_eq!(TaskTool::view_input(&json!({})).summary, TaskTool::NAME);
}
