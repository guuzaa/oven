//! GPUI-independent projection of history and live events.
mod activity;
mod history;
mod projection;
mod prompt;
use crate::i18n::{Caption, Key};
pub use history::{FileChange, History, Row, RowKind};
use oven_app::{AgentEvent, AppEventKind, AppLevels, StreamEvent, TurnEvent};
pub use projection::Projection;
pub use prompt::Prompt;
use std::{sync::Arc, time::Instant};

#[derive(Clone)]
pub struct Frame {
    pub levels: AppLevels,
    pub history: Arc<History>,
    pub pending: Option<Prompt>,
    pub live: Arc<String>,
    pub activity: activity::Activity,
    pub(crate) cancelled: bool,
    pub progress: Caption,
    // A new allocation identifies a new occurrence, even for identical messages.
    pub error: Option<Arc<Caption>>,
    pub commands_processed: u64,
    pub notice: Option<(String, Instant)>,
}
impl Frame {
    pub fn row_count(&self) -> usize {
        self.history.rows.len()
            + self.activity.rows.len()
            + usize::from(!self.live.is_empty())
            + usize::from(self.pending.as_ref().is_some_and(|p| p.free))
    }

    pub fn event(&mut self, kind: &AppEventKind) {
        match kind {
            AppEventKind::Error { message } => self.error = Some(Arc::new(message.clone().into())),
            AppEventKind::Notification { text } => {
                self.notice = Some((text.clone(), Instant::now()))
            }
            AppEventKind::Agent(a) if a.agent_id == self.levels.agent_id => match &a.event {
                AgentEvent::Stream(event) => {
                    if let Caption::Step(_, stage) = &mut self.progress {
                        *stage = stream_stage(event);
                    }
                    if let StreamEvent::TextDelta { text } = event {
                        Arc::make_mut(&mut self.live).push_str(text);
                    }
                }
                AgentEvent::Turn(TurnEvent::StepStarted { index }) => {
                    self.progress = Caption::Step(*index, Key::WaitingModel)
                }
                AgentEvent::Turn(TurnEvent::Cancelled { .. }) => self.cancelled = true,
                AgentEvent::Turn(TurnEvent::Failed { error, .. }) => {
                    self.error = Some(Arc::new(error.to_string().into()))
                }
                AgentEvent::Tool(event) => {
                    self.activity
                        .event(event, &mut self.live, &mut self.progress)
                }
                _ => {}
            },
            _ => {}
        }
    }
}

pub fn chat_title(text: &str) -> String {
    text.chars().take(48).collect()
}

fn stream_stage(event: &StreamEvent) -> Key {
    match event {
        StreamEvent::ThinkingDelta { .. } => Key::Thinking,
        StreamEvent::ThinkingDone { .. } => Key::WaitingModel,
        StreamEvent::TextDelta { .. } => Key::Generating,
    }
}
