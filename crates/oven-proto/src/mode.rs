//! The mode a turn runs in, and what it may do there.

use serde::{Deserialize, Serialize};

use crate::ToolPermission;

pub const PTC_TOOL: &str = "run_code";
pub const APPLY_EDITS: &str = "apply_edits";

/// What a tool may do while the turn runs in a given mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolAccess {
    Hidden,
    Allowed,
    RequiresApproval,
}

/// Inline labels keep mode snapshots Copy without interning user input forever.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModeName([u8; 32]);

/// The mode the conversation driver runs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum AgentMode {
    #[default]
    Agent,
    Ptc,
    Plan,
    Ask,
    Custom(ModeName),
}

impl TryFrom<String> for AgentMode {
    type Error = String;
    fn try_from(label: String) -> Result<Self, String> {
        match label.as_str() {
            "ptc" => Ok(Self::Ptc),
            "agent" => Ok(Self::Agent),
            "ask" => Ok(Self::Ask),
            "plan" => Ok(Self::Plan),
            name if (1..=32).contains(&name.len())
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) =>
            {
                let mut buf = [0; 32];
                buf[..name.len()].copy_from_slice(name.as_bytes());
                Ok(Self::Custom(ModeName(buf)))
            }
            _ => Err(format!("invalid mode name: {label}")),
        }
    }
}
impl From<AgentMode> for String {
    fn from(mode: AgentMode) -> Self {
        mode.label().to_owned()
    }
}

impl AgentMode {
    pub fn is_primary(self) -> bool {
        !matches!(self, Self::Ask | Self::Plan)
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::Agent => Self::Ptc,
            _ => Self::Agent,
        }
    }

    pub fn tool_access(self, permission: ToolPermission) -> ToolAccess {
        match self {
            Self::Agent | Self::Ptc | Self::Plan | Self::Custom(_) => ToolAccess::Allowed,
            Self::Ask => match permission {
                ToolPermission::Read => ToolAccess::Allowed,
                ToolPermission::Execute => ToolAccess::RequiresApproval,
                ToolPermission::Write | ToolPermission::External | ToolPermission::Delegate => {
                    ToolAccess::Hidden
                }
            },
        }
    }

    pub fn label(&self) -> &str {
        match self {
            Self::Agent => "agent",
            Self::Ptc => "ptc",
            Self::Plan => "plan",
            Self::Ask => "ask",
            Self::Custom(ModeName(bytes)) => std::str::from_utf8(bytes)
                .expect("ASCII mode")
                .trim_end_matches('\0'),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_default() {
        assert_eq!(AgentMode::default(), AgentMode::Agent);
    }

    #[test]
    fn toggle_cycles_all_modes() {
        assert_eq!(AgentMode::Agent.toggle(), AgentMode::Ptc);
        assert_eq!(AgentMode::Ptc.toggle(), AgentMode::Agent);
        assert_eq!(AgentMode::Ask.toggle(), AgentMode::Agent);
    }

    #[test]
    fn label_matches_mode() {
        assert_eq!(AgentMode::Agent.label(), "agent");
        assert_eq!(AgentMode::Plan.label(), "plan");
        assert_eq!(AgentMode::Ask.label(), "ask");
    }

    #[test]
    fn the_mode_survives_the_wire() {
        let json = serde_json::to_string(&AgentMode::Plan).unwrap();
        assert_eq!(json, "\"plan\"");
        assert_eq!(
            serde_json::from_str::<AgentMode>(&json).unwrap(),
            AgentMode::Plan
        );
    }
}
