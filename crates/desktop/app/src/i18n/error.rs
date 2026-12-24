//! Resolve typed failures once, but choose the display language at render time.
use super::{Caption, Key};
use oven_app::{
    AgentError, AppError, config::ConfigError, images, session::SessionError, trace::TraceError,
};
use oven_mem::MemoryError;
use std::io::{self, ErrorKind};

#[derive(Debug)]
pub struct Localized(pub Key);
impl std::fmt::Display for Localized {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.0)
    }
}
impl std::error::Error for Localized {}

pub fn describe(action: Key, error: impl Into<anyhow::Error>) -> Caption {
    let error = error.into();
    if let Some(Localized(key)) = error.downcast_ref::<Localized>() {
        if action == Key::FileSaveFailed && *key == Key::FileTooLarge {
            return Key::EditsTooLarge.into();
        }
        return match error.source() {
            Some(source) => Caption::Diagnostic(*key, source.to_string().into()),
            None => (*key).into(),
        };
    }
    let app = error.downcast_ref::<AppError>();
    if let Some(AppError::Agent(_) | AppError::Provider(_) | AppError::Runtime(_)) = app {
        return request(&error.to_string());
    }
    let session = match app {
        Some(AppError::Session(e)) => Some(e),
        _ => error.downcast_ref::<SessionError>(),
    };
    let trace = match app {
        Some(AppError::Trace(e)) => Some(e),
        _ => error.downcast_ref::<TraceError>(),
    };
    let key = if let Some(e) = session {
        match e {
            SessionError::Busy(_) | SessionError::ReadOnly => Key::SessionLocked,
            SessionError::InvalidBranch => Key::BranchMissing,
            SessionError::UnknownProject(_) => Key::ProjectUnknown,
            SessionError::UnsupportedFormat(..) => Key::UnsupportedRecord,
            SessionError::Parse(..) | SessionError::MissingMeta => Key::InvalidSession,
            SessionError::Io(_, e) => io_key(action, e.kind()),
            _ => action,
        }
    } else if let Some(e) = trace {
        match e {
            TraceError::NewerFormat { .. } => Key::UnsupportedRecord,
            TraceError::Parse { .. } => Key::InvalidTrace,
            TraceError::Io { source, .. } => io_key(action, source.kind()),
            _ => action,
        }
    } else if matches!(app, Some(AppError::Config(_))) || error.is::<ConfigError>() {
        Key::InvalidConfig
    } else if let Some(e) = error.downcast_ref::<MemoryError>() {
        match e {
            MemoryError::MissingDescription => Key::NoteNeedsSummary,
            MemoryError::DescriptionTooLong | MemoryError::Multiline => Key::NoteSummaryLimit,
            MemoryError::BodyTooLong => Key::NoteBodyLimit,
            MemoryError::NotFound { .. } | MemoryError::Conflict => Key::NoteChanged,
            _ => action,
        }
    } else if let Some(e) = error
        .chain()
        .find_map(|cause| cause.downcast_ref::<io::Error>())
    {
        io_key(action, e.kind())
    } else if matches!(app, Some(AppError::ChannelClosed)) {
        Key::ConnectionLost
    } else if error.is::<tokio::time::error::Elapsed>() {
        Key::OperationTimedOut
    } else {
        // Session startup errors can cross the client boundary as plain text.
        let text = error.to_string();
        if action == Key::SessionOpenFailed
            && (text.starts_with("parse config ") || text.starts_with("read config "))
        {
            Key::InvalidConfig
        } else {
            action
        }
    };
    Caption::Diagnostic(key, format!("{error:#}").into())
}

fn io_key(action: Key, kind: ErrorKind) -> Key {
    match kind {
        ErrorKind::NotFound | ErrorKind::NotADirectory => match action {
            Key::FileOpenFailed | Key::NoteImportFailed => Key::FileMissing,
            Key::AttachmentFailed => Key::AttachmentMissing,
            Key::FolderOpenFailed => Key::FolderMissing,
            Key::FileSaveFailed => Key::OriginalMissing,
            Key::ExportFailed => Key::ExportFolderMissing,
            Key::PatchFailed => Key::GitMissing,
            _ => action,
        },
        ErrorKind::AlreadyExists if action == Key::ExportFailed => Key::ExportExists,
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => match action {
            Key::FileSaveFailed => Key::SaveDenied,
            Key::ExportFailed => Key::ExportDenied,
            Key::FolderOpenFailed => Key::FolderDenied,
            Key::FileOpenFailed | Key::NoteImportFailed | Key::AttachmentFailed => Key::ReadDenied,
            _ => Key::AccessDenied,
        },
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Key::StorageFull,
        ErrorKind::TimedOut => Key::OperationTimedOut,
        _ => action,
    }
}

pub fn attachment(message: &str) -> Caption {
    match message {
        images::COUNT_LIMIT => Key::ImageCountLimit,
        images::SIZE_LIMIT => Key::ImageSizeLimit,
        images::TOTAL_LIMIT => Key::ImageTotalLimit,
        images::DIMENSION_LIMIT => Key::ImageDimensions,
        images::UNSUPPORTED_FORMAT | images::ANIMATED_PNG => Key::ImageFormat,
        _ => return Caption::Diagnostic(Key::AttachmentFailed, message.into()),
    }
    .into()
}

// The event stream carries provider errors as strings. Only match known prefixes,
// and never include a rejected credential or authentication body in diagnostics.
pub fn request(message: &str) -> Caption {
    let detail = message.strip_prefix("agent error: ").unwrap_or(message);
    let detail = detail.strip_prefix("provider: ").unwrap_or(detail);
    let key = if detail == AgentError::API_KEY_REJECTED
        || detail.starts_with("authentication failed:")
        || detail.starts_with("API key rejected:")
    {
        return Key::CredentialRejected.into();
    } else if detail.starts_with("Message too long.") {
        Key::MessageTooLong
    } else if detail.starts_with("Oven connection lost:") || detail == "app channel closed" {
        Key::ConnectionLost
    } else if detail.starts_with("session is read-only.")
        || detail.contains(
            "is already open for writing. Close it in the other window or terminal first.",
        )
    {
        Key::SessionLocked
    } else if detail.starts_with("rate limited:") || detail.starts_with("api error (5") {
        Key::ServiceBusy
    } else if detail.starts_with("request timeout") || detail.starts_with("request timed out") {
        Key::RequestTimeout
    } else if detail.starts_with("transport error:") {
        Key::ServiceUnreachable
    } else if detail.starts_with("no provider registered")
        || detail.ends_with("is not available; run /setup to configure that provider")
    {
        Key::ModelUnavailable
    } else {
        Key::RequestFailed
    };
    Caption::Diagnostic(key, message.into())
}

#[cfg(test)]
mod tests {
    use super::{
        AppError, Caption, ErrorKind, Key, Localized, MemoryError, SessionError, TraceError,
        describe, io, request,
    };
    use crate::i18n::Locale;

    #[test]
    fn io_recovery_depends_on_the_operation_and_preserves_the_cause() {
        for (action, kind, expected) in [
            (Key::FileOpenFailed, ErrorKind::NotFound, Key::FileMissing),
            (
                Key::FolderOpenFailed,
                ErrorKind::NotFound,
                Key::FolderMissing,
            ),
            (
                Key::FileSaveFailed,
                ErrorKind::NotFound,
                Key::OriginalMissing,
            ),
            (
                Key::AttachmentFailed,
                ErrorKind::NotFound,
                Key::AttachmentMissing,
            ),
            (
                Key::FileOpenFailed,
                ErrorKind::PermissionDenied,
                Key::ReadDenied,
            ),
            (
                Key::FileSaveFailed,
                ErrorKind::PermissionDenied,
                Key::SaveDenied,
            ),
            (
                Key::FileSaveFailed,
                ErrorKind::StorageFull,
                Key::StorageFull,
            ),
            (
                Key::ExportFailed,
                ErrorKind::AlreadyExists,
                Key::ExportExists,
            ),
            (
                Key::PatchFailed,
                ErrorKind::TimedOut,
                Key::OperationTimedOut,
            ),
            (Key::HistoryFailed, ErrorKind::Other, Key::HistoryFailed),
        ] {
            let error =
                anyhow::Error::new(io::Error::new(kind, "raw diagnostic")).context("operation");
            let caption = describe(action, error);
            assert_eq!(
                caption.details().as_deref(),
                Some("operation: raw diagnostic")
            );
            for lang in [Locale::Zh, Locale::En, Locale::Ja, Locale::Ko] {
                assert_eq!(caption.render(lang), lang.get(expected));
            }
        }
    }

    #[test]
    fn domain_errors_survive_wrapping() {
        assert_eq!(
            describe(Key::RenameFailed, Localized(Key::NoStore)),
            Caption::Local(Key::NoStore)
        );
        for (error, key) in [
            (
                anyhow::Error::new(AppError::Session(SessionError::Busy("id".into()))),
                Key::SessionLocked,
            ),
            (SessionError::InvalidBranch.into(), Key::BranchMissing),
            (MemoryError::BodyTooLong.into(), Key::NoteBodyLimit),
            (
                TraceError::NewerFormat {
                    path: "test".into(),
                    version: 99,
                }
                .into(),
                Key::UnsupportedRecord,
            ),
        ] {
            assert_eq!(
                describe(Key::RequestFailed, error).render(Locale::Zh),
                Locale::Zh.get(key)
            );
        }
    }

    #[test]
    fn wire_errors_keep_diagnostics_except_for_credentials() {
        assert_eq!(
            request("provider: authentication failed: secret"),
            Caption::Local(Key::CredentialRejected)
        );
        for (message, key) in [
            ("Oven connection lost: closed", Key::ConnectionLost),
            (
                "agent error: provider: rate limited: retry later",
                Key::ServiceBusy,
            ),
            ("provider: transport error: down", Key::ServiceUnreachable),
            (
                "Message too long. Estimated input is 30 tokens",
                Key::MessageTooLong,
            ),
            ("unrecognized", Key::RequestFailed),
        ] {
            assert_eq!(request(message), Caption::Diagnostic(key, message.into()));
        }
    }
}
