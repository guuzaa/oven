use crate::i18n::{Caption, Key};
use oven_app::{
    AgentEvent, AnswerResponse, ApprovalDecision, ApprovalScope, ApprovalSpec, LoopLimitDecision,
    ToolEvent, ToolView, TurnEvent, UserRequestId, UserResponse,
};
#[derive(Clone)]
pub struct Prompt {
    pub id: UserRequestId,
    pub text: Caption,
    pub options: Vec<(Caption, UserResponse)>,
    pub free: bool,
}
impl Prompt {
    pub fn from_event(event: AgentEvent) -> Option<Self> {
        use UserResponse::*;
        match event {
            AgentEvent::Tool(ToolEvent::ApprovalRequested {
                request_id,
                name,
                spec,
                view,
                ..
            }) => Some(Self {
                id: request_id,
                text: approval_text(name, spec.as_ref(), view),
                options: spec
                    .as_ref()
                    .map_or(&oven_app::ApprovalScope::Once, |s| &s.scope)
                    .choices()
                    .iter()
                    .map(|&choice| {
                        let label = match choice {
                            ApprovalDecision::Rejected => Key::Reject.into(),
                            ApprovalDecision::Approved => Key::Approve.into(),
                            ApprovalDecision::ReviewHost => Key::PermissionReviewHost.into(),
                            ApprovalDecision::ConfirmHostOnce => Key::PermissionRunHost.into(),
                            ApprovalDecision::AllowSessionOrigin => {
                                Caption::Original("Allow GET for this origin this session".into())
                            }
                        };
                        (label, Approval(choice))
                    })
                    .collect(),
                free: false,
            }),
            AgentEvent::Tool(ToolEvent::QuestionAsked {
                request_id,
                question,
            }) => {
                let mut options: Vec<_> = question
                    .options
                    .into_iter()
                    .map(|o| {
                        let label = match o.description {
                            Some(d) => format!("{} · {d}", o.label),
                            None => o.label.clone(),
                        };
                        (
                            Caption::Original(label),
                            Answer(AnswerResponse::Answered { answer: o.label }),
                        )
                    })
                    .collect();
                options.push((Key::Skip.into(), Answer(AnswerResponse::Declined)));
                Some(Self {
                    id: request_id,
                    text: question.question.into(),
                    options,
                    free: true,
                })
            }
            AgentEvent::Turn(TurnEvent::LoopLimitReached {
                request_id,
                max_iters,
            }) => Some(Self {
                id: request_id,
                text: Caption::Limit(max_iters),
                options: vec![
                    (Key::End.into(), LoopLimit(LoopLimitDecision::Exit)),
                    (Key::Continue.into(), LoopLimit(LoopLimitDecision::Continue)),
                ],
                free: false,
            }),
            _ => None,
        }
    }
}

fn approval_text(name: String, spec: Option<&ApprovalSpec>, view: ToolView) -> Caption {
    let body = match view.detail.filter(|s| !s.is_empty()) {
        Some(detail) => format!("{}\n{detail}", view.summary),
        None => view.summary,
    };
    let Some(spec) = spec else {
        return Caption::Approval(name, body);
    };
    let principal = spec.principal;
    match spec.scope {
        ApprovalScope::HostReview => Caption::HostApproval(
            Key::PermissionReviewWarning,
            format!("{principal:?} · {name}"),
        ),
        ApprovalScope::HostOnce => Caption::HostApproval(
            Key::PermissionRunWarning,
            format!("{principal:?} · {name}\n{body}"),
        ),
        _ => Caption::Approval(
            name,
            format!("{principal:?} · {}\n{body}", spec.scope.warning()),
        ),
    }
}
