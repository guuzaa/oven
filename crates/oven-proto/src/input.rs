//! What the user submitted, classified once at the frontend boundary so the
//! runtime never sniffs the same text for the same syntax.

use crate::{Code, InputId, Report};
use oven_llm::ImageRef;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Keep typed failures from local storage through the ImageReader interface.
/// Third-party readers can supply only a diagnostic.
pub fn read_attachment(image: &ImageRef) -> Result<Arc<[u8]>, Report> {
    let reader = image
        .reader
        .as_ref()
        .ok_or_else(|| Report::new(Code::AttachmentMissing, "image attachment unavailable"))?;
    reader
        .read_with_error(image)
        .map_err(|error| match error.downcast::<Report>() {
            Ok(report) => *report,
            Err(error) => Report::new(Code::AttachmentFailed, error.to_string()),
        })
}

/// A queue row never contains image bytes or slash command arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedInputView {
    pub id: InputId,
    pub label: String,
    pub deferred: bool,
    /// Only runtimes supporting DeliverNow advertise the timing of eligible chats.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<Delivery>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    NextTurn,
    CurrentTurn,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedInput {
    /// Only stamped by the local driver. A replay cannot create a manual shell grant.
    #[serde(skip)]
    pub manual_controller: Option<u64>,
    #[serde(default)]
    pub unattended: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_generation: Option<u64>,
    pub id: InputId,
    pub input: Input,
}

impl QueuedInput {
    pub fn new(input: Input) -> Self {
        Self {
            id: InputId::next(),
            manual_controller: None,
            unattended: false,
            plugin_generation: None,
            input,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "text", rename_all = "snake_case")]
pub enum Input {
    Chat(String),
    /// Attachments are kept as one unit with their caption, including while queued.
    Images {
        text: String,
        images: Vec<oven_llm::ImageRef>,
    },
    /// An empty command is kept so the runtime can say why nothing ran.
    Shell(String),
    Slash {
        name: String,
        args: String,
    },
    /// Replace a saved prompt and everything after it in the same session.
    Edit {
        index: usize,
        timestamp: u64,
        history_len: usize,
        question: Option<String>,
        /// Absent for legacy clients that reuse the original images. Empty removes them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        images: Option<Vec<ImageRef>>,
        text: String,
    },
    Rewind,
}

impl Input {
    /// Whether the user wrote it, as opposed to a control gesture: only
    /// prompts are reported as dropped when the app shuts down.
    pub fn is_prompt(&self) -> bool {
        !matches!(self, Self::Rewind)
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Edit { .. } | Self::Chat(_) | Self::Images { .. } => "prompt",
            Self::Shell(_) => "shell",
            Self::Slash { .. } => "slash",
            Self::Rewind => "rewind",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_queue_rows_do_not_offer_deliver_now() {
        let legacy = r#"{"id":1,"label":"hello","deferred":true}"#;
        let row: QueuedInputView = serde_json::from_str(legacy).unwrap();
        assert_eq!(row.delivery, None);
        assert_eq!(serde_json::to_string(&row).unwrap(), legacy);
    }

    #[test]
    fn a_rewind_is_not_a_prompt() {
        assert!(!Input::Rewind.is_prompt());
        assert!(Input::Chat("hi".into()).is_prompt());
    }

    #[test]
    fn every_variant_reports_its_kind() {
        assert_eq!(Input::Chat("hi".into()).kind(), "prompt");
        assert_eq!(Input::Shell("ls".into()).kind(), "shell");
        assert_eq!(
            Input::Slash {
                name: "clear".into(),
                args: String::new(),
            }
            .kind(),
            "slash"
        );
        assert_eq!(Input::Rewind.kind(), "rewind");
    }

    #[test]
    fn the_input_survives_the_wire() {
        let input = Input::Slash {
            name: "model".into(),
            args: "gpt-4o".into(),
        };
        let json = serde_json::to_string(&input).unwrap();
        assert_eq!(
            json,
            r#"{"kind":"slash","text":{"name":"model","args":"gpt-4o"}}"#
        );
        assert_eq!(serde_json::from_str::<Input>(&json).unwrap(), input);
    }
}
