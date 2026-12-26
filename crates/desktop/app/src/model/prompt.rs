use crate::i18n::{Caption, Key};
use oven_app::{
    AgentEvent, AnswerResponse, ApprovalDecision, LoopLimitDecision, ToolEvent, TurnEvent,
    UserRequestId, UserResponse,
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
                view,
                ..
            }) => Some(Self {
                id: request_id,
                text: Caption::Approval(
                    name,
                    match view.detail.filter(|s| !s.is_empty()) {
                        Some(detail) => format!("{}\n{detail}", view.summary),
                        None => view.summary,
                    },
                ),
                options: vec![
                    (Key::Reject.into(), Approval(ApprovalDecision::Rejected)),
                    (Key::Approve.into(), Approval(ApprovalDecision::Approved)),
                ],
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
