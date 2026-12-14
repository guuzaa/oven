//! Role validation and ordering shared by both wire formats.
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
