use crate::trust::hidden_label_char;
use oven_host::protected_component;
use oven_proto::WatchEvent;
use serde::Deserialize;
use std::{
    path::{Component, Path},
    time::Duration,
};

const MAX_SECONDS: u64 = 24 * 60 * 60;
const MAX_PATH: usize = 1024;
const USAGE: &str = "Use /watch change|create|remove <file>, /watch after 10m, /watch list or /watch stop <id|all>.";

#[derive(Debug)]
pub(super) enum Request {
    Start(Target, Duration),
    List,
    Stop(Option<u64>),
}

#[derive(Debug, Clone)]
pub(super) struct Target {
    pub event: WatchEvent,
    pub path: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Args {
    action: Option<String>,
    event: Option<WatchEvent>,
    path: Option<String>,
    seconds: Option<u64>,
    id: Option<u64>,
}

impl Args {
    fn parse(self) -> Result<Request, &'static str> {
        let has_target = self.event.is_some() || self.path.is_some() || self.seconds.is_some();
        match self.action.as_deref().unwrap_or("start") {
            "list" if !has_target && self.id.is_none() => return Ok(Request::List),
            "stop" if !has_target && self.id.is_some() => return Ok(Request::Stop(self.id)),
            "start" if self.id.is_none() => {}
            _ => return Err("watch: invalid action or arguments"),
        }
        let event = self.event.unwrap_or(WatchEvent::Change);
        if event == WatchEvent::After {
            if self.path.is_some() || self.seconds.is_none() {
                return Err("watch: after requires seconds and no path");
            }
        } else {
            let path = self
                .path
                .as_deref()
                .ok_or("watch: provide a workspace file")?;
            if path.is_empty()
                || path.len() > MAX_PATH
                || path.trim() != path
                || path.ends_with(['/', '\\'])
                || path.chars().any(hidden_label_char)
                || Path::new(path).file_name().is_none()
                || Path::new(path).components().any(|part| match part {
                    Component::Normal(name) => protected_component(name),
                    Component::CurDir => false,
                    _ => true,
                })
            {
                return Err("watch: expected an ordinary workspace-relative file");
            }
        }
        let seconds = self.seconds.unwrap_or(MAX_SECONDS);
        if !(1..=MAX_SECONDS).contains(&seconds) {
            return Err("watch: seconds must be between 1 and 86400");
        }
        Ok(Request::Start(
            Target {
                event,
                path: self.path,
            },
            Duration::from_secs(seconds),
        ))
    }
}

impl Request {
    pub fn model(args: &serde_json::Value) -> Result<Self, &'static str> {
        serde_json::from_value::<Args>(args.clone())
            .map_err(|_| "watch: invalid arguments")?
            .parse()
    }

    pub fn slash(args: &str) -> Result<Self, &'static str> {
        let args = args.trim();
        let (verb, rest) = args.split_once(char::is_whitespace).unwrap_or((args, ""));
        let rest = rest.trim();
        let mut input = Args::default();
        match verb {
            "" | "list" if rest.is_empty() => return Ok(Self::List),
            "list" => return Err(USAGE),
            "stop" => {
                return Ok(Self::Stop(if rest == "all" {
                    None
                } else {
                    Some(rest.trim_start_matches('#').parse().map_err(|_| USAGE)?)
                }));
            }
            "after" => {
                let (value, unit) = match rest.as_bytes().last() {
                    Some(b'h') => (&rest[..rest.len() - 1], 3600),
                    Some(b'm') => (&rest[..rest.len() - 1], 60),
                    Some(b's') => (&rest[..rest.len() - 1], 1),
                    _ => (rest, 1),
                };
                input.event = Some(WatchEvent::After);
                input.seconds = Some(
                    value
                        .parse::<u64>()
                        .ok()
                        .and_then(|v| v.checked_mul(unit))
                        .ok_or(USAGE)?,
                );
            }
            _ => {
                let (event, path) = match verb {
                    "create" => (WatchEvent::Create, rest),
                    "remove" => (WatchEvent::Remove, rest),
                    "change" => (WatchEvent::Change, rest),
                    _ => (WatchEvent::Change, args),
                };
                if path.is_empty() {
                    return Err(USAGE);
                }
                input.event = Some(event);
                input.path = Some(path.to_owned());
            }
        }
        input.parse()
    }
}

#[cfg(test)]
mod tests {
    use super::Request;
    use oven_proto::WatchEvent;
    use serde_json::json;

    #[test]
    fn manual_and_model_watches_share_safe_paths_and_limits() {
        for path in [
            ".env",
            "sub/.git/config",
            "x/../secret",
            "/tmp/a",
            "a\\b:c",
            "foo/",
            "file\nname",
            "x\u{202e}txt",
        ] {
            assert!(Request::slash(&format!("change {path}")).is_err(), "{path}");
            assert!(Request::model(&json!({"path":path})).is_err(), "{path}");
        }
        for text in [
            "after 25h",
            "after 0",
            "after -1",
            "after 1.2h",
            "after 9999999999999999999h",
            "stop",
            "create",
        ] {
            assert!(Request::slash(text).is_err(), "{text}");
        }
        for args in [
            json!({"action":"stop"}),
            json!({"event":"after"}),
            json!({"event":"after", "seconds":1, "path":"x"}),
            json!({"path":"x","command":"ls"}),
            json!({"action":"list", "path":"x"}),
        ] {
            assert!(Request::model(&args).is_err(), "{args}");
        }
        let Request::Start(target, timeout) = Request::slash("after 15m").unwrap() else {
            panic!()
        };
        assert_eq!(target.event, WatchEvent::After);
        assert_eq!(timeout.as_secs(), 900);
        let Request::Start(target, _) = Request::slash("create a file.txt").unwrap() else {
            panic!()
        };
        assert_eq!(target.path.as_deref(), Some("a file.txt"));
    }
}
