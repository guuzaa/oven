//! Delegation tools: `task` starts a subagent, `task_output` reports on the
//! ones already started.
//!
//! The tools own the wire format the model sees and the prose it reads back;
//! whoever implements [`SubagentSpawner`] owns everything else.

use std::fmt::Write;
use std::sync::Arc;

use async_trait::async_trait;
use oven_llm::ModelId;
use serde_json::{Value, json};

use super::require_str;
use crate::capabilities::report::{MAX_REPORT_BYTES, clamp, with_report};
use oven_agent::{
    NodeOutcome, NodeReport, RoleSpec, SpawnRequest, SubagentSpawner, Tool, ToolCaps, ToolOutcome,
    TurnContext,
};
use oven_proto::{AgentError, AgentMode};
use oven_proto::{ToolPermission, ToolView};

const NO_SUBAGENTS: &str = "no subagents have run in this session";
const PLAN_MODE_NOTE: &str = " In plan mode only the read-only roles may run.";
const MODEL_NOTE: &str = " By default a subagent runs on your model; pass `model` to run it on \
                          another, and ask `list_models` which models exist.";
const DETACH_NOTE: &str = " If the user writes to you while you wait on one, it moves to the \
                           background so you can answer, and its report reaches you when it \
                           finishes.";
const REPORT_FOLLOWS: &str = "You will be told when it finishes, with its report.";
pub(crate) const MOVED_TO_BACKGROUND: &str =
    "is still running: the user wrote to you, so it moved to the background.";

pub struct TaskTool {
    spawner: Arc<dyn SubagentSpawner>,
    roles: Vec<RoleSpec>,
    description: String,
}

impl TaskTool {
    pub const NAME: &str = "task";

    pub fn new(spawner: Arc<dyn SubagentSpawner>, roles: Vec<RoleSpec>) -> Self {
        let description = describe(&roles);
        Self {
            spawner,
            roles,
            description,
        }
    }

    fn role(&self, name: &str) -> Result<&RoleSpec, AgentError> {
        self.roles
            .iter()
            .find(|role| role.name == name)
            .ok_or_else(|| {
                AgentError::from(format!(
                    "{}: unknown role '{}'; available: {}",
                    Self::NAME,
                    name,
                    self.role_names()
                ))
            })
    }

    fn role_names(&self) -> String {
        self.roles
            .iter()
            .map(|role| role.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn parse(&self, args: &Value, cx: &TurnContext) -> Result<SpawnRequest, AgentError> {
        let label = require_str(args, "description", Self::NAME)?.to_string();
        let prompt = require_str(args, "prompt", Self::NAME)?.to_string();
        let role = match args.get("role").and_then(Value::as_str) {
            Some(name) => self.role(name)?,
            None => self.roles.first().ok_or_else(|| {
                AgentError::from(format!("{}: no roles are available", Self::NAME))
            })?,
        };
        if cx.mode() == AgentMode::Plan && !role.read_only {
            return Err(AgentError::from(format!(
                "{}: role '{}' writes; plan mode allows only {}",
                Self::NAME,
                role.name,
                self.read_only_names()
            )));
        }
        let (model, reasoning_effort) = cx.model();
        let model = args
            .get("model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|raw| !raw.is_empty())
            .map(ModelId::from)
            .unwrap_or(model);
        Ok(SpawnRequest {
            call_id: cx.call_id,
            session_id: cx.session_id.clone(),
            role: role.name.clone(),
            label,
            prompt,
            background: args
                .get("background")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            model,
            reasoning_effort,
            cancellation: cx.cancellation.clone(),
        })
    }

    fn read_only_names(&self) -> String {
        let names: Vec<&str> = self
            .roles
            .iter()
            .filter(|role| role.read_only)
            .map(|role| role.name.as_str())
            .collect();
        match names.is_empty() {
            true => "no roles; use your own tools".to_string(),
            false => names.join(", "),
        }
    }

    pub fn view_input(input: &Value) -> ToolView {
        let label = input.get("description").and_then(Value::as_str);
        let role = input.get("role").and_then(Value::as_str);
        let summary = match (role, label) {
            (Some(role), Some(label)) => format!("Agent {role}: {label}"),
            (None, Some(label)) => format!("Agent: {label}"),
            _ => Self::NAME.to_string(),
        };
        ToolView {
            summary,
            collapse: true,
            detail: None,
        }
    }
}

#[async_trait]
impl Tool for TaskTool {
    fn name(&self) -> &str {
        Self::NAME
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn caps(&self) -> ToolCaps {
        ToolCaps {
            permission: ToolPermission::External,
            ..Default::default()
        }
    }

    fn schema(&self) -> Arc<Value> {
        Arc::new(json!({
            "type": "object",
            "properties": {
                "description": {
                    "type": "string",
                    "description": "Short label for this subagent, shown to the user. Not a prompt."
                },
                "prompt": {
                    "type": "string",
                    "description": "The task, in full: the subagent does not see this conversation, and only its final answer comes back."
                },
                "role": {
                    "type": "string",
                    "enum": self.roles.iter().map(|role| role.name.clone()).collect::<Vec<_>>(),
                    "description": "Which subagent to run. Defaults to the first listed role."
                },
                "model": {
                    "type": "string",
                    "description": "Model for the subagent, e.g. `deepseek/deepseek-v4-flash`. Defaults to your model; see `list_models` for what is available."
                },
                "background": {
                    "type": "boolean",
                    "description": "Start it and return immediately instead of waiting for the result."
                }
            },
            "required": ["description", "prompt"]
        }))
    }

    fn view(&self, input: &Value) -> ToolView {
        Self::view_input(input)
    }

    async fn run(&self, args: &Value, cx: &TurnContext) -> Result<ToolOutcome, AgentError> {
        let request = self.parse(args, cx)?;
        let background = request.background;
        let handle = self.spawner.spawn(request).await?;
        let (id, name) = (handle.id, handle.name.clone());
        if background {
            return Ok(format!("[{name} started in the background. {REPORT_FOLLOWS}]").into());
        }
        // The user writing to the turn ends the wait, not the subagent: the
        // turn answers them while the subagent works on. A chat parked
        // before the call counts too — the user is already waiting.
        let join = handle.join();
        tokio::pin!(join);
        let outcome = tokio::select! {
            biased;
            outcome = &mut join => outcome?,
            () = cx.user_waiting() => {
                if self.spawner.detach(id) {
                    return Ok(format!("[{name} {MOVED_TO_BACKGROUND} {REPORT_FOLLOWS}]").into());
                }
                join.await?
            }
        };
        Ok(render_outcome(&name, outcome).into())
    }
}

pub struct TaskOutputTool {
    spawner: Arc<dyn SubagentSpawner>,
}

impl TaskOutputTool {
    pub const NAME: &str = "task_output";

    pub fn new(spawner: Arc<dyn SubagentSpawner>) -> Self {
        Self { spawner }
    }

    pub fn view_input(input: &Value) -> ToolView {
        let summary = match input.get("name").and_then(Value::as_str) {
            Some(name) => format!("Agent status: {name}"),
            None => "Agent status".to_string(),
        };
        ToolView {
            summary,
            collapse: true,
            detail: None,
        }
    }
}

#[async_trait]
impl Tool for TaskOutputTool {
    fn name(&self) -> &str {
        Self::NAME
    }

    fn description(&self) -> &str {
        "Report on subagents started with `task`: their status, what they have spent, and the result of a finished one. Omit `name` to list every subagent in this session."
    }

    fn schema(&self) -> Arc<Value> {
        Arc::new(json!({
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "description": "Subagent to report on, e.g. `explore#1`. Omit to list all of them."
                }
            }
        }))
    }

    fn view(&self, input: &Value) -> ToolView {
        Self::view_input(input)
    }

    async fn run(&self, args: &Value, _cx: &TurnContext) -> Result<ToolOutcome, AgentError> {
        let name = args
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty());
        // The spawner describes what went wrong with the name as it was
        // asked; the tool names itself, so the model reads one sentence.
        let reports = self
            .spawner
            .reports(name)
            .map_err(|e| AgentError::from(format!("{}: {}", Self::NAME, e.message)))?;
        if reports.is_empty() {
            return Ok(NO_SUBAGENTS.into());
        }
        Ok(render_reports(&reports).into())
    }
}

fn describe(roles: &[RoleSpec]) -> String {
    let mut text = String::from(
        "Delegate a self-contained task to a subagent with its own context window. \
         The subagent cannot see this conversation, so `prompt` must stand alone, and \
         only its final answer comes back, so ask for a concise result. Subagents run \
         concurrently with you, cannot ask the user anything, and cannot spawn their \
         own subagents. Roles:",
    );
    for role in roles {
        let _ = write!(text, " `{}` — {};", role.name, role.description);
    }
    text.push_str(MODEL_NOTE);
    text.push_str(DETACH_NOTE);
    text.push_str(PLAN_MODE_NOTE);
    text
}

fn render_outcome(name: &str, outcome: NodeOutcome) -> String {
    with_report(
        format!("[{name} {}]", outcome.progress()),
        &outcome.status,
        &outcome.report,
    )
}

fn render_reports(reports: &[NodeReport]) -> String {
    let mut out = String::new();
    for report in reports {
        if !out.is_empty() {
            out.push('\n');
        }
        let _ = write!(
            out,
            "{} · {}",
            report.info.name,
            report.info.progress(oven_host::now_ms())
        );
        match &report.report {
            Some(report) if !report.trim().is_empty() => {
                let _ = write!(out, "\n  {}", clamp(report.trim(), MAX_REPORT_BYTES));
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::report::TRUNCATION_MARK;
    use crate::capabilities::tools::{test_context, test_context_in};
    use crate::runtime::pending::TurnInbox;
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
            cache_read_tokens: 0,
            reasoning_tokens: 0,
        }
    }

    fn info(name: &str, status: NodeStatus) -> NodeInfo {
        NodeInfo {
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
        let inbox = Arc::new(TurnInbox::default());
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
    async fn a_blank_model_argument_falls_back_to_the_callers_model() {
        let spawner = MockSpawner::new(completed());
        tool(spawner.clone())
            .run(
                &json!({"description": "find it", "prompt": "go", "model": "  "}),
                &test_context(),
            )
            .await
            .unwrap();
        assert_eq!(spawner.seen.lock().unwrap()[0].model.as_str(), "default");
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
        assert_eq!(err.message, format!("task_output: unknown subagent 'nope'"));
    }

    #[test]
    fn description_lists_every_role() {
        let text = describe(&[role("explore", true), role("general", false)]);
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
}
