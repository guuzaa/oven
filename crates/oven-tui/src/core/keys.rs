//! The keys the frontend reads on its own, before a widget sees them.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use oven_app::keybindings::{Chord, Keymap, Shortcut};

fn matches_key(chord: &Chord, key: KeyEvent) -> bool {
    let shift = key.code == KeyCode::BackTab || key.modifiers.contains(KeyModifiers::SHIFT);
    if shift != chord.shift
        || key.modifiers.contains(KeyModifiers::ALT) != chord.alt
        || key.modifiers.contains(KeyModifiers::CONTROL) != chord.ctrl
        || key
            .modifiers
            .intersects(KeyModifiers::SUPER | KeyModifiers::META | KeyModifiers::HYPER)
    {
        return false;
    }
    match key.code {
        KeyCode::Tab | KeyCode::BackTab => chord.key == "tab",
        KeyCode::Enter => chord.key == "enter",
        KeyCode::Char(c) => chord.key.len() == 1 && chord.key.starts_with(c.to_ascii_lowercase()),
        KeyCode::F(n) => {
            chord
                .key
                .strip_prefix('f')
                .and_then(|n| n.parse::<u8>().ok())
                == Some(n)
        }
        _ => false,
    }
}

pub(crate) fn action(map: &Keymap, key: KeyEvent) -> Option<Shortcut> {
    if key.modifiers.is_empty() && matches!(key.code, KeyCode::Char(_)) {
        return None;
    }
    Shortcut::for_client(map.client).find(|&a| map.keys(a).iter().any(|k| matches_key(k, key)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use oven_app::keybindings::Client;

    #[test]
    fn backtab_and_shift_tab_have_one_binding() {
        let map = Keymap::defaults(Client::Tui);
        for key in [
            KeyEvent::new(KeyCode::Tab, KeyModifiers::SHIFT),
            KeyEvent::new(KeyCode::BackTab, KeyModifiers::NONE),
        ] {
            assert_eq!(action(&map, key), Some(Shortcut::Mode));
        }
        assert_eq!(
            action(&map, KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)),
            None
        );
    }
}
