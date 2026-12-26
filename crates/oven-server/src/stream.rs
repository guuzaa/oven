//! Only the in-flight turn needs replay. Durable messages arrive as history.
//! Merge adjacent fragments so long responses don't require a channel slot
//! per token on reconnect. Never silently present a suffix as a full turn.
use oven_app::{AgentEvent, AppEventKind, StreamEvent, ToolEvent};
use oven_proto::local::Update;

const MAX_LIVE_BYTES: usize = 32 * 1024 * 1024;

#[derive(Default)]
pub struct Stream {
    pub seq: u64,
    live: Vec<AppEventKind>,
    bytes: usize,
}

impl Stream {
    pub fn clear(&mut self) {
        self.live.clear();
        self.bytes = 0;
    }
    pub fn snapshot(&self) -> Option<Vec<AppEventKind>> {
        (self.bytes <= MAX_LIVE_BYTES).then(|| self.live.clone())
    }
    pub fn remember(&mut self, event: &AppEventKind) {
        self.bytes += payload_size(event);
        if self.bytes <= MAX_LIVE_BYTES {
            self.live.push(event.clone())
        }
    }
    pub fn push(&mut self, event: &AppEventKind, active: bool) -> Update {
        self.seq += 1;
        // Only ordered input and history boundaries discard replay. The
        // watched phase may already describe a different input.
        if active && self.bytes <= MAX_LIVE_BYTES {
            self.bytes += payload_size(event);
            if let Some(last) = self.live.last_mut()
                && merge(last, event)
            {
                return Update::Event {
                    seq: self.seq,
                    event: event.clone(),
                };
            }
            self.live.push(event.clone());
        }
        Update::Event {
            seq: self.seq,
            event: event.clone(),
        }
    }
}

fn payload_size(event: &AppEventKind) -> usize {
    if let AppEventKind::InputStarted(oven_app::QueuedInput {
        input:
            oven_app::Input::Images { images, text }
            | oven_app::Input::Edit {
                images: Some(images),
                text,
                ..
            },
        ..
    })
    | AppEventKind::ImagesRejected { images, text, .. } = event
    {
        return text.len() + images.iter().map(|image| image.bytes).sum::<usize>();
    }
    if let AppEventKind::Agent(env) = event {
        match &env.event {
            AgentEvent::Stream(
                StreamEvent::TextDelta { text } | StreamEvent::ThinkingDelta { text },
            )
            | AgentEvent::Tool(ToolEvent::OutputDelta { text, .. }) => return text.len(),
            _ => {}
        }
    }
    serde_json::to_vec(event).map_or(0, |v| v.len()) + std::mem::size_of::<AppEventKind>()
}

fn merge(last: &mut AppEventKind, event: &AppEventKind) -> bool {
    let (AppEventKind::Agent(left), AppEventKind::Agent(right)) = (last, event) else {
        return false;
    };
    if left.agent_id != right.agent_id || left.turn_id != right.turn_id {
        return false;
    }
    match (&mut left.event, &right.event) {
        (
            AgentEvent::Stream(StreamEvent::TextDelta { text: a }),
            AgentEvent::Stream(StreamEvent::TextDelta { text: b }),
        )
        | (
            AgentEvent::Stream(StreamEvent::ThinkingDelta { text: a }),
            AgentEvent::Stream(StreamEvent::ThinkingDelta { text: b }),
        ) => a.push_str(b),
        (
            AgentEvent::Tool(ToolEvent::OutputDelta {
                call_id: i,
                stream: k,
                text: a,
            }),
            AgentEvent::Tool(ToolEvent::OutputDelta {
                call_id: j,
                stream: l,
                text: b,
            }),
        ) if i == j && k == l => a.push_str(b),
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use oven_proto::{AgentEventEnvelope, AgentId, TurnId};

    fn delta(turn: u64, text: &str) -> AppEventKind {
        AppEventKind::Agent(AgentEventEnvelope {
            agent_id: AgentId(1),
            turn_id: TurnId(turn),
            at: 0,
            elapsed_ms: 0,
            event: AgentEvent::Stream(StreamEvent::TextDelta { text: text.into() }),
        })
    }

    #[test]
    fn thinking_and_text_replay_in_emission_order() {
        let mut stream = Stream::default();
        for text in ["consider", " this"] {
            let AppEventKind::Agent(mut env) = delta(1, text) else {
                unreachable!()
            };
            env.event = AgentEvent::Stream(StreamEvent::ThinkingDelta { text: text.into() });
            stream.push(&AppEventKind::Agent(env), true);
        }
        stream.push(&delta(1, "answer"), true);
        let replay = stream.snapshot().unwrap();
        assert_eq!(replay.len(), 2);
        let AppEventKind::Agent(first) = &replay[0] else {
            unreachable!()
        };
        assert_eq!(
            first.event,
            AgentEvent::Stream(StreamEvent::ThinkingDelta {
                text: "consider this".into()
            })
        );
        assert_eq!(replay[1], delta(1, "answer"));
    }

    #[test]
    fn replay_preserves_turn_boundaries_and_never_renumbers_events() {
        let mut stream = Stream::default();
        stream.push(&delta(1, "a"), true);
        stream.push(&delta(1, "b"), true);
        stream.push(&delta(2, "c"), true);
        let replay = stream.snapshot().unwrap();
        assert_eq!(replay.len(), 2);
        assert_eq!(
            serde_json::to_value(&replay[0]).unwrap(),
            serde_json::to_value(delta(1, "ab")).unwrap()
        );
        stream.bytes = MAX_LIVE_BYTES;
        stream.push(&delta(2, "d"), true);
        assert!(stream.snapshot().is_none());
        assert!(matches!(
            stream.push(&delta(2, "end"), false),
            Update::Event { seq: 5, .. }
        ));
        assert!(stream.snapshot().is_none());
        stream.clear();
        assert!(stream.snapshot().unwrap().is_empty());
    }
}
