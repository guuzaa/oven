//! The management exchange never opens a session or sends an environment.
//! Its version is independent of the permission-sensitive session greeting.
use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerActivity {
    /// All connections except the one asking for this snapshot.
    pub clients: usize,
    pub sessions: usize,
    pub running_schedules: usize,
}

impl ServerActivity {
    pub fn idle(&self) -> bool {
        self.clients == 0 && self.sessions == 0 && self.running_schedules == 0
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    StopIfIdle,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reply {
    Unsupported,
    Status {
        version: u32,
        protocol: u32,
        activity: ServerActivity,
        #[serde(default)]
        stop_if_idle: bool,
    },
    Busy,
    Stopped,
}
