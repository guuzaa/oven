use oven_proto::local::VERSION;
use std::fmt;

/// The local service cannot safely accept this client's session requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProtocolMismatch {
    pub found: u32,
    pub expected: u32,
    /// The server explicitly refused an idle shutdown.
    pub busy: bool,
}

impl ProtocolMismatch {
    pub(crate) fn new(found: u32, busy: bool) -> Self {
        Self {
            found,
            expected: VERSION,
            busy,
        }
    }
}

impl fmt::Display for ProtocolMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Detected incompatible Oven server protocol v{} (expected v{}). ",
            self.found, self.expected
        )?;
        if self.busy {
            f.write_str("The server is busy. Finish active tasks, close other clients and retry.")
        } else {
            f.write_str("Finish active tasks and quit all clients. Stop the service with its matching Oven version, then reopen with matching CLI and Desktop versions.")
        }
    }
}

impl std::error::Error for ProtocolMismatch {}
