//! Role validation and ordering shared by both wire formats.
use std::cell::Cell;
use std::sync::Arc;

use serde::{Serialize, Serializer, ser::SerializeSeq};

use crate::domain::message::{ContentBlock, Message, Role};

pub(super) fn system_text(message: &Message) -> Result<String, String> {
    let mut text = String::new();
    for block in &message.content {
        let ContentBlock::Text { text: part } = block else {
            return Err(format!(
                "system message may only contain text blocks, found {block:?}"
            ));
        };
        text.push_str(part);
    }
    Ok(text)
}

/// Tool results interrupt runs of user text/images and keep their own wire position.
pub(super) fn encode_user_or_tool<T, E>(
    message: &Message,
    out: &mut Vec<T>,
    invalid: fn(String) -> E,
    user: fn(&[ContentBlock]) -> Result<T, E>,
    tool: fn(&str, &[ContentBlock], bool) -> Result<T, E>,
) -> Result<(), E> {
    let mut start = 0;
    for (i, block) in message.content.iter().enumerate() {
        match block {
            ContentBlock::ToolResult {
                tool_use_id,
                content,
                is_error,
                ..
            } => {
                if start < i {
                    out.push(user(&message.content[start..i])?);
                }
                out.push(tool(tool_use_id, content, *is_error)?);
                start = i + 1;
            }
            other if message.role == Role::Tool => {
                return Err(invalid(format!(
                    "Role::Tool message may only contain ToolResult blocks, found {other:?}"
                )));
            }
            ContentBlock::Text { .. } | ContentBlock::Image { .. } => {}
            ContentBlock::Thinking { .. } => {
                return Err(invalid(
                    "Thinking block is not allowed in a Role::User message".into(),
                ));
            }
            ContentBlock::ToolUse(_) => {
                return Err(invalid(
                    "ToolUse block is not allowed in a Role::User message".into(),
                ));
            }
        }
    }
    if start < message.content.len() {
        out.push(user(&message.content[start..])?);
    }
    Ok(())
}

/// Serialize one domain message at a time. A message can expand into multiple
/// items or none, and Responses omits the input field for an empty sequence.
pub(super) struct WireMessages<'a, T, E> {
    prefix: Vec<T>,
    remaining: &'a [Arc<Message>],
    encode: fn(&Message, &mut Vec<T>) -> Result<(), E>,
    error: Cell<Option<E>>,
}

impl<'a, T, E> WireMessages<'a, T, E> {
    pub fn new(
        mut prefix: Vec<T>,
        mut remaining: &'a [Arc<Message>],
        encode: fn(&Message, &mut Vec<T>) -> Result<(), E>,
    ) -> Result<Self, E> {
        while prefix.is_empty()
            && let Some((message, tail)) = remaining.split_first()
        {
            encode(message, &mut prefix)?;
            remaining = tail;
        }
        Ok(Self {
            prefix,
            remaining,
            encode,
            error: Cell::new(None),
        })
    }

    pub fn is_empty(&self) -> bool {
        self.prefix.is_empty()
    }

    pub fn write<S: Serializer<Error = serde_json::Error>>(
        &self,
        body: &impl Serialize,
        serializer: S,
        invalid: fn(String) -> E,
    ) -> Result<S::Ok, E> {
        body.serialize(serializer)
            .map_err(|e| self.error.take().unwrap_or_else(|| invalid(e.to_string())))
    }
}

impl<T: Serialize, E> Serialize for WireMessages<'_, T, E> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(None)?;
        for item in &self.prefix {
            seq.serialize_element(item)?;
        }
        let mut items = Vec::new();
        for message in self.remaining {
            if let Err(e) = (self.encode)(message, &mut items) {
                // Preserve the protocol-specific error across the serde boundary.
                self.error.set(Some(e));
                return Err(serde::ser::Error::custom("invalid message"));
            }
            for item in items.drain(..) {
                seq.serialize_element(&item)?;
            }
        }
        seq.end()
    }
}

#[cfg(test)]
pub(super) fn serialization_cases() -> Vec<crate::Request> {
    use crate::{ImageSource, Request};
    let mut req = Request::default();
    let mut cases = vec![req.clone()];
    req.push_message(Message::assistant(vec![ContentBlock::thinking("reason")]));
    cases.push(req.clone());
    req.system("system").push_message(Message::user_text(
        "中文 🦀 \"
",
    ));
    let image = ContentBlock::Image {
        source: ImageSource::Base64 {
            media_type: "image/png".into(),
            data: "AA==".into(),
        },
    };
    req.push_message(Message::user(vec![
        image.clone(),
        ContentBlock::text("compare"),
        image,
    ]));
    req.push_message(Message::assistant(vec![
        ContentBlock::text("a"),
        ContentBlock::tool_use("id", "file_read", serde_json::json!({"path":"a"})),
    ]));
    req.push_message(Message::tool_result("id", "file", false));
    cases.push(req.clone());
    req.push_message(Message::user(vec![ContentBlock::thinking("invalid")]));
    cases.push(req);
    cases
}
