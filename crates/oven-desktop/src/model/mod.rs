//! GPUI-independent projection of history and live events.
mod history;
mod prompt;
use crate::i18n::Caption;
pub use history::{FileChange, History, Row, RowKind};
use oven_app::{AgentEvent, AppEventKind, AppLevels, StreamEvent, ToolEvent, TurnEvent};
pub use prompt::Prompt;
use std::{sync::Arc, time::Instant};

#[derive(Clone)]
pub struct Frame {
    pub levels: AppLevels,
    pub history: Arc<History>,
    pub pending: Option<Prompt>,
    pub live: String,
    pub(crate) cancelled: bool,
    pub progress: Caption,
    pub error: Option<Caption>,
    pub notice: Option<(String, Instant)>,
}
impl Frame {
    pub fn event(&mut self, kind: &AppEventKind) {
        match kind {
            AppEventKind::Error { message } => self.error = Some(message.clone().into()),
            AppEventKind::Notification { text } => {
                self.notice = Some((text.clone(), Instant::now()))
            }
            AppEventKind::Agent(a) if a.agent_id == self.levels.agent_id => match &a.event {
                AgentEvent::Stream(StreamEvent::TextDelta { text }) => self.live.push_str(text),
                AgentEvent::Turn(TurnEvent::StepStarted { index }) => {
                    self.progress = Caption::Step(*index)
                }
                AgentEvent::Turn(TurnEvent::Cancelled { .. }) => self.cancelled = true,
                AgentEvent::Turn(TurnEvent::Failed { error, .. }) => {
                    self.error = Some(error.to_string().into())
                }
                AgentEvent::Tool(ToolEvent::Started { view, .. }) => {
                    self.progress = view.summary.clone().into()
                }
                AgentEvent::Tool(ToolEvent::Finished { name, .. }) => {
                    self.live.push_str(&format!("\n\n· {name}\n\n"))
                }
                _ => {}
            },
            _ => {}
        }
    }
}
