//! What a tool call looks like to a frontend.

use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// What a tool call looks like to a frontend, and what it may do.
///
/// The nouns the rest of the protocol reasons about — an event carries a
/// [`ToolView`], a turn's gate reads [`ToolPermission`](crate::ToolPermission)
/// — so they sit here rather than beside the tools that produce them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolView {
    pub summary: String,
    /// Optional model-supplied intent. Keep the actual operation in summary for approvals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity_title: Option<Arc<String>>,
    pub collapse: bool,
    /// Nested body rendered under the summary, e.g. a file diff.
    pub detail: Option<String>,
}

impl ToolView {
    pub fn activity_title(&self) -> Option<&str> {
        self.activity_title.as_deref().map(String::as_str)
    }

    pub fn named(name: impl Into<String>) -> Self {
        Self {
            summary: name.into(),
            activity_title: None,
            collapse: true,
            detail: None,
        }
    }
}
