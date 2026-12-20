use crate::{
    AgentEvent, AgentEventEnvelope, AgentId, AppEventKind, StreamEvent, ToolCallId, ToolEvent,
    ToolOutputStream, TurnId, local::Update,
};
use rkyv::{Archive, Serialize, access, rancor::Error, with::AsString};
use std::io::Result;

#[derive(Archive, Serialize)]
enum Kind {
    Text,
    Thinking,
    Stdout(u64),
    Stderr(u64),
}

#[derive(Archive, Serialize)]
pub(super) struct Delta<'a> {
    seq: u64,
    agent: u64,
    turn: u64,
    at: u64,
    elapsed_ms: u64,
    kind: Kind,
    #[rkyv(with = AsString)]
    text: &'a str,
}

impl<'a> Delta<'a> {
    pub(super) fn from_update(update: &'a Update) -> Option<Self> {
        let Update::Event {
            seq,
            event: AppEventKind::Agent(env),
        } = update
        else {
            return None;
        };
        let (kind, text) = match &env.event {
            AgentEvent::Stream(StreamEvent::TextDelta { text }) => (Kind::Text, text),
            AgentEvent::Stream(StreamEvent::ThinkingDelta { text }) => (Kind::Thinking, text),
            AgentEvent::Tool(ToolEvent::OutputDelta {
                call_id,
                stream,
                text,
            }) => {
                let kind = match stream {
                    ToolOutputStream::Stdout => Kind::Stdout(call_id.0),
                    ToolOutputStream::Stderr => Kind::Stderr(call_id.0),
                };
                (kind, text)
            }
            _ => return None,
        };
        Some(Self {
            seq: *seq,
            agent: env.agent_id.0,
            turn: env.turn_id.0,
            at: env.at,
            elapsed_ms: env.elapsed_ms,
            kind,
            text,
        })
    }
}

pub(super) fn decode(bytes: &[u8]) -> Result<Update> {
    let delta = access::<ArchivedDelta, Error>(bytes)
        .map_err(|_| super::invalid("invalid stream delta"))?;
    let text = delta.text.as_str().to_owned();
    let event = match &delta.kind {
        ArchivedKind::Text => AgentEvent::Stream(StreamEvent::TextDelta { text }),
        ArchivedKind::Thinking => AgentEvent::Stream(StreamEvent::ThinkingDelta { text }),
        ArchivedKind::Stdout(id) => AgentEvent::Tool(ToolEvent::OutputDelta {
            call_id: ToolCallId(id.to_native()),
            stream: ToolOutputStream::Stdout,
            text,
        }),
        ArchivedKind::Stderr(id) => AgentEvent::Tool(ToolEvent::OutputDelta {
            call_id: ToolCallId(id.to_native()),
            stream: ToolOutputStream::Stderr,
            text,
        }),
    };
    Ok(Update::Event {
        seq: delta.seq.to_native(),
        event: AppEventKind::Agent(AgentEventEnvelope {
            agent_id: AgentId(delta.agent.to_native()),
            turn_id: TurnId(delta.turn.to_native()),
            at: delta.at.to_native(),
            elapsed_ms: delta.elapsed_ms.to_native(),
            event,
        }),
    })
}
