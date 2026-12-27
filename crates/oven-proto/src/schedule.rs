//! Private local scheduler protocol. All instants are Unix seconds.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Timing {
    Once(i64),
    Minutes(u32),
    Daily { hour: u32, minute: u32 },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Task {
    pub name: String,
    pub root: PathBuf,
    pub prompt: String,
    pub timing: Timing,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Running,
    Completed,
    Failed(String),
    Cancelled,
    Interrupted,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Run {
    pub started: i64,
    pub session: Option<String>,
    pub outcome: Outcome,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Schedule {
    pub id: String,
    pub task: Task,
    pub next: Option<i64>,
    pub last: Option<Run>,
}

impl Schedule {
    pub fn running(&self) -> bool {
        self.last
            .as_ref()
            .is_some_and(|run| run.outcome == Outcome::Running)
    }
}

#[derive(Serialize, Deserialize)]
pub enum Operation {
    List,
    Save { id: Option<String>, task: Task },
    Enable(String, bool),
    Run(String),
    Delete(String),
    PauseWorkspace { root: PathBuf, enabled: Vec<String> },
}

pub type Response = Result<Vec<Schedule>, String>;
