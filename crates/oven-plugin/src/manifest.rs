use crate::Result;
use std::collections::BTreeSet;

pub const HOOKS: &[&str] = &[
    "session_start",
    "before_turn",
    "build_context",
    "before_tool_call",
    "after_tool_call",
    "before_step",
    "after_step",
    "before_finish",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub id: String,
    pub capabilities: BTreeSet<String>,
}

pub fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

impl Manifest {
    pub fn parse(source: &str) -> Result<Self> {
        let mut id = None;
        let mut api = None;
        let mut caps = None;
        for line in source.lines().map(str::trim).filter(|s| !s.is_empty()) {
            let Some(comment) = line.strip_prefix("//") else {
                break;
            };
            let Some(field) = comment.trim_start().strip_prefix('@') else {
                continue;
            };
            let (key, value) = field
                .split_once(char::is_whitespace)
                .ok_or_else(|| format!("missing value for @{field}"))?;
            let slot = match key {
                "plugin" => &mut id,
                "api" => &mut api,
                "capabilities" => &mut caps,
                _ => return Err(format!("unknown plugin field @{key}")),
            };
            if slot.replace(value.trim()).is_some() {
                return Err(format!("duplicate @{key}"));
            }
        }
        if api != Some("1") {
            return Err("expected @api 1".into());
        }
        let id = id
            .filter(|s| valid_name(s))
            .ok_or("invalid or missing @plugin")?;
        let mut capabilities = BTreeSet::new();
        for cap in caps
            .ok_or("missing @capabilities")?
            .split(',')
            .map(str::trim)
        {
            if !(HOOKS.contains(&cap)
                || matches!(
                    cap,
                    "command"
                        | "prompt"
                        | "notify"
                        | "tool"
                        | "call_tool"
                        | "fs"
                        | "search"
                        | "kv"
                        | "kv_global"
                        | "emit"
                        | "status"
                ))
            {
                return Err(format!("unknown capability {cap}"));
            }
            if !capabilities.insert(cap.to_string()) {
                return Err(format!("duplicate capability {cap}"));
            }
        }
        Ok(Self {
            id: id.into(),
            capabilities,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Manifest;

    #[test]
    fn declarations_end_before_code() {
        let header = "// @plugin review\n// @api 1\n// @capabilities command, prompt";
        assert_eq!(
            Manifest::parse(&format!("{header}\nerror('oops')\n// @plugin bad"))
                .unwrap()
                .id,
            "review"
        );
        for invalid in [
            "// @api 2",
            "// @capabilities fs",
            "// @plugin other",
            "// @unknown a",
        ] {
            assert!(Manifest::parse(&format!("{header}\n{invalid}")).is_err());
        }
        assert!(Manifest::parse(&header.replace("command", "fs, search")).is_ok());
        assert!(Manifest::parse(&header.replace("command", "process")).is_err());
        assert!(Manifest::parse(&header.replace("api 1", "api 2")).is_err());
    }
}
