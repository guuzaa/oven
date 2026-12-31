//! Borrow message text while writing the archive. The frontend owns its
//! history beyond the lifetime of the socket buffer.
use super::decode_json;
use crate::HistoryEntry;
use oven_llm::{ContentBlock, Message, Role};
use rkyv::{
    Archive, Archived, Serialize, access,
    api::high::to_bytes_in,
    rancor::Error,
    with::{AsString, Map},
};
use std::io::{self, Result};
use std::sync::Arc;

#[derive(Archive, Serialize)]
enum Speaker {
    User,
    Assistant,
    Tool,
    System,
}

#[derive(Archive, Serialize)]
enum Block<'a> {
    Text(#[rkyv(with = AsString)] &'a str),
    Thinking(#[rkyv(with = AsString)] &'a str),
    Output {
        #[rkyv(with = AsString)]
        id: &'a str,
        #[rkyv(with = AsString)]
        text: &'a str,
        error: bool,
    },
    // Keep the existing schema for image metadata, arbitrary tool arguments
    // (including their original spelling) and nested tool results.
    Json(Vec<u8>),
}

impl<'a> Block<'a> {
    fn new(block: &'a ContentBlock) -> Result<Self> {
        Ok(match block {
            ContentBlock::Text { text } => Self::Text(text),
            ContentBlock::Thinking { thinking } => Self::Thinking(thinking),
            ContentBlock::ToolResult {
                tool_use_id,
                content,
                is_error,
                images,
            } if images.is_empty()
                && let [ContentBlock::Text { text }] = content.as_slice() =>
            {
                Self::Output {
                    id: tool_use_id,
                    text,
                    error: *is_error,
                }
            }
            _ => Self::Json(serde_json::to_vec(block)?),
        })
    }
}

impl ArchivedBlock<'_> {
    fn restore(&self) -> Result<ContentBlock> {
        Ok(match self {
            Self::Text(text) => ContentBlock::text(text.as_str()),
            Self::Thinking(text) => ContentBlock::thinking(text.as_str()),
            Self::Output { id, text, error } => ContentBlock::ToolResult {
                tool_use_id: id.as_str().to_owned(),
                images: Vec::new(),
                content: vec![ContentBlock::text(text.as_str())],
                is_error: *error,
            },
            Self::Json(bytes) => decode_json(bytes)?,
        })
    }
}

#[derive(Archive, Serialize)]
struct Row<'a> {
    timestamp: u64,
    thinking_ms: Option<u64>,
    #[rkyv(with = Map<AsString>)]
    model: Option<&'a str>,
    role: Speaker,
    content: Vec<Block<'a>>,
}

impl<'a> Row<'a> {
    fn new(row: &'a HistoryEntry) -> Result<Self> {
        Ok(Self {
            timestamp: row.timestamp,
            thinking_ms: row.thinking_ms,
            model: row.model.as_deref(),
            role: match row.message.role {
                Role::User => Speaker::User,
                Role::Assistant => Speaker::Assistant,
                Role::Tool => Speaker::Tool,
                Role::System => Speaker::System,
            },
            content: row
                .message
                .content
                .iter()
                .map(Block::new)
                .collect::<Result<_>>()?,
        })
    }
}

impl ArchivedRow<'_> {
    fn restore(&self) -> Result<HistoryEntry> {
        let role = match self.role {
            ArchivedSpeaker::User => Role::User,
            ArchivedSpeaker::Assistant => Role::Assistant,
            ArchivedSpeaker::Tool => Role::Tool,
            ArchivedSpeaker::System => Role::System,
        };
        let content = self
            .content
            .iter()
            .map(ArchivedBlock::restore)
            .collect::<Result<_>>()?;
        Ok(HistoryEntry {
            message: Arc::new(Message { role, content }),
            timestamp: self.timestamp.to_native(),
            thinking_ms: self.thinking_ms.as_ref().map(|n| n.to_native()),
            model: self.model.as_ref().map(|s| Arc::from(s.as_str())),
        })
    }
}

pub(super) fn encode(history: &[HistoryEntry], buf: &mut Vec<u8>) -> Result<()> {
    let capacity = Message::encoding_capacity(history.iter().map(|row| row.message.as_ref()));
    buf.reserve_exact(capacity);
    let rows = history.iter().map(Row::new).collect::<Result<Vec<_>>>()?;
    to_bytes_in::<_, Error>(&rows, buf).map_err(io::Error::other)?;
    Ok(())
}

pub(super) fn decode(bytes: &[u8]) -> Result<Arc<[HistoryEntry]>> {
    let rows = access::<Archived<Vec<Row>>, Error>(bytes)
        .map_err(|_| super::invalid("invalid history archive"))?;
    rows.iter().map(ArchivedRow::restore).collect()
}
