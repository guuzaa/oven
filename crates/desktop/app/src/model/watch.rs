//! Only the owner's fixed, path-free outcomes become transcript notices.
use super::{Block, BlockKind};
use crate::i18n::{Key, Locale};

const SEPARATOR: &str = " · ";

fn parts(text: &str) -> Option<(u64, &str)> {
    let (number, status) = text.strip_prefix("Watch #")?.split_once(SEPARATOR)?;
    let id = number.parse::<u64>().ok()?;
    (id > 0 && number.bytes().all(|b| b.is_ascii_digit())).then_some((id, status))
}

pub(crate) fn manual_result(text: &str, last_id: Option<u64>) -> bool {
    let Some((id, rest)) = parts(text) else {
        return false;
    };
    let status = rest.split(SEPARATOR).next().unwrap_or_default();
    Some(id) == last_id
        && !text.contains('\n')
        && (outcome(status).is_some() || status.starts_with("watch: "))
}

fn outcome(status: &str) -> Option<Key> {
    Some(match status {
        "changed" => Key::WatchChanged,
        "created" => Key::WatchCreated,
        "removed" => Key::WatchRemoved,
        "timer elapsed" => Key::WatchElapsed,
        "timed out" => Key::WatchTimeout,
        "watch: file unavailable or outside the workspace boundary" => Key::WatchUnavailable,
        "watch: project access changed" => Key::ProjectStop,
        _ => return None,
    })
}

impl Block {
    pub(super) fn watch_notice(text: &str) -> Option<Self> {
        let (id, status) = parts(text)?;
        Some(Self::new(BlockKind::Watch(id, outcome(status)?), text))
    }
}

pub(crate) fn label(lang: Locale, id: u64, key: Key) -> String {
    format!("#{id}{SEPARATOR}{}", lang.get(key))
}

fn notification_line(lang: Locale, line: &str) -> Option<String> {
    if line == "No active watches. Use /watch change <file> or /watch after 10m." {
        return Some(lang.get(Key::WatchEmpty).to_owned());
    }
    if let Some(n) = line
        .strip_prefix("Stopped ")
        .and_then(|s| s.strip_suffix(" watches"))
    {
        let count = n.parse::<usize>().ok()?;
        return Some(
            lang.get(Key::WatchesStopped)
                .replace("{}", &count.to_string()),
        );
    }
    let (id, rest) = parts(line)?;
    let (status, payload) = rest.split_once(SEPARATOR).unwrap_or((rest, ""));
    let key = match status {
        "starting" => Key::WatchStarting,
        "stopped" => Key::WatchStopped,
        "watch: file already exists" => Key::WatchExists,
        "watch: file does not exist" => Key::WatchMissing,
        "Change" => Key::WatchChange,
        "Create" => Key::WatchCreate,
        "Remove" => Key::WatchRemove,
        "After" => Key::WatchAfter,
        _ => outcome(status)?,
    };
    let mut text = label(lang, id, key);
    if !payload.is_empty() {
        text.push_str(SEPARATOR);
        if let Some((path, time)) = payload.rsplit_once(SEPARATOR)
            && let Some(seconds) = time.strip_suffix("s left")
            && seconds.parse::<u64>().is_ok()
            && matches!(status, "Change" | "Create" | "Remove" | "After")
        {
            if status != "After" {
                text.push_str(path);
                text.push_str(SEPARATOR);
            }
            text.push_str(&lang.get(Key::WatchRemaining).replace("{}", seconds));
        } else {
            text.push_str(payload);
        }
    }
    Some(text)
}

pub(crate) fn notification(lang: Locale, text: &str) -> Option<String> {
    let mut lines = text.lines();
    let mut message = notification_line(lang, lines.next()?)?;
    for line in lines {
        message.push('\n');
        message.push_str(&notification_line(lang, line)?);
    }
    Some(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_complete_path_free_watch_events_become_clock_rows() {
        for raw in [
            "Watch #1 · created · notes.md",
            "Watch #1 · starting",
            "Watch #2 · arbitrary text",
            "Watch #x · removed",
        ] {
            assert!(Block::watch_notice(raw).is_none());
        }
        let row = Block::watch_notice("Watch #12 · changed").unwrap();
        assert_eq!(row.kind, BlockKind::Watch(12, Key::WatchChanged));
    }

    #[test]
    fn watch_lists_retain_the_entire_path_and_localize_the_deadline() {
        let text = "Watch #1 · Create · new · report.txt · 17s left\nWatch #2 · timer elapsed";
        for lang in Locale::ALL {
            let view = notification(lang, text).unwrap();
            assert!(view.contains("new · report.txt"));
            assert!(view.contains("17"));
            assert!(view.ends_with(lang.get(Key::WatchElapsed)));
        }
        assert!(notification(Locale::En, "Watch #1 · changed\nSome unrelated text").is_none());
    }
}
