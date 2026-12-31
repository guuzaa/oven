//! Local session update payloads. The transport owns the outer length prefix
//! and any draft bytes that follow the payload.
mod delta;
mod history;

use crate::{HistoryEntry, local::Update};
use delta::Delta;
use rkyv::{api::high::to_bytes_in, rancor::Error};
use serde::de::DeserializeOwned;
use std::{
    io::{self, ErrorKind, Result},
    mem,
    sync::Arc,
};

const JSON_LEN: usize = size_of::<u32>();
// Neither tag can begin a JSON value.
const DELTA: u8 = 1;
const SNAPSHOT: u8 = 2;

fn history_slot(update: &mut Update) -> Option<&mut Arc<[HistoryEntry]>> {
    match update {
        Update::HistoryPage { history, .. } => Some(history),
        Update::Ready { state, .. }
        | Update::State {
            state,
            same_history: false,
        } => Some(&mut state.history),
        _ => None,
    }
}

/// Append an update to the caller's buffer, preserving any transport prefix.
#[inline]
pub fn encode_update(buf: &mut Vec<u8>, mut update: Update) -> Result<()> {
    if let Some(delta) = Delta::from_update(&update) {
        buf.push(DELTA);
        to_bytes_in::<_, Error>(&delta, buf).map_err(io::Error::other)?;
        return Ok(());
    }
    if let Some(slot) = history_slot(&mut update).filter(|rows| !rows.is_empty()) {
        let rows = mem::take(slot);
        buf.push(SNAPSHOT);
        let offset = buf.len();
        buf.extend_from_slice(&0u32.to_be_bytes());
        serde_json::to_writer(&mut *buf, &update)?;
        let len = u32::try_from(buf.len() - offset - JSON_LEN)
            .map_err(|_| invalid("snapshot metadata too large"))?;
        buf[offset..offset + JSON_LEN].copy_from_slice(&len.to_be_bytes());
        return history::encode(&rows, buf);
    }
    serde_json::to_writer(buf, &update)?;
    Ok(())
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message)
}

fn decode_json<T: DeserializeOwned>(buf: &[u8]) -> Result<T> {
    serde_json::from_slice(buf).map_err(|_| invalid("invalid session message"))
}

/// Decode one complete payload, validating any embedded archive before use.
#[inline]
pub fn decode_update(buf: &[u8]) -> Result<Update> {
    match buf {
        [DELTA, bytes @ ..] => delta::decode(bytes),
        [SNAPSHOT, rest @ ..] => {
            let (size, payload) = rest
                .split_first_chunk::<JSON_LEN>()
                .ok_or_else(|| invalid("missing snapshot header"))?;
            let (json, archive) = payload
                .split_at_checked(u32::from_be_bytes(*size) as usize)
                .ok_or_else(|| invalid("invalid snapshot length"))?;
            let mut update = decode_json(json)?;
            let slot = history_slot(&mut update).ok_or_else(|| invalid("unexpected snapshot"))?;
            if !slot.is_empty() {
                return Err(invalid("duplicate snapshot history"));
            }
            *slot = history::decode(archive)?;
            Ok(update)
        }
        _ => decode_json(buf),
    }
}

#[cfg(test)]
mod tests {
    use super::{DELTA, SNAPSHOT, decode_update, encode_update};
    use crate::{
        AgentEvent, AgentEventEnvelope, AgentId, AppEventKind, AppState, ProviderView,
        SessionState, StreamEvent, ToolCallId, ToolEvent, ToolOutputStream, TurnId, local::Update,
    };
    use oven_llm::{ContentBlock, ImageSource, Message, ToolUse, Usage};
    use serde_json::{from_value, json, to_value};

    fn event(event: AgentEvent) -> Update {
        Update::Event {
            seq: 12345,
            event: AppEventKind::Agent(AgentEventEnvelope {
                agent_id: AgentId(1),
                turn_id: TurnId(12),
                at: 1_797_755_000_000,
                elapsed_ms: 1345,
                event,
            }),
        }
    }

    fn text() -> Update {
        event(AgentEvent::Stream(StreamEvent::TextDelta {
            text: "hello 世界".into(),
        }))
    }

    fn state(messages: impl IntoIterator<Item = Message>) -> Box<AppState> {
        let history: Vec<_> = messages.into_iter().enumerate().map(|(i, message)| {
            json!({"message": message, "timestamp": i, "model": "test", "thinking_ms": u64::MAX})
        }).collect();
        from_value(json!({
            "history": history, "levels": {
                "phase": {"kind":"idle"}, "agent_id":1, "subagents":[], "mode":"agent",
                "model":"test", "provider":ProviderView::default(), "configured_providers":[],
                "todos":{"items":[]}, "last_turn_usage":Usage::default(), "context_tokens":0,
                "session":SessionState::default(), "models":[]
            }
        }))
        .unwrap()
    }

    fn encode(update: Update) -> Vec<u8> {
        let mut payload = Vec::new();
        encode_update(&mut payload, update).unwrap();
        payload
    }

    fn round_trip(update: Update, first_byte: u8) {
        let expected = to_value(&update).unwrap();
        let mut frame = b"prefix".to_vec();
        let start = frame.len();
        encode_update(&mut frame, update).unwrap();
        assert_eq!(&frame[..start], b"prefix");
        assert_eq!(frame[start], first_byte);
        assert_eq!(
            to_value(decode_update(&frame[start..]).unwrap()).unwrap(),
            expected
        );
    }

    #[test]
    fn turn_changes_travel_outside_the_history_archive() {
        let mut state = state([Message::assistant_text("done")]);
        state.turn_changes = std::sync::Arc::new(
            [(
                0,
                std::sync::Arc::new(crate::TurnChanges {
                    id: "test".into(),
                    message_count: 1,
                    files: 2,
                    added: 3,
                    removed: 4,
                    ..Default::default()
                }),
            )]
            .into(),
        );
        round_trip(
            Update::State {
                state,
                same_history: false,
            },
            SNAPSHOT,
        );
    }

    #[test]
    fn stream_and_tool_deltas_preserve_routing() {
        round_trip(text(), DELTA);
        round_trip(
            event(AgentEvent::Stream(StreamEvent::ThinkingDelta {
                text: String::new(),
            })),
            DELTA,
        );
        for stream in [ToolOutputStream::Stdout, ToolOutputStream::Stderr] {
            round_trip(
                event(AgentEvent::Tool(ToolEvent::OutputDelta {
                    call_id: ToolCallId(u64::MAX),
                    stream,
                    text: "a\0b\r\n".into(),
                })),
                DELTA,
            );
        }
    }

    #[test]
    fn history_preserves_mixed_blocks_and_tool_arguments() {
        let mixed = state([
            Message::system("system"),
            Message::user_text("你好"),
            Message::assistant(vec![
                ContentBlock::thinking("plan"),
                ContentBlock::text("answer"),
                ContentBlock::ToolUse(ToolUse::from_raw(
                    "t",
                    "file_read",
                    r#"{ "path" : "x" }"#.into(),
                )),
            ]),
            Message::tool_result("t", "failed", true),
            Message::tool_result_with_images(
                "photo",
                "one local image",
                false,
                vec![oven_llm::ImageRef {
                    id: "ab".repeat(32),
                    media_type: "image/png".into(),
                    width: 24,
                    height: 18,
                    bytes: 78,
                    reader: None,
                }],
            ),
            Message::user(vec![ContentBlock::ToolResult {
                tool_use_id: "multi".into(),
                images: Vec::new(),
                is_error: false,
                content: vec![
                    ContentBlock::text("caption"),
                    ContentBlock::Image {
                        source: ImageSource::Url {
                            url: "https://example.org/image.png".into(),
                        },
                    },
                ],
            }]),
        ]);
        round_trip(
            Update::State {
                state: mixed,
                same_history: false,
            },
            SNAPSHOT,
        );
        for same_history in [true, false] {
            round_trip(
                Update::State {
                    state: state([]),
                    same_history,
                },
                b'{',
            );
        }
        round_trip(Update::Closed, b'"');
    }

    #[test]
    fn malformed_archives_and_snapshot_lengths_are_rejected() {
        for bytes in [
            &[DELTA][..],
            &[SNAPSHOT, 0],
            &[SNAPSHOT, 255, 255, 255, 255],
            &[3],
        ] {
            assert!(decode_update(bytes).is_err());
        }
        let mut bytes = encode(text());
        let start = bytes.windows(5).position(|w| w == b"hello").unwrap();
        bytes[start] = 0xff;
        assert!(decode_update(&bytes).is_err());
        let mut bytes = encode(Update::State {
            state: state([Message::system("sample")]),
            same_history: false,
        });
        bytes.pop();
        assert!(decode_update(&bytes).is_err());
    }
}
