use thiserror::Error;

use crate::model::{MAX_BODY, MAX_DESCRIPTION, MAX_ID, MemoryId, MemoryScope};

pub const EMPTY_ID: &str = "memory id is empty";
pub const LEADING_DASH: &str = "memory id must not start with '-'";
pub const ID_TOO_LONG: &str = "memory id exceeds MAX_ID";
pub const INVALID_ID: &str = "memory id must contain lowercase slugs separated by /";
pub const MISSING_FRONTMATTER: &str = "memory file is missing frontmatter";
pub const MISSING_KIND: &str = "memory frontmatter is missing kind";
pub const UNKNOWN_KIND: &str = "unknown memory kind";
pub const EXPECTED_KINDS: &str = "fact or preference";
pub const MISSING_DESCRIPTION: &str = "memory description is missing or empty";
pub const INVALID_FRONTMATTER: &str = "memory frontmatter is not valid yaml";
pub const NOT_FOUND: &str = "memory not found";
pub const USER_SCOPE_UNAVAILABLE: &str = "user memory scope is unavailable";
pub const DESCRIPTION_TOO_LONG: &str = "memory description exceeds MAX_DESCRIPTION";
pub const BODY_TOO_LONG: &str = "memory body exceeds MAX_BODY";

pub const RENDER_FAILED: &str = "memory frontmatter could not be rendered";

#[derive(Debug, Error, PartialEq, Eq)]
pub enum MemoryError {
    #[error("index and log are reserved OKF names")]
    ReservedId,
    #[error("invalid stale_after: expected YYYY-MM-DD or RFC 3339")]
    InvalidDeadline,
    #[error("replacement must be a different stable memory in the same scope")]
    InvalidReplacement,
    #[error("{EMPTY_ID}")]
    EmptyId,
    #[error("{LEADING_DASH}")]
    LeadingDash,
    #[error("{ID_TOO_LONG} ({MAX_ID})")]
    IdTooLong,
    #[error("{INVALID_ID}")]
    InvalidId,
    #[error("{MISSING_FRONTMATTER}")]
    MissingFrontmatter,
    #[error("{MISSING_KIND}")]
    MissingKind,
    #[error("{UNKNOWN_KIND} '{kind}'; expected {EXPECTED_KINDS}")]
    UnknownKind { kind: String },
    #[error("{MISSING_DESCRIPTION}")]
    MissingDescription,
    #[error("{INVALID_FRONTMATTER}")]
    InvalidFrontmatter,
    #[error("{NOT_FOUND}: {scope}/{id}")]
    NotFound { scope: MemoryScope, id: MemoryId },
    #[error("{USER_SCOPE_UNAVAILABLE}")]
    UserScopeUnavailable,
    #[error("{DESCRIPTION_TOO_LONG} ({MAX_DESCRIPTION})")]
    DescriptionTooLong,
    #[error("{BODY_TOO_LONG} ({MAX_BODY})")]
    BodyTooLong,
    #[error("memory description must be one line")]
    Multiline,
    #[error("memory already exists or was forgotten in this session")]
    Conflict,
    #[error("{RENDER_FAILED}: {message}")]
    Render { message: String },
    #[error("{message}")]
    Io { message: String },
}
