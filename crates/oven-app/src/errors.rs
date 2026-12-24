//! Shared conversions for app, session, trace and attachment failures.
use crate::{AppError, config::ConfigError, images, session::SessionError, trace::TraceError};
use oven_errors::{Code, Report};
use oven_mem::MemoryError;
use std::{error::Error, io};

pub fn rejected_image(code: Code, message: &str) -> Report {
    if code.is_unknown() {
        attachment(message)
    } else {
        Report::new(code, message)
    }
}

pub fn attachment(message: &str) -> Report {
    let code = match message {
        images::COUNT_LIMIT => Code::ImageCountLimit,
        images::SIZE_LIMIT => Code::ImageSizeLimit,
        images::TOTAL_LIMIT => Code::ImageTotalLimit,
        images::DIMENSION_LIMIT => Code::ImageDimensions,
        images::UNSUPPORTED_FORMAT | images::ANIMATED_PNG => Code::ImageFormat,
        "This model does not support images. Select a vision model." => Code::VisionUnavailable,
        _ => match Code::legacy(message) {
            Code::Unknown => Code::AttachmentFailed,
            code => code,
        },
    };
    Report::new(code, message)
}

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
            return Report::new(code, error.to_string());
        }
        cause = e.source();
    }
    let message = error.to_string();
    let code = match Code::legacy(&message) {
        Code::Unknown => fallback,
        code => code,
    };
    Report::new(code, message)
}

fn classify(error: &(dyn Error + 'static), fallback: Code) -> Option<Code> {
    let app = error.downcast_ref::<AppError>();
    match app {
        Some(AppError::ChannelClosed) => return Some(Code::ConnectionLost),
        Some(AppError::AgentBusy) => return Some(Code::AgentBusy),
        Some(AppError::Config(_)) => return Some(Code::InvalidConfig),
        Some(AppError::Agent(e)) if !e.code.is_unknown() => return Some(e.code),
        _ => {}
    }
    let session = match app {
        Some(AppError::Session(e)) => Some(e),
        _ => error.downcast_ref::<SessionError>(),
    };
    if let Some(e) = session {
        return Some(match e {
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
    if error.is::<ConfigError>() {
        return Some(Code::InvalidConfig);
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
    use super::{AppError, Code, SessionError, attachment, images, report};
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
    fn attachment_checks_cover_os_and_legacy_errors() {
        let root = tempfile::tempdir().unwrap();
        let missing = images::load_attachment(&root.path().join("missing.png")).unwrap_err();
        assert_eq!(missing.code(), Code::AttachmentMissing);
        assert_eq!(
            images::validate_attachments(&[]).unwrap_err(),
            attachment(images::COUNT_LIMIT)
        );
        assert_eq!(attachment("Message too long.").code(), Code::MessageTooLong);
    }
}
