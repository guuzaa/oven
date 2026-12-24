//! The failure a turn reports.

use std::fmt;

use oven_errors::{Code, Report};
use oven_llm::ProviderError;
use serde::{Deserialize, Serialize};

pub const MAX_ITERS_EXCEEDED: &str = "agent loop exceeded max iterations";
const CANCELLED: &str = "cancelled";

/// A turn failed, and the frontend is told why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentError {
    pub message: String,
    #[serde(default, skip_serializing_if = "Code::is_unknown")]
    pub code: Code,
}

impl fmt::Display for AgentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "agent error: {}", self.message)
    }
}

impl std::error::Error for AgentError {}

impl AgentError {
    pub const API_KEY_REJECTED: &str = oven_errors::CREDENTIAL_REJECTED;

    pub fn new(message: impl Into<String>) -> Self {
        Self::with_code(Code::Unknown, message)
    }

    pub fn with_code(code: Code, message: impl Into<String>) -> Self {
        let (code, message) = Report::new(code, message).into_parts();
        Self { code, message }
    }

    pub fn cancelled() -> Self {
        Self::new(CANCELLED)
    }

    pub fn max_iters_exceeded() -> Self {
        Self::new(MAX_ITERS_EXCEEDED)
    }

    pub fn is_cancelled(&self) -> bool {
        self.message == CANCELLED
    }
}

impl From<String> for AgentError {
    fn from(message: String) -> Self {
        Self::new(message)
    }
}

impl From<&str> for AgentError {
    fn from(message: &str) -> Self {
        Self::new(message)
    }
}

impl From<ProviderError> for AgentError {
    fn from(err: ProviderError) -> Self {
        let code = match &err {
            ProviderError::Auth(_)
            | ProviderError::Api {
                status: 401 | 403, ..
            } => Code::CredentialRejected,
            ProviderError::UnknownModel(_)
            | ProviderError::NoProviderRegistered
            | ProviderError::InvalidProviderConfig(_) => Code::ModelUnavailable,
            ProviderError::RateLimit { .. }
            | ProviderError::Api {
                status: 429 | 500..=599,
                ..
            } => Code::ServiceBusy,
            ProviderError::Transport(e) if e.is_timeout() => Code::RequestTimeout,
            ProviderError::Transport(_) => Code::ServiceUnreachable,
            _ => Code::RequestFailed,
        };
        let message = match &err {
            ProviderError::Auth(_) => Self::API_KEY_REJECTED.to_owned(),
            ProviderError::UnknownModel(model) => {
                format!("model '{model}' is not available; run /setup to configure that provider")
            }
            ProviderError::NoProviderRegistered => "no provider registered; run /setup".to_string(),
            _ => format!("provider: {err}"),
        };
        Self::with_code(code, message)
    }
}

impl From<oven_llm::StreamCollectorError> for AgentError {
    fn from(err: oven_llm::StreamCollectorError) -> Self {
        Self::new(format!("stream: {err}"))
    }
}

impl From<serde_json::Error> for AgentError {
    fn from(err: serde_json::Error) -> Self {
        Self::new(format!("json: {err}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_codes_survive_the_wire_without_authentication_bodies() {
        let limited = AgentError::from(ProviderError::RateLimit {
            retry_after_ms: None,
            body: "later".into(),
        });
        assert_eq!(limited.code, Code::ServiceBusy);
        let encoded = serde_json::to_string(&limited).unwrap();
        assert!(encoded.contains("service_busy"));
        assert_eq!(
            serde_json::from_str::<AgentError>(&encoded).unwrap(),
            limited
        );
        let auth = AgentError::from(ProviderError::Auth("private-value".into()));
        assert_eq!(auth.code, Code::CredentialRejected);
        assert!(
            !serde_json::to_string(&auth)
                .unwrap()
                .contains("private-value")
        );
    }

    #[test]
    fn a_cancelled_error_says_so() {
        assert!(AgentError::cancelled().is_cancelled());
        assert!(!AgentError::new("boom").is_cancelled());
    }

    #[test]
    fn the_error_survives_the_wire() {
        let error = AgentError::new("boom");
        let json = serde_json::to_string(&error).unwrap();
        assert_eq!(json, r#"{"message":"boom"}"#);
        assert_eq!(serde_json::from_str::<AgentError>(&json).unwrap(), error);
    }

    #[test]
    fn a_provider_failure_keeps_the_reason_it_failed_for() {
        let error = AgentError::from(ProviderError::Stream(
            oven_llm::StreamCollectorError::Stream("stream ended before the model finished".into()),
        ));

        assert_eq!(
            error.message,
            "provider: stream protocol error: stream ended before the model finished"
        );
    }

    #[test]
    fn a_rejected_request_keeps_the_reason_it_was_rejected() {
        let error = AgentError::from(ProviderError::InvalidRequest(
            oven_llm::ValidationError::MaxTokensExceeded {
                requested: 100,
                max: 50,
            },
        ));

        assert_eq!(
            error.message,
            "provider: invalid request: max_tokens 100 exceeds model's max_output_tokens 50"
        );
    }
}
