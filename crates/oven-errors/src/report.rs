use crate::Code;
use serde::{Deserialize, Serialize};
use std::{error::Error, fmt, io::ErrorKind};

/// Fixed wire value shared with servers that predate structured error codes.
pub const CREDENTIAL_REJECTED: &str =
    "API key rejected. Check the key, endpoint and provider permissions.";

/// Construct a report with an explicit classification. Ordinary diagnostics
/// cannot be converted to reports implicitly.
///
/// ```compile_fail
/// let _: oven_errors::Report = "request timeout".into();
/// ```
///
/// ```compile_fail
/// let _: oven_errors::Report = String::from("request timeout").into();
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Incoming")]
pub struct Report {
    #[serde(skip_serializing_if = "Code::is_unknown")]
    code: Code,
    message: String,
}

#[derive(Deserialize)]
struct Incoming {
    code: Option<Code>,
    message: String,
}

impl From<Incoming> for Report {
    fn from(value: Incoming) -> Self {
        // Older servers replaced the entire authentication body with this constant.
        let code = match value.code {
            Some(code) => code,
            None if value.message == CREDENTIAL_REJECTED => Code::CredentialRejected,
            None => Code::Unknown,
        };
        Self::from_wire(code, value.message)
    }
}

impl Report {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        let message = message.into();
        let message = if code == Code::CredentialRejected {
            CREDENTIAL_REJECTED.to_owned()
        } else if sensitive(&message) {
            String::new()
        } else {
            message
        };
        Self { code, message }
    }

    /// Unclassified remote text may include the entire provider response.
    pub fn from_wire(code: Code, message: impl Into<String>) -> Self {
        if code.is_unknown() {
            return Self::unclassified();
        }
        Self::new(code, message)
    }

    pub fn unclassified() -> Self {
        Self {
            code: Code::Unknown,
            message: String::new(),
        }
    }

    pub fn code(&self) -> Code {
        self.code
    }

    pub fn diagnostic(&self) -> Option<&str> {
        (!matches!(
            self.code,
            Code::CredentialRejected
                | Code::ImageCountLimit
                | Code::ImageSizeLimit
                | Code::ImageTotalLimit
                | Code::ImageDimensions
                | Code::ImageFormat
                | Code::VisionUnavailable
        ) && !self.message.is_empty())
        .then_some(self.message.as_str())
    }

    pub fn into_parts(self) -> (Code, String) {
        (self.code, self.message)
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.message.is_empty() {
            return f.write_str(self.code.text(crate::Language::En));
        }
        f.write_str(&self.message)
    }
}
impl Error for Report {}

// Drop the entire diagnostic when a known secret field is present. Masking
// individual values is unsafe for quoted, multiline and percent-encoded input.
fn sensitive(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    [
        "[redacted]",
        "authentication failed:",
        "api key rejected:",
        "authorization:",
        "bearer ",
        "api_key=",
        "api_key =",
        "api-key:",
        "x-api-key",
        "\"api_key\"",
        "\"apikey\"",
        "\"access_token\"",
        "access_token=",
        "password=",
        "password =",
        "token=",
        "\"password\"",
        "\"token\"",
        "secret_key=",
        "client_secret=",
        "api-key=",
        "apikey=",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
        || lower
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .any(|word| word.starts_with("sk-"))
}

impl Code {
    pub fn is_unknown(&self) -> bool {
        *self == Self::Unknown
    }

    /// Preserve the operation when the OS cannot identify a more useful cause.
    pub fn for_io(self, kind: ErrorKind) -> Self {
        match kind {
            ErrorKind::NotFound | ErrorKind::NotADirectory => match self {
                Self::FileOpenFailed | Self::NoteImportFailed => Self::FileMissing,
                Self::AttachmentFailed => Self::AttachmentMissing,
                Self::FolderOpenFailed => Self::FolderMissing,
                Self::FileSaveFailed => Self::OriginalMissing,
                _ => self,
            },
            ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => match self {
                Self::FileSaveFailed => Self::SaveDenied,
                Self::FolderOpenFailed => Self::FolderDenied,
                Self::FileOpenFailed | Self::NoteImportFailed | Self::AttachmentFailed => {
                    Self::ReadDenied
                }
                _ => Self::AccessDenied,
            },
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Self::StorageFull,
            ErrorKind::TimedOut => Self::OperationTimedOut,
            _ => self,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Code, Report};
    use crate::{Language, Recovery};
    use serde_json::json;

    #[test]
    fn codes_are_stable_and_messages_can_change_independently() {
        let report = Report::new(Code::ConnectionLost, "opaque transport notice");
        let encoded = serde_json::to_value(&report).unwrap();
        assert_eq!(encoded["code"], "connection_lost");
        assert_eq!(serde_json::from_value::<Report>(encoded).unwrap(), report);
        assert_eq!(report.code().recovery(), Recovery::ReviewResults);
        assert_eq!(Code::ServiceBusy.recovery(), Recovery::RetryLater);
        assert_eq!(
            Code::CredentialRejected.recovery(),
            Recovery::CheckCredentials
        );
        assert_eq!(Code::OriginalMissing.recovery(), Recovery::PreserveEdits);
        assert_eq!(
            Code::FileMissing.text(Language::Zh),
            "找不到文件，请检查文件是否已移动或删除"
        );
        let future =
            serde_json::from_value::<Report>(json!({"code":"future", "message":"unknown detail"}))
                .unwrap();
        assert_eq!(future.code(), Code::Unknown);
        assert!(future.diagnostic().is_none());
    }

    #[test]
    fn redact_before_serializing_and_after_decoding_untrusted_diagnostics() {
        for message in [
            "provider: authentication failed: private-value",
            "Authorization: Bearer private-value",
            "api_key = 'private-value'",
            "https://example.invalid/?access_token=private-value",
            r#"{"api_key":"private-value"}"#,
            "invalid sk-private-value",
        ] {
            let report = Report::new(Code::Unknown, message);
            assert!(report.diagnostic().is_none());
            assert!(
                !serde_json::to_string(&report)
                    .unwrap()
                    .contains("private-value")
            );
            assert!(!format!("{report:?}").contains("private-value"));
        }
        let reported = serde_json::from_value::<Report>(
            json!({"code":"credential_rejected","message":"private-value"}),
        )
        .unwrap();
        assert!(reported.diagnostic().is_none());
        assert!(!reported.to_string().contains("private-value"));
        assert_eq!(
            Report::new(Code::Unknown, "task-123").diagnostic(),
            Some("task-123")
        );
    }
}
