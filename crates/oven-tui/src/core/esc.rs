//! The overloaded `Esc` key: which action the screen is offering, and whether
//! it waits for a second press.

use oven_app::InputId;
use std::time::Duration;

/// `Esc` only acts when it is pressed twice inside this window, so a stray
/// press cannot cancel a turn or rewind the transcript.
pub const ESC_CONFIRM_WINDOW: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EscAction {
    PopQueue(InputId),
    CloseViewer,
    Cancel,
    Rewind,
    Ignore,
}

impl EscAction {
    /// Whether the action happens on the first press. Everything that throws
    /// work away waits for a second one; leaving a subagent's transcript
    /// throws nothing away — the view is still there to reopen — and a screen
    /// that ignores the first `Esc` reads as one you are stuck on.
    pub fn acts_immediately(&self) -> bool {
        matches!(self, Self::CloseViewer)
    }

    pub fn new(
        queued: Option<InputId>,
        focused: bool,
        busy: bool,
        rewinding: bool,
        can_rewind: bool,
    ) -> Self {
        if let Some(id) = queued {
            return EscAction::PopQueue(id);
        }
        if focused {
            return EscAction::CloseViewer;
        }
        if busy {
            return EscAction::Cancel;
        }
        if rewinding {
            return EscAction::Ignore;
        }
        if can_rewind {
            return EscAction::Rewind;
        }
        EscAction::Ignore
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn esc_action_priority_queue_then_viewer_then_cancel_then_rewind() {
        use EscAction::{Cancel, CloseViewer, Ignore, PopQueue, Rewind};
        let id = InputId(1);
        for (queued, focused, busy, rewinding, can_rewind, expected) in [
            (Some(id), true, true, false, true, PopQueue(id)),
            (Some(id), true, true, true, false, PopQueue(id)),
            (None, true, true, false, true, CloseViewer),
            (None, false, true, false, true, Cancel),
            (None, false, false, true, true, Ignore),
            (None, false, false, false, true, Rewind),
            (None, false, false, false, false, Ignore),
        ] {
            assert_eq!(
                EscAction::new(queued, focused, busy, rewinding, can_rewind),
                expected,
                "{queued:?}, focused={focused}, busy={busy}, rewinding={rewinding}, can_rewind={can_rewind}"
            );
        }
    }

    #[test]
    fn only_leaving_a_view_acts_on_the_first_press() {
        assert!(EscAction::CloseViewer.acts_immediately());
        for action in [
            EscAction::PopQueue(InputId(1)),
            EscAction::Cancel,
            EscAction::Rewind,
            EscAction::Ignore,
        ] {
            assert!(
                !action.acts_immediately(),
                "{action:?} throws work away and must be confirmed"
            );
        }
    }
}
