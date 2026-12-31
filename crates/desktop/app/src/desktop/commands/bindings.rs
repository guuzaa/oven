use super::*;
use oven_app::keybindings::{Chord, Client, Keymap as UserMap, Shortcut as S};
use std::sync::LazyLock;

pub(crate) struct Bindings(pub UserMap);
impl Global for Bindings {}

pub(crate) fn current(cx: &App) -> &UserMap {
    static DEFAULT: LazyLock<UserMap> = LazyLock::new(|| UserMap::defaults(Client::Desktop));
    cx.try_global::<Bindings>()
        .map_or_else(|| &*DEFAULT, |b| &b.0)
}

pub(crate) fn pressed(cx: &App, k: &Keystroke, s: S) -> bool {
    let m = k.modifiers;
    current(cx).keys(s).iter().any(|c| {
        c.key == k.key
            && c.ctrl == m.control
            && c.command == m.platform
            && c.alt == m.alt
            && c.shift == m.shift
    })
}

pub(in crate::desktop) fn notice_key_available(cx: &App) -> bool {
    let key = Chord::parse(Client::Desktop, "F6").unwrap();
    let map = current(cx);
    !S::ALL.iter().any(|&action| map.keys(action).contains(&key))
}

pub(in crate::desktop) fn shortcut_text(key: &str, m: Modifiers, separator: char) -> String {
    let mut text = String::new();
    for (on, prefix) in [
        (m.platform, "cmd"),
        (m.control, "ctrl"),
        (m.alt, "alt"),
        (m.shift, "shift"),
    ] {
        if on {
            text.push_str(prefix);
            text.push(separator);
        }
    }
    text.push_str(key);
    text
}

fn gpui_key(c: &Chord) -> String {
    let modifiers = Modifiers {
        platform: c.command,
        control: c.ctrl,
        alt: c.alt,
        shift: c.shift,
        ..Default::default()
    };
    shortcut_text(&c.key, modifiers, '-')
}

pub(crate) fn apply(map: UserMap, cx: &mut App) -> Result<(), String> {
    let actions = [
        (S::Settings, Settings.boxed_clone()),
        (S::Open, OpenFolder.boxed_clone()),
        (S::New, NewSession.boxed_clone()),
        (S::Close, Close.boxed_clone()),
        (S::Reveal, Reveal.boxed_clone()),
        (S::Find, Find.boxed_clone()),
        (S::Sidebar, Sidebar.boxed_clone()),
        (S::Workbench, ToggleWorkbench.boxed_clone()),
        (S::Usage, Usage.boxed_clone()),
        (S::Model, Model.boxed_clone()),
        (S::Attach, Attach.boxed_clone()),
        (S::FullScreen, FullScreen.boxed_clone()),
        (S::Help, Link::Docs.boxed_clone()),
        (S::Pin, Pin.boxed_clone()),
        (S::Terminal, Terminal.boxed_clone()),
        (S::Rename, Rename.boxed_clone()),
        (S::Bold, DraftBold.boxed_clone()),
        (S::Italic, DraftItalic.boxed_clone()),
        (S::Code, DraftCode.boxed_clone()),
    ];
    let mut bindings: Vec<_> = cx
        .key_bindings()
        .borrow()
        .bindings()
        .filter(|b| {
            !actions
                .iter()
                .any(|(_, a)| b.action().partial_eq(a.as_ref()))
        })
        .cloned()
        .collect();
    let selection = KeyBindingContextPredicate::Identifier("DraftSelection".into());
    for (s, action) in actions {
        let context = matches!(s, S::Bold | S::Italic | S::Code).then(|| selection.clone().into());
        for key in map.keys(s).iter().rev() {
            bindings.push(
                KeyBinding::load(
                    &gpui_key(key),
                    action.boxed_clone(),
                    context.clone(),
                    false,
                    None,
                    cx,
                )
                .map_err(|_| key.to_string())?,
            );
        }
    }
    cx.clear_key_bindings();
    cx.bind_keys(bindings);
    cx.set_global(Bindings(map));
    cx.refresh_windows();
    Ok(())
}
