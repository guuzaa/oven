//! Resolve typed failures once, but choose the display language at render time.
use super::{Caption, Key};
use oven_errors::{Code, Report};
use std::io::{self, ErrorKind};

#[derive(Debug)]
pub struct Localized(pub Key);
impl std::fmt::Display for Localized {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.0)
    }
}
impl std::error::Error for Localized {}

pub fn caption(report: Report, fallback: Key) -> Caption {
    let key = match report.code() {
        Code::Unknown => fallback,
        code => code.into(),
    };
    match report.diagnostic() {
        Some(details) => Caption::Diagnostic(key, details.into()),
        None => key.into(),
    }
}

pub fn diagnostic(key: Key, message: impl Into<String>) -> Caption {
    caption(
        Report::new(key.error_code().unwrap_or_default(), message),
        key,
    )
}

pub fn describe(action: Key, error: impl Into<anyhow::Error>) -> Caption {
    let error = error.into();
    if let Some(Localized(key)) = error.downcast_ref::<Localized>() {
        if action == Key::FileSaveFailed && *key == Key::FileTooLarge {
            return Key::EditsTooLarge.into();
        }
        return match error.source() {
            Some(source) => caption(Report::new(Code::Unknown, source.to_string()), *key),
            None => (*key).into(),
        };
    }
    // Only the editor, export dialog and Git panel need these distinctions.
    let io_kind = error
        .chain()
        .find_map(|cause| cause.downcast_ref::<io::Error>())
        .map(io::Error::kind);
    let specific = match (action, io_kind) {
        (Key::ExportFailed, Some(ErrorKind::AlreadyExists)) => Some(Key::ExportExists),
        (Key::ExportFailed, Some(ErrorKind::NotFound | ErrorKind::NotADirectory)) => {
            Some(Key::ExportFolderMissing)
        }
        (Key::ExportFailed, Some(ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem)) => {
            Some(Key::ExportDenied)
        }
        (Key::PatchFailed, Some(ErrorKind::NotFound)) => Some(Key::GitMissing),
        _ if error.is::<tokio::time::error::Elapsed>() => Some(Key::OperationTimedOut),
        _ => None,
    };
    if let Some(key) = specific {
        return caption(Report::new(Code::Unknown, format!("{error:#}")), key);
    }
    let report = oven_app::errors::report(error.as_ref(), action.error_code().unwrap_or_default());
    if error.chain().nth(1).is_some() && report.diagnostic().is_some() {
        return caption(Report::new(report.code(), format!("{error:#}")), action);
    }
    caption(report, action)
}

pub fn attachment(message: &str) -> Caption {
    rejected_image(Code::Unknown, message)
}

pub fn rejected_image(code: Code, message: &str) -> Caption {
    let report = oven_app::errors::rejected_image(code, message);
    caption(report, Key::AttachmentFailed)
}

pub fn request(code: Code, message: &str) -> Caption {
    caption(Report::new(code, message), Key::RequestFailed)
}

#[cfg(test)]
mod tests {
    use super::{Caption, Code, ErrorKind, Key, Localized, describe, io, request};
    use crate::i18n::Locale;
    use oven_app::{AppError, session::SessionError, trace::TraceError};
    use oven_mem::MemoryError;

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
        let received = request(Code::SessionLocked, "opaque reason");
        for lang in Locale::ALL {
            assert_eq!(received.render(lang), Code::SessionLocked.text(lang.into()));
        }
        assert_eq!(received.details().as_deref(), Some("opaque reason"));
        assert_eq!(
            request(Code::CredentialRejected, "private-value"),
            Caption::Local(Key::CredentialRejected)
        );
        assert_eq!(
            request(Code::Unknown, "provider: authentication failed: secret"),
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
            assert_eq!(
                request(Code::Unknown, message),
                Caption::Diagnostic(key, message.into())
            );
        }
    }
}
