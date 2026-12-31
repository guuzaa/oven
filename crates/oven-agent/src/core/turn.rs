use std::fmt::Debug;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use oven_llm::{Message, ModelId, RouterHandle, Usage};
use tokio::sync::{oneshot, watch};
use tokio_util::sync::CancellationToken;

use crate::core::interaction::{NO_USER_TO_ANSWER, PendingRequest, RequestSink, UserRequest};
use crate::core::selection::{ModelSelection, Selection};
use oven_proto::AgentError;
use oven_proto::AgentMode;
use oven_proto::ToolCallId;
use oven_proto::ToolView;
use oven_proto::TurnId;
use oven_proto::{AnswerResponse, ApprovalDecision, LoopLimitDecision, Question, UserRequestId};
use oven_proto::{CallOutcome, DecisionSource, InputId, StepStop};

#[derive(Debug, Default)]
pub enum FinishDecision {
    #[default]
    Accept,
    Continue(String, Vec<DecisionSource>),
    Abort(DecisionSource),
}

#[derive(Default, Debug)]
pub struct StepOptions {
    pub prefer_tools: Vec<String>,
    pub instruction: String,
    pub tools: Option<Vec<String>>,
}

impl StepOptions {
    pub fn allows(&self, name: &str) -> bool {
        self.tools
            .as_ref()
            .is_none_or(|names| names.iter().any(|n| n == name))
    }
}

#[async_trait]
pub trait TurnHooks: Debug + Send + Sync {
    fn needs_read_tools(&self) -> bool {
        false
    }
    async fn before_turn(&self, ctx: &TurnContext) -> String;
    async fn context(&self, ctx: &TurnContext, index: usize) -> Result<StepOptions, String>;
    async fn before_tool(
        &self,
        ctx: &TurnContext,
        name: &str,
        args: &serde_json::Value,
    ) -> Result<(), String>;
    async fn after_step(&self, ctx: &TurnContext, index: usize, step: &Step);
    async fn finish(&self, ctx: &TurnContext, index: usize, step: &Step) -> FinishDecision;
}

pub const DEFAULT_MAX_ITERS: usize = 200;

/// Something that reached a running turn while it worked: a chat the user
/// typed, or something that happened on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingInput {
    /// A chat sent to the running turn.
    User { id: InputId, text: String },
    /// Something the turn should know about, e.g. a subagent finishing. A
    /// subagent that outlives the turn it was spawned by still reports: a
    /// late notice is worth more to the next turn than a dropped one.
    Notice { text: String },
    /// A session watch observed a single file event or reached its deadline.
    Watch { text: String },
}

/// A turn can take explicit steering during model generation. Other pending
/// inputs are collected after tool results have been committed.
#[async_trait]
pub trait PendingInbox: Debug + Send + Sync {
    fn take(&self) -> Vec<PendingInput>;

    /// Wait for and atomically claim only chats marked for immediate delivery.
    async fn take_steering(&self) -> Vec<PendingInput> {
        std::future::pending().await
    }

    /// Watch events may wait for the next interactive request in a session
    /// where unattended turns are disabled. Leave mid-turn chats untouched.
    fn take_watch_notices(&self) -> Vec<String> {
        Vec::new()
    }

    /// Resolves once a chat the user typed is waiting here, so a tool that
    /// can step aside lets the turn answer it. An inbox nobody types into
    /// never resolves.
    async fn user_waiting(&self) {
        std::future::pending().await
    }
}

/// How much one run may spend before it stops on its own.
///
/// This belongs to the run rather than to `Agent`: the conversation driver
/// outlives any single run, while a subagent or a graph node is entitled to
/// its own budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunPolicy {
    pub max_iters: usize,
}

impl Default for RunPolicy {
    fn default() -> Self {
        Self {
            max_iters: DEFAULT_MAX_ITERS,
        }
    }
}

impl RunPolicy {
    pub fn with_max_iters(mut self, max_iters: usize) -> Self {
        self.max_iters = max_iters;
        self
    }
}

#[derive(Clone, Default)]
pub(crate) struct ReadTools(pub Vec<Arc<dyn crate::Tool>>);

impl Debug for ReadTools {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list()
            .entries(self.0.iter().map(|t| t.name()))
            .finish()
    }
}

#[derive(Clone, Default)]
pub(crate) struct TurnImages {
    pub(crate) router: Option<RouterHandle>,
    pub(crate) pending: Arc<std::sync::Mutex<Option<(ModelId, String)>>>,
}

impl Debug for TurnImages {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TurnImages").finish_non_exhaustive()
    }
}

#[derive(Clone)]
struct PtcAuthorization(Arc<dyn Fn() -> bool + Send + Sync>);

impl Debug for PtcAuthorization {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PtcAuthorization")
    }
}

/// Tools receive read-only updates to permissions and the model to inherit
/// when starting a subagent, even while the turn holds `&mut Agent`.
#[derive(Debug, Clone)]
pub struct TurnContext {
    /// Set on the private context passed to each running tool.
    pub call_id: Option<ToolCallId>,
    /// Shared only by clones of a single running call. A QuickJS error with
    /// the same text as a refusal cannot manufacture a rejected event.
    pub(crate) rejection: Option<Arc<OnceLock<String>>>,
    pub session_id: Option<String>,
    /// Present only when this session can store display-only tool images.
    pub session_file: Option<Arc<Path>>,
    /// Only the first model request of the turn may fill this slot.
    pub conversation_title: Option<Arc<OnceLock<String>>>,
    pub turn_id: TurnId,
    pub hooks: Option<Arc<dyn TurnHooks>>,
    pub instructions: Option<Arc<str>>,
    pub prefer_tools: Arc<[String]>,
    pub(crate) host_scope: Option<Arc<Vec<String>>>,
    pub(crate) reads: Option<Arc<ReadTools>>,
    pub(crate) continuation: Option<Arc<str>>,
    pub cancellation: CancellationToken,
    pub(crate) images: TurnImages,
    ptc_authorized: Option<PtcAuthorization>,
    selection: Selection,
    principal: oven_proto::Principal,
    updates: Option<watch::Receiver<Selection>>,
    policy: RunPolicy,
    /// Absent when nobody can answer: a subagent, or a headless run.
    requests: Option<Arc<dyn RequestSink>>,
    /// Absent for a subagent, and for a run nobody is typing into.
    inbox: Option<Arc<dyn PendingInbox>>,
}

impl TurnContext {
    pub fn new(turn_id: TurnId, cancellation: CancellationToken, selection: Selection) -> Self {
        Self {
            turn_id,
            hooks: None,
            instructions: Default::default(),
            prefer_tools: Default::default(),
            reads: None,
            host_scope: None,
            continuation: None,
            call_id: None,
            rejection: None,
            session_id: None,
            session_file: None,
            conversation_title: None,
            cancellation,
            images: TurnImages::default(),
            ptc_authorized: None,
            selection,
            principal: oven_proto::Principal::Agent,
            updates: None,
            policy: RunPolicy::default(),
            requests: None,
            inbox: None,
        }
    }

    /// Read the latest published selection at request and tool boundaries.
    pub fn with_selection_updates(mut self, updates: watch::Receiver<Selection>) -> Self {
        self.updates = Some(updates);
        self
    }

    pub(crate) fn refresh(&mut self) -> Result<(), AgentError> {
        if self.cancellation.is_cancelled() {
            return Err(AgentError::cancelled());
        }
        if self
            .ptc_authorized
            .as_ref()
            .is_some_and(|check| !(check.0)())
        {
            return Err("PTC authorization is no longer available".into());
        }
        if let Some(updates) = &self.updates {
            updates.has_changed().map_err(|_| AgentError::cancelled())?;
            self.selection.clone_from(&updates.borrow());
        }
        self.selection
            .restrict_review(self.has_user() && self.principal == oven_proto::Principal::Agent);
        if !self.selection.project().current() {
            return Err("Project access changed. Reopen the project before continuing.".into());
        }
        Ok(())
    }

    /// Propagate the parent's live isolation check to nested host calls.
    pub fn for_ptc(&self, authorized: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        Self {
            ptc_authorized: Some(PtcAuthorization(Arc::new(authorized))),
            ..self.clone()
        }
    }

    /// Recheck immediately before dispatch, including after an approval wait.
    pub fn check_operation(
        &mut self,
        name: &str,
        permission: oven_proto::ToolPermission,
    ) -> Result<oven_proto::ToolAccess, String> {
        self.refresh().map_err(|e| e.message)?;
        let access = self.tool_access(permission);
        if !self.allows(name) || access == oven_proto::ToolAccess::Hidden {
            return Err(format!("mode no longer permits {name}"));
        }
        Ok(access)
    }

    pub(crate) fn selection_snapshot(&self) -> Selection {
        self.selection.clone()
    }

    pub(crate) fn for_step(&self, selection: Selection) -> Self {
        Self {
            selection,
            reads: None,
            host_scope: None,
            ..self.clone()
        }
    }

    // Parent cancellation reaches every call. A tool can only cancel its own work.
    pub(crate) fn for_tool(&self, call_id: ToolCallId) -> Self {
        Self {
            call_id: Some(call_id),
            cancellation: self.cancellation.child_token(),
            ..self.clone()
        }
    }

    pub fn with_policy(mut self, policy: RunPolicy) -> Self {
        self.policy = policy;
        self
    }

    pub fn policy(&self) -> RunPolicy {
        self.policy
    }

    pub fn with_principal(mut self, principal: oven_proto::Principal) -> Self {
        self.principal = principal;
        self
    }

    pub fn principal(&self) -> oven_proto::Principal {
        self.principal
    }

    pub fn with_requests(mut self, requests: Arc<dyn RequestSink>) -> Self {
        self.requests = Some(requests);
        self
    }

    pub fn with_inbox(mut self, inbox: Arc<dyn PendingInbox>) -> Self {
        self.inbox = Some(inbox);
        self
    }

    /// What reached this turn while it ran. Empty when nobody is typing and
    /// nothing happened, or everything has been taken since the last step.
    pub fn take_pending(&self) -> Vec<PendingInput> {
        self.inbox
            .as_ref()
            .map(|inbox| inbox.take())
            .unwrap_or_default()
    }

    pub(crate) async fn take_steering(&self) -> Vec<PendingInput> {
        match &self.inbox {
            Some(inbox) => inbox.take_steering().await,
            None => std::future::pending().await,
        }
    }

    pub(crate) fn take_watch_notices(&self) -> Vec<String> {
        self.inbox
            .as_ref()
            .map(|inbox| inbox.take_watch_notices())
            .unwrap_or_default()
    }

    /// Resolves once the user has written to this turn. A turn without an
    /// inbox, such as a subagent's, never hears from the user.
    pub async fn user_waiting(&self) {
        match &self.inbox {
            Some(inbox) => inbox.user_waiting().await,
            None => std::future::pending().await,
        }
    }

    /// Whether anyone can answer what this turn asks of the user.
    pub fn has_user(&self) -> bool {
        self.requests.is_some()
    }

    /// Puts a request to the user, or `None` when nobody took it.
    fn put<T>(
        &self,
        requests: &Arc<dyn RequestSink>,
        build: impl FnOnce(oneshot::Sender<T>) -> UserRequest,
    ) -> Option<oneshot::Receiver<T>> {
        let (responder, reply) = oneshot::channel();
        let request = PendingRequest {
            request_id: UserRequestId::next(),
            request: build(responder),
        };
        requests.submit(self.turn_id, request).then_some(reply)
    }

    pub(crate) const DECLINED: &str =
        "tool execution was not performed: the user declined permission";

    /// Ask about one concrete operation inside an already running tool.
    pub fn permissions(&self) -> oven_proto::PermissionSettings {
        self.selection.permissions()
    }

    pub async fn approve_operation(
        &self,
        name: &str,
        view: ToolView,
        principal: oven_proto::Principal,
        scope: oven_proto::ApprovalScope,
    ) -> Result<(), AgentError> {
        let id = self.call_id.ok_or("approval requires a running call")?;
        match self
            .approve_scoped(id, name.to_owned(), view, principal, scope)
            .await
        {
            Some(
                ApprovalDecision::Approved
                | ApprovalDecision::ConfirmHostOnce
                | ApprovalDecision::AllowSessionOrigin,
            ) => Ok(()),
            Some(ApprovalDecision::Rejected | ApprovalDecision::ReviewHost) => {
                if let Some(reason) = &self.rejection {
                    let _ = reason.set(Self::DECLINED.into());
                }
                Err(Self::DECLINED.into())
            }
            None => Err(AgentError::cancelled()),
        }
    }

    /// Puts a tool call to the user. A turn nobody can answer for refuses the
    /// call rather than hanging on a reply that will never come.
    pub async fn approve(
        &self,
        call_id: ToolCallId,
        name: String,
        view: ToolView,
    ) -> Option<ApprovalDecision> {
        self.approve_scoped(
            call_id,
            name,
            view,
            self.principal(),
            oven_proto::ApprovalScope::Once,
        )
        .await
    }

    async fn approve_scoped(
        &self,
        call_id: ToolCallId,
        name: String,
        view: ToolView,
        principal: oven_proto::Principal,
        scope: oven_proto::ApprovalScope,
    ) -> Option<ApprovalDecision> {
        if self.permissions().approval == oven_proto::ApprovalMode::Never {
            return Some(ApprovalDecision::Rejected);
        }
        let Some(requests) = &self.requests else {
            return Some(ApprovalDecision::Rejected);
        };
        let operation_id = UserRequestId::next();
        let start = std::time::Instant::now();
        let reply = self.put(requests, |responder| UserRequest::ApproveTool {
            spec: Box::new(oven_proto::ApprovalSpec {
                operation_id,
                principal,
                scope: scope.clone(),
                policy_epoch: self.selection.epoch(),
                controller_epoch: 0,
            }),
            call_id,
            name,
            view,
            responder,
        })?;
        let decision = self.wait(reply).await;
        tracing::debug!(turn_id=?self.turn_id, ?call_id, ?operation_id, ?principal, ?decision,
            wait_ms=start.elapsed().as_millis(),"approval finished");
        let decision = decision?;
        let mut current = self.clone();
        current.refresh().ok()?;
        if current.selection.epoch() != self.selection.epoch()
            || !scope.choices().contains(&decision)
        {
            return Some(ApprovalDecision::Rejected);
        }
        Some(decision)
    }

    /// Puts `question` to the user and waits for the reply, giving up as
    /// cancelled when the turn is cancelled or the frontend goes away.
    pub async fn ask(&self, question: Question) -> Result<AnswerResponse, AgentError> {
        let Some(requests) = &self.requests else {
            return Err(AgentError::from(NO_USER_TO_ANSWER));
        };
        let reply = self
            .put(requests, |responder| UserRequest::Question {
                question,
                responder,
            })
            .ok_or_else(|| AgentError::from(NO_USER_TO_ANSWER))?;
        self.wait(reply).await.ok_or_else(AgentError::cancelled)
    }

    /// Asks whether a turn that hit its step budget may keep going. Without
    /// anyone to ask, the budget stands.
    pub async fn request_loop_continue(&self, max_iters: usize) -> Option<LoopLimitDecision> {
        let Some(requests) = &self.requests else {
            return Some(LoopLimitDecision::Exit);
        };
        let reply = self.put(requests, |responder| UserRequest::LoopLimit {
            max_iters,
            responder,
        })?;
        self.wait(reply).await
    }

    /// Waits for one reply, giving up as `None` when the turn is cancelled or
    /// the frontend goes away before answering.
    async fn wait<T>(&self, reply: oneshot::Receiver<T>) -> Option<T> {
        tokio::select! {
            biased;
            () = self.cancellation.cancelled() => None,
            response = reply => response.ok(),
        }
    }

    pub(crate) fn allows(&self, name: &str) -> bool {
        self.selection.allows(name)
    }

    pub fn planning(&self) -> bool {
        self.selection.planning()
    }
    pub fn ask_restricted(&self) -> bool {
        self.selection.ask()
    }
    pub(crate) fn tool_access(
        &self,
        permission: oven_proto::ToolPermission,
    ) -> oven_proto::ToolAccess {
        self.selection.tool_access(permission)
    }

    pub fn ptc_epoch(&self) -> u64 {
        self.selection.epoch()
    }

    pub fn ptc_allows(&self, name: &str) -> bool {
        if name == "bash"
            && self.permissions().profile == oven_proto::PermissionProfile::Limited
            && (!self.has_user()
                || self.principal != oven_proto::Principal::Agent
                || self.planning())
        {
            return false;
        }
        if name == "bash"
            && (!self
                .permissions()
                .commands_available(crate::sandbox_status(), self.ask_restricted())
                || self.ask_restricted()
                    && (!self.has_user()
                        || self.permissions().approval == oven_proto::ApprovalMode::Never))
        {
            return false;
        }
        self.mode() == AgentMode::Ptc
            && (!self.ask_restricted()
                || !matches!(name, "file_write" | "file_edit" | oven_proto::APPLY_EDITS))
            && !(self.permissions().profile == oven_proto::PermissionProfile::ReadOnly
                && matches!(
                    name,
                    "file_write" | "file_edit" | "bash" | oven_proto::APPLY_EDITS
                ))
            && self.selection.permits(name)
            && self
                .host_scope
                .as_ref()
                .is_none_or(|scope| scope.iter().any(|n| n == name))
    }

    pub async fn ptc_cancelled(&self) {
        let mut changes = self.updates.clone();
        let changed = async {
            let Some(rx) = changes.as_mut() else {
                return std::future::pending().await;
            };
            let _ = rx.wait_for(|s| s.epoch() != self.selection.epoch()).await;
        };
        tokio::select! { _=changed=>{}, _=self.cancellation.cancelled()=>{} }
    }

    pub async fn authorize_ptc(&self, name: &str, args: &serde_json::Value) -> Result<(), String> {
        let mut ctx = self.for_tool(ToolCallId::next());
        let check = |ctx: &mut Self| {
            ctx.refresh().map_err(|e| e.message)?;
            if ctx.selection.epoch() != self.selection.epoch() || !ctx.ptc_allows(name) {
                return Err(format!("PTC operation unavailable: {name}"));
            }
            Ok(())
        };
        check(&mut ctx)?;
        if let Some(hooks) = &ctx.hooks {
            hooks.before_tool(&ctx, name, args).await?;
            check(&mut ctx)?;
        }
        Ok(())
    }

    pub fn mode(&self) -> AgentMode {
        self.selection.mode()
    }

    pub fn supports_vision(&self) -> bool {
        let model = self.selection.model().0;
        if self
            .updates
            .as_ref()
            .is_some_and(|updates| updates.borrow().model().0 != model)
        {
            return false;
        }
        self.images.router.as_ref().is_some_and(|router| {
            router
                .load()
                .resolve_model(&model)
                .is_some_and(|info| info.capabilities.supports_vision)
        })
    }

    pub fn has_pending_image(&self) -> bool {
        self.images.pending.lock().unwrap().is_some()
    }

    /// Preserve the first image until the next model request consumes it.
    pub fn attach_png(&self, data: String) -> Result<(), AgentError> {
        if !self.supports_vision() {
            return Err(
                "Screenshot not sent. The selected model or its vision support changed.".into(),
            );
        }
        let mut image = self.images.pending.lock().unwrap();
        if image.is_some() {
            return Err("An image is already attached to the next request".into());
        }
        *image = Some((self.selection.model().0, data));
        Ok(())
    }

    pub fn model(&self) -> ModelSelection {
        self.selection.model()
    }
}

#[derive(Debug, Clone)]
pub struct TurnOutput {
    pub response: Message,
    pub usage: Usage,
}

/// What one provider round trip did: the assistant reply, the tool calls it
/// asked for, and what the provider charged for it.
///
/// This is what a loop strategy reads between steps. Tool output is not
/// repeated here — it is the tool-result message the step appended to the
/// history — so a step carrying a huge tool result stays cheap.
#[derive(Debug, Clone)]
pub struct Step {
    pub text: String,
    pub calls: Vec<StepCall>,
    /// A user intervened before a complete answer or tool call was available.
    pub steered: bool,
    pub usage: Option<Usage>,
    /// How long the provider took to answer this step.
    pub provider_ms: u64,
}

impl Step {
    /// A complete answer without tool calls ends the loop.
    pub fn is_final(&self) -> bool {
        self.calls.is_empty() && !self.steered
    }

    pub fn stop(&self) -> StepStop {
        if self.steered {
            StepStop::ContinuationRequested
        } else if self.is_final() {
            StepStop::FinalAnswer
        } else {
            StepStop::ToolUse
        }
    }
}

/// One tool call a step dispatched, as the loop sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepCall {
    pub call_id: ToolCallId,
    pub name: String,
    pub outcome: CallOutcome,
}

impl TurnOutput {
    pub fn text(&self) -> String {
        self.response
            .content
            .iter()
            .filter_map(|b| match b {
                oven_llm::ContentBlock::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }
}

#[cfg(test)]
mod ptc_tests {
    use super::{AgentMode, Arc, CancellationToken, Selection, TurnContext, TurnId, watch};
    use oven_llm::ModelId;
    use serde_json::json;
    use std::time::Duration;

    #[test]
    fn limited_ptc_requires_a_live_reviewer_and_preserves_the_project_ceiling() {
        use oven_proto::{PermissionProfile, PermissionSettings, Principal};
        let mut selection = Selection::new(AgentMode::Ptc, ModelId::new("mock"), None);
        selection.set_permissions(PermissionSettings {
            profile: PermissionProfile::Limited,
            ..Default::default()
        });
        let mut child = selection.clone();
        child.restrict_child(&selection, false);
        assert_eq!(child.permissions().profile, PermissionProfile::FilesOnly);
        let ctx = TurnContext::new(TurnId::next(), CancellationToken::new(), selection);
        assert!(!ctx.ptc_allows("bash"));
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let live = ctx.with_requests(Arc::new(tx));
        assert!(live.ptc_allows("bash"));
        for role in [Principal::Automation, Principal::Subagent] {
            let mut ctx = live.clone().with_principal(role);
            ctx.refresh().unwrap();
            assert!(!ctx.ptc_allows("bash"));
            assert!(ctx.ptc_allows("file_edit"));
        }
        for ask in [false, true] {
            let mut ctx = live.clone();
            ctx.selection.set_ask(ask);
            ctx.selection.set_planning(!ask).unwrap();
            ctx.refresh().unwrap();
            assert!(!ctx.ptc_allows("bash"));
        }
    }

    #[test]
    fn ask_exposes_ptc_commands_only_when_the_user_can_approve() {
        use oven_proto::{ApprovalMode, PermissionProfile, PermissionSettings};
        for profile in [
            PermissionProfile::Workspace,
            PermissionProfile::Native,
            PermissionProfile::ReadOnly,
            PermissionProfile::FilesOnly,
        ] {
            for approval in [ApprovalMode::OnRequest, ApprovalMode::Never] {
                let mut selection = Selection::new(AgentMode::Ptc, ModelId::new("mock"), None);
                selection.set_ask(true);
                selection.set_permissions(PermissionSettings {
                    profile,
                    approval,
                    ..Default::default()
                });
                let cx = TurnContext::new(TurnId::next(), CancellationToken::new(), selection);
                assert!(!cx.ptc_allows("bash"));
                let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
                let live = cx.with_requests(Arc::new(tx));
                assert_eq!(
                    live.ptc_allows("bash"),
                    (profile == PermissionProfile::Native
                        || (profile == PermissionProfile::Workspace
                            && !crate::sandbox_status().unavailable()))
                        && approval == ApprovalMode::OnRequest
                );
                assert!(!live.ptc_allows("file_write"));
                assert!(!live.ptc_allows("file_edit"));
            }
        }
    }

    #[tokio::test]
    async fn program_reads_keep_the_step_scope_and_expire_on_a_round_trip() {
        let selection = Selection::new(AgentMode::Ptc, ModelId::new("mock"), None);
        let (tx, rx) = watch::channel(selection.clone());
        let mut ctx = TurnContext::new(TurnId::next(), CancellationToken::new(), selection)
            .with_selection_updates(rx);
        ctx.host_scope = Some(Arc::new(vec!["grep".into(), "run_code".into()]));
        assert!(!ctx.allows("grep"));
        assert!(
            ctx.authorize_ptc("grep", &json!({"pattern":"ok"}))
                .await
                .is_ok()
        );
        assert!(
            ctx.authorize_ptc("file_read", &json!({"path":"x"}))
                .await
                .is_err()
        );
        tx.send_modify(|s| s.set_mode(AgentMode::Agent));
        tx.send_modify(|s| s.set_mode(AgentMode::Ptc));
        tokio::time::timeout(Duration::from_secs(1), ctx.ptc_cancelled())
            .await
            .unwrap();
        assert!(
            ctx.authorize_ptc("grep", &json!({"pattern":"ok"}))
                .await
                .is_err()
        );
    }
}

#[cfg(test)]
mod permission_runner {
    use super::*;
    use oven_proto::{
        ApprovalScope, ExecutionOutcome, PermissionDecision, PermissionSettings, Principal,
        ResolvedAction, UserResponse,
    };

    /// A counted side effect at the same final gate as a host operation.
    #[derive(Default)]
    struct FakeRunner(usize);
    fn failure(error: AgentError) -> ExecutionOutcome<()> {
        if error.is_cancelled() {
            ExecutionOutcome::Cancelled
        } else {
            ExecutionOutcome::Denied("declined")
        }
    }
    impl FakeRunner {
        async fn run(&mut self, mut cx: TurnContext) -> ExecutionOutcome<()> {
            if cx
                .check_operation("bash", oven_proto::ToolPermission::Execute)
                .is_err()
            {
                return ExecutionOutcome::Denied("unavailable");
            }
            let principal = Principal::Agent;
            let epoch = cx.ptc_epoch();
            match cx.permissions().decide(
                principal,
                ResolvedAction::Process,
                cx.ask_restricted(),
                cx.has_user(),
            ) {
                PermissionDecision::Deny(reason) => return ExecutionOutcome::Denied(reason),
                PermissionDecision::Ask(scope) => {
                    assert_eq!(scope, ApprovalScope::HostOnce);
                    if let Err(e) = cx
                        .approve_operation("bash", ToolView::named("test"), principal, scope)
                        .await
                    {
                        return failure(e);
                    }
                }
                PermissionDecision::Allow => {}
            }
            if cx.refresh().is_err() || cx.ptc_epoch() != epoch {
                return ExecutionOutcome::Cancelled;
            }
            self.0 += 1;
            ExecutionOutcome::Completed(())
        }
    }

    #[tokio::test]
    async fn fake_runner_never_starts_after_cancel_or_policy_change() {
        use std::sync::atomic::{AtomicBool, Ordering};
        static AUTHORIZED: AtomicBool = AtomicBool::new(true);
        for change in ["cancel", "policy", "ptc", "allow"] {
            let token = CancellationToken::new();
            let mode = if change == "ptc" {
                AgentMode::Ptc
            } else {
                AgentMode::Agent
            };
            let mut sel = Selection::new(mode, oven_llm::ModelId::new("test"), None);
            sel.set_permissions(PermissionSettings {
                profile: oven_proto::PermissionProfile::Workspace,
                allow_host_exception: true,
                ..Default::default()
            });
            let (updates, rx) = watch::channel(sel);
            let (tx, mut requests) = tokio::sync::mpsc::unbounded_channel();
            let cx = TurnContext::new(TurnId::next(), token.clone(), updates.borrow().clone())
                .with_selection_updates(rx)
                .with_requests(Arc::new(tx))
                .for_tool(ToolCallId::next());
            let cx = if change == "ptc" {
                cx.for_ptc(|| AUTHORIZED.load(Ordering::Relaxed))
            } else {
                cx
            };
            let mut runner = FakeRunner::default();
            let (outcome, ()) = tokio::join!(runner.run(cx), async {
                let (_, pending) = requests.recv().await.unwrap();
                assert!(
                    pending
                        .respond(UserResponse::Approval(ApprovalDecision::ConfirmHostOnce))
                        .is_ok()
                );
                match change {
                    "cancel" => token.cancel(),
                    "policy" => updates.send_modify(|s| s.set_ask(true)),
                    "ptc" => AUTHORIZED.store(false, Ordering::Relaxed),
                    _ => {}
                }
            });
            assert_eq!(runner.0, usize::from(change == "allow"));
            assert_eq!(
                matches!(outcome, ExecutionOutcome::Completed(())),
                change == "allow"
            );
        }
    }
}
