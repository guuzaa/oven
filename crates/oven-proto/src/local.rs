//! Local, ordered session protocol. A connection is bound to one session
//! or a server operation. Requests are answered in order.
pub mod management;

use crate::{
    AgentEvent, AgentEventEnvelope, AppEventKind, AppState, Command, CommandResult, TurnEvent,
    TurnId,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

// Older servers ignore the requested environment and may join a session
// whose existing permissions exceed this client's request.
pub const VERSION: u32 = 5;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProjectEnvironment {
    Native,
    Sandbox,
    Limited,
    ReadOnly,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct SessionAccess {
    pub amnesia: bool,
    /// A ceiling requested by the UI. The service verifies local authorization.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<ProjectEnvironment>,
}

/// Optional transport features, never permission or isolation decisions.
/// Missing flags are off. A missing envelope denotes a legacy v5 peer.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Capabilities {
    #[serde(default)]
    pub browser: bool,
}

impl Capabilities {
    pub fn intersection(self, other: Self) -> Self {
        Self {
            browser: self.browser && other.browser,
        }
    }
}

#[derive(Serialize, Deserialize)]
pub enum Open {
    /// Probe the local owner's command sandbox without opening a project.
    SandboxStatus,
    /// Environment followed by a ready acknowledgement. Stays open until Desktop exits.
    Desktop,
    Stop,
    /// A read-only status reply followed by at most one conditional stop.
    Manage {
        version: u32,
    },
    Schedules(crate::schedule::Operation),
    Directory,
    Session {
        root: PathBuf,
        id: Option<String>,
        #[serde(flatten)]
        access: SessionAccess,
        #[serde(default)]
        paged: bool,
        #[serde(default)]
        desktop: bool,
        #[serde(default)]
        structured_errors: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        capabilities: Option<Capabilities>,
    },
}

#[derive(Serialize, Deserialize)]
pub enum Action {
    Apply(Command),
    Rename {
        id: String,
        title: Option<String>,
    },
    /// Keep receiving snapshots while yielding the controller position.
    Observe(bool),
    DesktopBrowser(bool),
    BrowserReply(u64, crate::browser::BrowserResult),
    /// Read-only viewport hint, handled by the connection writer.
    HistoryPage(usize),
    Detach,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub root: PathBuf,
    pub id: String,
    pub title: Option<String>,
    /// A fresh runtime has an ID before it has anything to list on disk.
    pub persisted: bool,
    pub active: bool,
    pub waiting: bool,
    /// Hidden composers use the settled history length to distinguish a
    /// rejected request from a failure after committed tool steps.
    #[serde(default)]
    pub message_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<TurnEnd>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TurnEnd {
    Completed(TurnId),
    Failed(TurnId),
    Cancelled(TurnId),
}

impl TurnEnd {
    pub fn from_event(event: &AgentEventEnvelope) -> Option<Self> {
        let AgentEvent::Turn(turn) = &event.event else {
            return None;
        };
        match turn {
            TurnEvent::Completed { .. } => Some(Self::Completed(event.turn_id)),
            TurnEvent::Failed { .. } => Some(Self::Failed(event.turn_id)),
            TurnEvent::Cancelled { .. } => Some(Self::Cancelled(event.turn_id)),
            _ => None,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub enum Update {
    Directory(Vec<Summary>),
    NeedEnvironment,
    Ready {
        /// Legacy v5 advertisement, used only when capabilities are absent.
        #[serde(default)]
        supports_browser: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        capabilities: Option<Capabilities>,
        live: Vec<AppEventKind>,
        state: Box<AppState>,
        notice: Option<String>,
        slash: Vec<(String, String)>,
        seq: u64,
    },
    State {
        state: Box<AppState>,
        same_history: bool,
    },
    /// Replace only rows entering or leaving the reading window.
    HistoryPage {
        indices: Vec<usize>,
        history: std::sync::Arc<[crate::HistoryEntry]>,
        deferred: std::sync::Arc<[usize]>,
    },
    Event {
        seq: u64,
        event: AppEventKind,
    },
    Echo(crate::QueuedInput),
    Reply(Result<CommandResult, String>),
    Error(String),
    /// Sent only after the client opts in. Before Ready this rejects Open,
    /// afterwards it answers the one outstanding command.
    Rejected(oven_errors::Report),
    Browser(u64, crate::browser::BrowserAction),
    CancelBrowser(u64),
    Closed,
}

#[cfg(test)]
mod tests {
    use super::{Capabilities, Open, ProjectEnvironment, Update};
    use crate::{AgentError, AppEventKind, Code, Report, codec};
    use serde_json::json;

    #[test]
    fn optional_features_cannot_override_session_access() {
        for (caps, browser) in [
            (json!({"future":true, "environment":"native"}), false),
            (json!({"browser":true, "amnesia":false}), true),
        ] {
            let request = json!({"Session":{
                "root":"/tmp", "id":null, "amnesia":true,
                "environment":"read-only", "capabilities":caps
            }});
            let Open::Session {
                capabilities,
                access,
                ..
            } = serde_json::from_value(request).unwrap()
            else {
                panic!()
            };
            assert_eq!(capabilities, Some(Capabilities { browser }));
            assert!(access.amnesia);
            assert_eq!(access.environment, Some(ProjectEnvironment::ReadOnly));
        }
    }

    #[test]
    fn version_two_clients_can_omit_error_codes_and_capabilities() {
        let old = json!({"Session":{"root":"/tmp","id":null,"amnesia":false}});
        assert!(matches!(
            serde_json::from_value::<Open>(old).unwrap(),
            Open::Session {
                structured_errors: false,
                capabilities: None,
                ..
            }
        ));
        for json in [json!({"Error":"legacy"}), json!({"Reply":{"Err":"legacy"}})] {
            let update: Update = serde_json::from_value(json.clone()).unwrap();
            assert_eq!(serde_json::to_value(update).unwrap(), json);
        }
        let old = json!({"kind":"error","data":{"message":"request timeout"}});
        let AppEventKind::Error(report) = serde_json::from_value(old).unwrap() else {
            panic!()
        };
        assert_eq!(report.code(), Code::Unknown);
        assert!(report.diagnostic().is_none());
        let old: AgentError = serde_json::from_value(json!({"message":"legacy"})).unwrap();
        assert_eq!(old.code, Code::Unknown);
    }

    #[test]
    fn only_the_exact_legacy_key_rejection_recovers_a_missing_code() {
        let legacy = "API key rejected. Check the key, endpoint and provider permissions.";
        let error: AgentError = serde_json::from_value(json!({"message":legacy})).unwrap();
        assert_eq!(error.code, Code::CredentialRejected);
        assert!(Report::from(error).diagnostic().is_none());

        for (payload, expected) in [
            (
                json!({"message":format!("{legacy} private-value")}),
                Code::Unknown,
            ),
            (
                json!({"message":legacy,"code":"future_code"}),
                Code::Unknown,
            ),
            (
                json!({"message":legacy,"code":"service_busy"}),
                Code::ServiceBusy,
            ),
        ] {
            let error: AgentError = serde_json::from_value(payload).unwrap();
            assert_eq!(error.code, expected);
            assert!(!error.message.contains("private-value"));
        }
    }

    #[test]
    fn legacy_and_future_errors_drop_untrusted_details_without_losing_drafts() {
        for mut payload in [json!({}), json!({"code":"future_code"})] {
            payload["message"] = json!("authentication failed: private-value");
            let agent: AgentError = serde_json::from_value(payload.clone()).unwrap();
            assert_eq!(agent.code, Code::Unknown);
            assert!(!agent.message.contains("private-value"));
            for kind in ["error", "images_rejected"] {
                payload["text"] = json!("keep draft");
                payload["images"] = json!([]);
                let value = json!({"kind":kind, "data":payload});
                let event: AppEventKind = serde_json::from_value(value).unwrap();
                let report = match &event {
                    AppEventKind::ImagesRejected { report, text, .. } => {
                        assert_eq!(text, "keep draft");
                        report
                    }
                    AppEventKind::Error(report) => report,
                    _ => panic!(),
                };
                assert!(report.code().is_unknown());
                assert!(report.diagnostic().is_none());
                assert!(
                    !serde_json::to_string(&event)
                        .unwrap()
                        .contains("private-value")
                );
            }
        }
    }

    #[test]
    fn structured_events_keep_the_flat_v2_shape() {
        let event = AppEventKind::ImagesRejected {
            report: Report::new(Code::ImageFormat, "opaque"),
            images: vec![],
            text: "draft".into(),
        };
        let expected = json!({"kind":"images_rejected","data":{
            "message":"opaque","code":"image_format","images":[],"text":"draft"
        }});
        assert_eq!(serde_json::to_value(&event).unwrap(), expected);
        assert_eq!(
            serde_json::from_value::<AppEventKind>(expected).unwrap(),
            event
        );
    }

    #[test]
    fn a_command_rejection_round_trips_without_parsing_its_reason() {
        let report = Report::new(Code::SessionLocked, "arbitrary localized reason");
        let mut bytes = Vec::new();
        codec::encode_update(&mut bytes, Update::Rejected(report.clone())).unwrap();
        let Update::Rejected(got) = codec::decode_update(&bytes).unwrap() else {
            panic!()
        };
        assert_eq!(got, report);
    }
}
