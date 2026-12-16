use super::*;
use crate::model::timeline::{self, Run};

#[derive(Default)]
pub(super) struct TracePanel {
    pub loading: bool,
    pub error: Option<String>,
    pub runs: Vec<Run>,
    pub selected: usize,
    pub by_model: bool,
}

impl TracePanel {
    pub(super) fn from_runs(runs: Vec<Run>) -> Self {
        Self {
            selected: runs.len().saturating_sub(1),
            runs,
            ..Default::default()
        }
    }
}

impl Desktop {
    pub(super) fn load_trace(&mut self, chat_id: ChatId, cx: &mut Context<Self>) {
        if self.active != Some(chat_id) {
            return;
        }
        let chat = self.chats.get_mut(&chat_id).unwrap();
        chat.switch_panel(Panel::Trace);
        self.refocus = true;
        cx.notify();
        let Some(session) = chat.frame.levels.session.id.clone() else {
            return;
        };
        if chat.trace.loading {
            return;
        }
        chat.trace.loading = true;
        let root = chat.root.clone();
        let expected = session.clone();
        let job = self
            .workers
            .rt
            .spawn(async move { timeline::load(&root, &session).await });
        Self::on_result(job, cx, move |s, result, _| {
            let Some(chat) = s.chats.get_mut(&chat_id) else {
                return;
            };
            if chat.frame.levels.session.id.as_ref() != Some(&expected) {
                return;
            }
            chat.trace = match result {
                Ok(runs) => TracePanel::from_runs(runs),
                Err(error) => TracePanel {
                    error: Some(error.to_string()),
                    ..Default::default()
                },
            };
        });
    }
}
