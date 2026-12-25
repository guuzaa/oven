//! Shared conversions for app, session, trace and attachment failures.
use crate::{AppError, config::ConfigError, session::SessionError, trace::TraceError};
use oven_errors::{Code, Report};
use oven_llm::ProviderError;
use oven_mem::MemoryError;
use oven_proto::AgentError;
use std::{error::Error, io};

pub fn report(error: &(dyn Error + 'static), fallback: Code) -> Report {
    let mut cause = Some(error);
    while let Some(e) = cause {
        if let Some(report) = e.downcast_ref::<Report>() {
            return report.clone();
        }
        if let Some(AppError::Reported(report)) = e.downcast_ref::<AppError>() {
            return report.clone();
        }
        if let Some(code) = classify(e, fallback) {
            if code == Code::CredentialRejected {
                return Report::new(code, "");
            }
            return Report::new(code, error.to_string());
        }
        cause = e.source();
    }
    Report::new(fallback, error.to_string())
}

fn classify(error: &(dyn Error + 'static), fallback: Code) -> Option<Code> {
    if let Some(provider) = error.downcast_ref::<ProviderError>() {
        return Some(AgentError::provider_code(provider));
    }
    if let Some(agent) = error.downcast_ref::<AgentError>() {
        return Some(agent.code);
    }
    let app = error.downcast_ref::<AppError>();
    match app {
        Some(AppError::ChannelClosed) => return Some(Code::ConnectionLost),
        Some(AppError::AgentBusy) => return Some(Code::AgentBusy),
        Some(AppError::Agent(e)) if !e.code.is_unknown() => return Some(e.code),
        _ => {}
    }
    let config = match app {
        Some(AppError::Config(e)) => Some(e),
        _ => error.downcast_ref::<ConfigError>(),
    };
    if let Some(e) = config {
        return Some(match e {
            ConfigError::Write(_, e) => Code::ConfigSaveFailed.for_io(e.kind()),
            ConfigError::Serialize(..) => Code::ConfigSaveFailed,
            _ => Code::InvalidConfig,
        });
    }
    let session = match app {
        Some(AppError::Session(e)) => Some(e),
        _ => error.downcast_ref::<SessionError>(),
    };
    if let Some(e) = session {
        return Some(match e {
            SessionError::Attachment(report) => report.code(),
            SessionError::Busy(_) | SessionError::ReadOnly => Code::SessionLocked,
            SessionError::InvalidBranch => Code::BranchMissing,
            SessionError::UnknownProject(_) => Code::ProjectUnknown,
            SessionError::UnsupportedFormat(..) => Code::UnsupportedRecord,
            SessionError::Parse(..) | SessionError::MissingMeta => Code::InvalidSession,
            SessionError::Io(_, e) => fallback.for_io(e.kind()),
            _ => fallback,
        });
    }
    let trace = match app {
        Some(AppError::Trace(e)) => Some(e),
        _ => error.downcast_ref::<TraceError>(),
    };
    if let Some(e) = trace {
        return Some(match e {
            TraceError::NewerFormat { .. } => Code::UnsupportedRecord,
            TraceError::Parse { .. } => Code::InvalidTrace,
            TraceError::Io { source, .. } => fallback.for_io(source.kind()),
            _ => fallback,
        });
    }
    if let Some(e) = error.downcast_ref::<MemoryError>() {
        return Some(match e {
            MemoryError::MissingDescription => Code::NoteNeedsSummary,
            MemoryError::DescriptionTooLong | MemoryError::Multiline => Code::NoteSummaryLimit,
            MemoryError::BodyTooLong => Code::NoteBodyLimit,
            MemoryError::NotFound { .. } | MemoryError::Conflict => Code::NoteChanged,
            _ => fallback,
        });
    }
    error
        .downcast_ref::<io::Error>()
        .map(|e| fallback.for_io(e.kind()))
}

#[cfg(test)]
mod tests {
    use super::{AppError, Code, SessionError, report};
    use crate::images;
    use oven_errors::{Recovery, Report};

    #[test]
    fn the_same_error_from_a_local_and_remote_session_has_the_same_recovery() {
        let local = AppError::Session(SessionError::ReadOnly);
        let remote = AppError::Reported(Report::new(Code::SessionLocked, "opaque reason"));
        for error in [local, remote] {
            let failure = report(&error, Code::RenameFailed);
            assert_eq!(failure.code(), Code::SessionLocked);
            assert_eq!(failure.code().recovery(), Recovery::CloseOtherSession);
        }
    }

    #[test]
    fn message_text_cannot_override_a_type_or_the_operation() {
        use crate::config::ConfigError;
        use std::io;
        for detail in [
            "request timeout",
            "read-only session",
            "cancelled",
            "diagnostic",
        ] {
            let unknown = AppError::Runtime(detail.into());
            assert_eq!(
                report(&unknown, Code::RenameFailed).code(),
                Code::RenameFailed
            );
            let config =
                ConfigError::Write("config.toml".into(), io::Error::other(detail.to_owned()));
            assert_eq!(
                report(&config, Code::RequestFailed).code(),
                Code::ConfigSaveFailed
            );
            let provider = oven_llm::ProviderError::Auth(detail.to_owned());
            let failure = report(&provider, Code::RequestFailed);
            assert_eq!(failure.code(), Code::CredentialRejected);
            assert!(failure.diagnostic().is_none());
        }
    }

    #[test]
    fn attachment_checks_cover_os_and_validation_errors() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(
            images::from_bytes(b"not an image").unwrap_err().code(),
            Code::ImageFormat
        );
        assert_eq!(
            images::from_rgba(80_000, 2, vec![]).unwrap_err().code(),
            Code::ImageDimensions
        );
        let missing = images::load_attachment(&root.path().join("missing.png")).unwrap_err();
        assert_eq!(missing.code(), Code::AttachmentMissing);
        assert_eq!(
            images::validate_attachments(&[]).unwrap_err().code(),
            Code::ImageCountLimit
        );
    }
}
