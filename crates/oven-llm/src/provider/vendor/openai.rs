//! OpenAI 系：档位走 `reasoning_effort`（Completions）/ `reasoning.effort`
//! （Responses）。
use std::borrow::Cow;

use super::Dialect;
use super::capability::EffortSupport;
use crate::domain::ReasoningEffort;

/// OpenAI 系的推理方言。
pub const DIALECT: Dialect = Dialect::Level;

/// OpenAI 系模型支持的档位。
pub const CAPABILITIES: EffortSupport = EffortSupport::Levels(Cow::Borrowed(&[
    ReasoningEffort::Minimal,
    ReasoningEffort::Low,
    ReasoningEffort::Medium,
    ReasoningEffort::High,
]));

pub(super) fn support(id: &str) -> EffortSupport {
    use ReasoningEffort::{High, Low, Max, Medium, Off, XHigh};
    // Only strip a snapshot date. A different suffix can name another model.
    let id = id
        .get(..id.len().saturating_sub(11))
        .filter(|prefix| {
            let suffix = &id[prefix.len()..];
            suffix.len() == 11
                && suffix.bytes().enumerate().all(|(i, b)| {
                    if matches!(i, 0 | 5 | 8) {
                        b == b'-'
                    } else {
                        b.is_ascii_digit()
                    }
                })
        })
        .unwrap_or(id);
    let levels: &'static [_] = match id {
        "gpt-4o" | "gpt-4o-mini" | "gpt-4.1" | "gpt-4.1-mini" | "gpt-4.1-nano" => {
            return EffortSupport::Unsupported;
        }
        "gpt-5.1" => &[Off, Low, Medium, High],
        "gpt-5.2-pro" => &[Medium, High, XHigh],
        "gpt-5.3-codex" => &[Low, Medium, High, XHigh],
        "gpt-5.2" | "gpt-5.4" | "gpt-5.4-mini" | "gpt-5.5" => &[Off, Low, Medium, High, XHigh],
        "gpt-5.6-terra" => &[Off, Low, Medium, High, XHigh, Max],
        _ => return CAPABILITIES,
    };
    EffortSupport::Levels(Cow::Borrowed(levels))
}
