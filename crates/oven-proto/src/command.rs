//! What a frontend asks the app to do.
//!
//! One enum covers every request a frontend can make, so a transport carries
//! a single message type in each direction and the set of things a frontend
//! may ask never grows past what the app already answers.

use serde::{Deserialize, Serialize};

use crate::{
    AgentId, AgentMode, Delivery, Input, InputId, QueuedInput, TurnId, UserRequestId, UserResponse,
};

/// A request to do something.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Command {
    /// Server membership notification. Never accepted from the wire.
    #[serde(skip)]
    ControllerChanged {
        connected: bool,
    },
    SubmitHeadless {
        input: Input,
    },
    /// Queue an input for the driver: it runs as a turn of its own.
    ///
    /// The input is classified, not raw text: the app owns the slash
    /// registry, so a frontend asks the app to classify and sends the
    /// result. A message that was parked and taken back is submitted as it
    /// was classified, so no text is ever read twice.
    Submit {
        input: Input,
    },
    /// Prefer the current turn for chats, falling back to a new turn if it ends.
    Schedule {
        input: Input,
        delivery: Delivery,
    },
    /// Steer the active model request, or append after in-flight tools.
    /// Keep the original queue position if the specified turn finishes first.
    DeliverNow {
        id: InputId,
        turn_id: TurnId,
    },
    /// Take a parked chat back out of the turn it was parked with. It runs
    /// again only if the frontend submits it.
    Withdraw {
        id: InputId,
    },
    /// Drop the last turn from the conversation.
    Rewind,
    /// Stop the running turn.
    Cancel {
        turn_id: TurnId,
    },
    /// Abort a compaction in progress.
    CancelCompaction {
        id: TurnId,
    },
    /// Switch the mode the next turn runs in.
    SetMode {
        mode: AgentMode,
    },
    /// Answer the request a running turn is waiting on.
    Respond {
        request_id: UserRequestId,
        response: UserResponse,
    },
    /// Ask a child directly. Its reply stays in the child conversation.
    FollowUpSubagent {
        id: AgentId,
        prompt: String,
        #[serde(default)]
        interrupt: bool,
    },
    /// Stop one subagent.
    StopSubagent {
        id: AgentId,
    },
    /// Stop every subagent.
    StopSubagents,
}

/// What a command did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum CommandResult {
    /// The input was queued: the driver runs it as a turn of its own. A
    /// frontend draws it the way the runtime will treat it.
    Submitted(QueuedInput),
    /// Scheduled for delivery. The runtime will report when it starts.
    Accepted(InputId),
    /// The parked chat was taken back. Nothing runs until the frontend
    /// submits it again.
    Withdrawn(Input),
    /// The command was applied; there is nothing to draw.
    Applied,
    /// The command did not apply: the driver was idle, or the request it
    /// answered was already closed.
    Refused,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_survives_the_wire() {
        let command = Command::Respond {
            request_id: UserRequestId(4),
            response: UserResponse::Approval(crate::ApprovalDecision::Approved),
        };
        let json = serde_json::to_string(&command).unwrap();
        assert_eq!(
            json,
            r#"{"kind":"respond","request_id":4,"response":{"kind":"approval","value":"approved"}}"#
        );
        assert_eq!(serde_json::from_str::<Command>(&json).unwrap(), command);
    }

    #[test]
    fn a_result_survives_the_wire() {
        let result = CommandResult::Submitted(QueuedInput::new(Input::Chat("hi".into())));
        let json = serde_json::to_string(&result).unwrap();
        assert_eq!(
            serde_json::from_str::<CommandResult>(&json).unwrap(),
            result
        );
    }

    #[test]
    fn a_scheduled_chat_survives_the_wire() {
        let command = Command::DeliverNow {
            id: InputId::next(),
            turn_id: TurnId::next(),
        };
        let json = serde_json::to_string(&command).unwrap();
        assert_eq!(serde_json::from_str::<Command>(&json).unwrap(), command);
        let result = CommandResult::Accepted(InputId::next());
        let json = serde_json::to_string(&result).unwrap();
        assert_eq!(
            serde_json::from_str::<CommandResult>(&json).unwrap(),
            result
        );
    }

    #[test]
    fn a_submission_survives_the_wire() {
        let command = Command::Submit {
            input: Input::Chat("hi".into()),
        };
        let json = serde_json::to_string(&command).unwrap();
        assert_eq!(serde_json::from_str::<Command>(&json).unwrap(), command);
    }
}
