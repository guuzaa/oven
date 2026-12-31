use super::*;

pub(in crate::desktop) fn key(name: &'static str) -> KeyDownEvent {
    KeyDownEvent {
        keystroke: Keystroke::parse(name).unwrap(),
        is_held: false,
        prefer_character_input: false,
    }
}

impl Desktop {
    pub(in crate::desktop) fn press_keys(
        &mut self,
        keys: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for name in keys.split_ascii_whitespace() {
            self.key(&key(name), w, cx);
        }
    }
}

pub(super) const UNDO: &str = if cfg!(target_os = "macos") {
    "cmd-z"
} else {
    "ctrl-z"
};
