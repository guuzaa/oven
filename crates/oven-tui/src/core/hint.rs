//! The keys that apply right now, as the composer border states them.

use std::borrow::Cow;
use unicode_width::UnicodeWidthStr;

use super::esc::EscAction;

pub const IDLE: &str = "enter send · alt-enter newline · shift-tab mode";
pub const REWIND: &str = "enter send · alt-enter newline · shift-tab mode · esc ×2 rewind turn";
pub const VIEWER: &str = "enter ask · esc back · ↑↓ switch · pgup/pgdn scroll · x stop";
/// Arrows move a highlight. Enter is not live until one lands.
pub const STRIP_SELECT: &str = "↑↓ select";
pub const STRIP_SELECT_BUSY: &str = "↑↓ select · esc ×2 cancel";
pub const STRIP: &str = "↑↓ select · enter view";
pub const STRIP_BUSY: &str = "↑↓ select · enter view · esc ×2 cancel";
pub const STRIP_DONE: &str = "↑↓ select · enter view · esc close";
pub const BUSY: &str = "esc ×2 cancel · enter queue";
pub const QUEUED: &str = "esc ×2 edit last queued · enter queue";
pub const CANCEL_ARMED: &str = "esc again to cancel";
pub const ESC_ARMED: &str = "esc again to rewind turn";
pub const WITHDRAW: &str = "esc ×2 edit last queued";
pub const WITHDRAW_ARMED: &str = "esc again to edit last queued";
pub const ANSWER: &str = "enter send · esc back";

/// What an open overlay prompt states on the composer border.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prompt {
    /// The prompt names its own keys.
    Keys(&'static str),
    /// The prompt expects its answer typed into the composer, which therefore
    /// states the keys.
    Answer,
}

/// Whether the subagent strip is taking ↑↓ and Enter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strip {
    /// The strip is not taking keys.
    Off,
    /// Arrows move a highlight. Enter does nothing until one lands.
    Select,
    /// A row is highlighted, so Enter opens it. `settled` means nothing is
    /// still running and Esc is not doing something else, so the hint offers
    /// to hide the strip.
    Open { settled: bool },
}

/// The keys the composer border states, highest rank first: an open prompt,
/// an overlay, an armed `Esc`, the subagent strip, a busy turn, then idle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keys {
    pub overlay: Option<&'static str>,
    pub prompt: Option<Prompt>,
    pub action: EscAction,
    pub esc_armed: bool,
    pub strip: Strip,
}

impl Keys {
    pub fn resting(action: EscAction, esc_armed: bool, strip: Strip) -> Self {
        Self {
            overlay: None,
            prompt: None,
            action,
            esc_armed,
            strip,
        }
    }
}

pub fn composer(keys: Keys) -> Option<&'static str> {
    if let Some(prompt) = keys.prompt {
        return Some(match prompt {
            Prompt::Keys(hint) => hint,
            Prompt::Answer => ANSWER,
        });
    }
    if let Some(hint) = keys.overlay {
        return Some(hint);
    }
    if keys.esc_armed {
        return Some(match keys.action {
            EscAction::PopQueue(_) => WITHDRAW_ARMED,
            EscAction::Cancel => CANCEL_ARMED,
            _ => ESC_ARMED,
        });
    }
    Some(match (keys.strip, keys.action) {
        (Strip::Off, EscAction::Cancel) => BUSY,
        (Strip::Off, EscAction::Rewind) => REWIND,
        (Strip::Off, EscAction::PopQueue(_)) => QUEUED,
        (Strip::Off, _) => IDLE,
        (Strip::Select, EscAction::Cancel) => STRIP_SELECT_BUSY,
        (Strip::Select, EscAction::Rewind) => "↑↓ select · esc ×2 rewind turn",
        (Strip::Select, EscAction::PopQueue(_)) => "↑↓ select · esc ×2 edit last queued",
        (Strip::Select, _) => STRIP_SELECT,
        (Strip::Open { .. }, EscAction::Cancel) => STRIP_BUSY,
        (Strip::Open { .. }, EscAction::Rewind) => "↑↓ select · enter view · esc ×2 rewind turn",
        (Strip::Open { .. }, EscAction::PopQueue(_)) => {
            "↑↓ select · enter view · esc ×2 edit last queued"
        }
        (Strip::Open { settled: true }, _) => STRIP_DONE,
        (Strip::Open { .. }, _) => STRIP,
    })
}

// Keep whole key/action pairs. Retain the way out of a popup if it fits.
pub(crate) fn fit(hint: &str, width: usize) -> Cow<'_, str> {
    if hint.width() <= width {
        return Cow::Borrowed(hint);
    }
    if hint.starts_with("esc again ") {
        let compact = match hint {
            ESC_ARMED => "esc rewind",
            WITHDRAW_ARMED => "esc edit queue",
            CANCEL_ARMED => "esc cancel",
            _ => "esc again",
        };
        if compact.width() <= width {
            return Cow::Borrowed(compact);
        }
        return Cow::Borrowed(if width >= "esc again".width() {
            "esc again"
        } else {
            ""
        });
    }
    if hint.starts_with("y ") && width < "y approve · n reject".width() {
        return Cow::Borrowed(match width {
            12.. => "y yes · n no",
            3.. => "y/n",
            _ => "",
        });
    }
    let mut keys: Vec<_> = hint.split(" · ").collect();
    while keys.len() > 1 {
        let remove = if keys.last().is_some_and(|key| key.starts_with("esc ")) {
            keys.len() - 2
        } else {
            keys.len() - 1
        };
        keys.remove(remove);
        let shorter = keys.join(" · ");
        if shorter.width() <= width {
            return Cow::Owned(shorter);
        }
    }
    Cow::Borrowed(
        hint.split(" · ")
            .find(|key| key.width() <= width)
            .unwrap_or_default(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(busy: bool, esc_armed: bool, strip: Strip) -> Keys {
        Keys::resting(
            if busy {
                EscAction::Cancel
            } else {
                EscAction::Ignore
            },
            esc_armed,
            strip,
        )
    }

    #[test]
    fn compact_hints_keep_both_decisions_and_never_exceed_the_row() {
        let approval = "y approve · n reject · ctrl-c cancel";
        for width in 0..=60 {
            for hint in [approval, REWIND, ANSWER, WITHDRAW_ARMED, VIEWER] {
                assert!(fit(hint, width).width() <= width);
            }
        }
        assert_eq!(fit(approval, 16), "y yes · n no");
        assert_eq!(fit(ANSWER, 9), "esc back");
        assert_eq!(fit(WITHDRAW_ARMED, 12), "esc again");
        assert_eq!(fit(ESC_ARMED, 14), "esc rewind");
        assert_eq!(fit(BUSY, 15), "esc ×2 cancel");
        assert_eq!(fit(REWIND, 20), "esc ×2 rewind turn");
    }

    #[test]
    fn composer_hint_follows_focus_then_state() {
        assert_eq!(composer(keys(true, false, Strip::Off)), Some(BUSY));
        assert_eq!(composer(keys(false, false, Strip::Off)), Some(IDLE));
        assert_eq!(
            composer(keys(false, true, Strip::Open { settled: false })),
            Some(ESC_ARMED),
            "the armed Esc overrides the strip hint"
        );
        assert_eq!(
            composer(Keys {
                overlay: Some("tab fill"),
                ..keys(false, true, Strip::Open { settled: true })
            }),
            Some("tab fill")
        );
        assert_eq!(
            composer(keys(false, false, Strip::Select)),
            Some(STRIP_SELECT),
            "enter is not offered until a row is highlighted"
        );
        assert!(!STRIP_SELECT.contains("enter view"));
        assert_eq!(
            composer(keys(true, false, Strip::Select)),
            Some(STRIP_SELECT_BUSY)
        );
        assert_eq!(
            composer(keys(false, false, Strip::Open { settled: false })),
            Some(STRIP)
        );
        assert_eq!(
            composer(keys(true, false, Strip::Open { settled: true })),
            Some(STRIP_BUSY)
        );
        assert_eq!(
            composer(keys(false, false, Strip::Open { settled: true })),
            Some(STRIP_DONE)
        );
    }

    #[test]
    fn an_open_prompt_states_its_own_keys() {
        assert_eq!(
            composer(Keys {
                prompt: Some(Prompt::Keys("enter")),
                ..keys(false, true, Strip::Open { settled: true })
            }),
            Some("enter")
        );
        assert_eq!(
            composer(Keys {
                overlay: Some("tab fill"),
                prompt: Some(Prompt::Answer),
                ..keys(true, true, Strip::Open { settled: true })
            }),
            Some(ANSWER),
            "the composer answers for a typed answer, whatever else is open"
        );
    }
}
