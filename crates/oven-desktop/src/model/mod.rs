//! GPUI-independent projection of history and live events.
mod history;
mod live;
mod projection;
mod prompt;
pub mod timeline;
mod timeline_usage;
use crate::i18n::Caption;
pub use history::{FileChange, History, Row, RowKind};
use oven_app::AppLevels;
pub use projection::Projection;
pub use prompt::Prompt;
use std::{sync::Arc, time::Instant};

#[derive(Clone)]
pub struct Frame {
    pub modes: Arc<Vec<oven_app::AgentMode>>,
    pub plugin_status: Arc<std::collections::BTreeMap<String, String>>,
    pub plugins: Arc<Vec<oven_app::PluginInfo>>,
    pub bundled_commands: Arc<Vec<(String, String)>>,
    pub plugin_review: Option<Arc<oven_app::PluginReview>>,
    pub levels: AppLevels,
    pub history: Arc<History>,
    pub pending: Option<Prompt>,
    pub live: Vec<Arc<Row>>,
    pub step: Option<usize>,
    pub recovering: bool,
    // Latest provider response in this window. Timings are not persisted in chat history.
    pub response: Option<ResponseMetrics>,
    // A new allocation identifies a new occurrence, even for identical messages.
    pub error: Option<Arc<Caption>>,
    pub commands_processed: u64,
    pub awaiting_turn: bool,
    pub notice: Option<(String, Instant)>,
}
#[derive(Clone, Copy)]
pub struct ResponseMetrics {
    pub usage: oven_llm::Usage,
    pub provider_ms: u64,
}

pub fn chat_title(text: &str) -> String {
    text.chars().take(48).collect()
}
