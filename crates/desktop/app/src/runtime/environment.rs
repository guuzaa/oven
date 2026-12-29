use std::{io, path::Path};

use oven_app::trust::{Environment, Grant};
use oven_host::GuardedRoot;

/// Revalidate the same choice on reconnect. A newly selected environment
/// belongs to a fresh opening, never to a queued or detached conversation.
#[derive(Clone)]
pub enum Access {
    Saved(Grant),
    Temporary(GuardedRoot),
    Sandbox,
}

impl Access {
    pub fn environment(&self, root: &Path) -> io::Result<Environment> {
        let requested = match self {
            Self::Saved(grant) if root == grant.path() => grant.decision()?,
            Self::Temporary(guard) if guard.still_at(root) => Some(Environment::ReadOnly),
            Self::Sandbox => Some(Environment::Sandbox),
            _ => None,
        };
        requested.ok_or_else(|| io::Error::other("project changed; open the project again"))
    }
}
