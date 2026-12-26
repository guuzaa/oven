use super::{Desktop, Field, Key, Locale, runtime};
use crate::desktop::{commands::bindings, keyboard};
use gpui::{App, Context, Entity, Keystroke, ScrollHandle, Subscription, Window};
use oven_app::keybindings::{self, Chord, Client, Keymap, Shortcut as S};

pub(in crate::desktop) fn group(id: S) -> Key {
    match id {
        S::Settings
        | S::Find
        | S::Sidebar
        | S::Workbench
        | S::Usage
        | S::FullScreen
        | S::Close
        | S::Help => Key::SettingsApp,
        S::Open
        | S::Reveal
        | S::New
        | S::Model
        | S::NextTab
        | S::PrevTab
        | S::Rename
        | S::Pin
        | S::Terminal
        | S::Mode
        | S::Earlier
        | S::Newer
        | S::Summary
        | S::Plugin => Key::ShortcutNavigation,
        _ => Key::ShortcutEditing,
    }
}

pub(in crate::desktop) fn label(id: S, lang: Locale) -> String {
    let key = match id {
        S::Settings => Key::Preferences,
        S::Open => Key::Open,
        S::Reveal => {
            if cfg!(windows) {
                Key::MenuExplorer
            } else {
                Key::MenuFinder
            }
        }
        S::New => Key::New,
        S::Find => Key::Search,
        S::Sidebar => Key::ShortcutSidebar,
        S::Workbench => Key::Workbench,
        S::Usage => Key::TraceUsage,
        S::Model => Key::Models,
        S::Attach => Key::AddAttachment,
        S::FullScreen => Key::MenuFull,
        S::Close => Key::MenuClose,
        S::Help => Key::MenuDocs,
        S::Save => Key::NoteSave,
        S::CompactSend | S::ExpandedSend | S::TuiSend => Key::Send,
        S::CompactBreak | S::ExpandedBreak | S::TuiBreak => Key::ShortcutNewline,
        S::Bold => Key::Bold,
        S::Italic => Key::Italic,
        S::Code => Key::InlineCode,
        S::Strike => Key::Strikethrough,
        S::Ordered => Key::OrderedList,
        S::Bullet => Key::BulletList,
        S::Task => Key::TaskList,
        S::NextTab => Key::ShortcutNext,
        S::PrevTab => Key::ShortcutPrevious,
        S::Rename => Key::RenameSession,
        S::Pin => Key::PinSession,
        S::Terminal => Key::MenuTerminal,
        S::Mode => Key::ShortcutMode,
        S::PasteImage => Key::ShortcutPaste,
        S::Preview => Key::ShortcutPreview,
        S::Earlier => Key::EarlierMessages,
        S::Newer => Key::NewerMessages,
        S::Summary => Key::ShortcutSummary,
        S::Plugin => Key::ShortcutPlugin,
    };
    let scope = match id {
        S::CompactSend | S::CompactBreak => Some(Key::ShortcutCompact),
        S::ExpandedSend | S::ExpandedBreak => Some(Key::ShortcutExpanded),
        S::NextTab | S::PrevTab => Some(Key::Workbench),
        S::Bold | S::Italic | S::Code | S::Strike => Some(Key::ShortcutSelection),
        _ => None,
    };
    scope.map_or_else(
        || lang.get(key).to_owned(),
        |scope| format!("{} · {}", lang.get(key), lang.get(scope)),
    )
}

pub(in crate::desktop) struct Change {
    pub action: Option<S>,
    pub next: Keymap,
    pub conflict: Option<S>,
    pub swap: Option<Keymap>,
    pub link: bool,
}

pub(in crate::desktop) struct Editor {
    pub map: Keymap,
    pub defaults: Keymap,
    pub undo: Option<Keymap>,
    pub search: Entity<Field>,
    recorded_search: Option<Chord>,
    pub modified: bool,
    pub scroll: ScrollHandle,
    pub capture: Option<(Subscription, Subscription)>,
    pub target: Option<(S, usize)>,
    pub change: Option<Change>,
    pub busy: bool,
    pub status: Option<Key>,
    pub error: Option<keybindings::KeymapError>,
    pub recovery: bool,
    pub selected: Option<S>,
}

impl Editor {
    fn new(client: Client, cx: &mut Context<Desktop>) -> Self {
        let search = Field::new(Key::ShortcutSearch, false, cx);
        let mut previous = String::new();
        cx.observe(&search, move |s, field, cx| {
            if let Some(editor) = &mut s.preferences.shortcuts
                && editor.search == field
                && previous != field.read(cx).text
            {
                previous.clone_from(&field.read(cx).text);
                editor.selected = None;
                if editor
                    .recorded_search
                    .as_ref()
                    .is_some_and(|key| key.label() != field.read(cx).text)
                {
                    editor.recorded_search = None;
                }
                editor.scroll.scroll_to_item(0);
                cx.notify();
            }
        })
        .detach();
        let defaults = Keymap::defaults(client);
        let (map, error) = match Keymap::load(client) {
            Ok(map) => (map, None),
            Err(e) => (defaults.clone(), Some(e)),
        };
        Self {
            map,
            defaults,
            undo: None,
            search,
            recorded_search: None,
            modified: false,
            scroll: ScrollHandle::new(),
            capture: None,
            target: None,
            change: None,
            busy: false,
            status: None,
            error,
            recovery: false,
            selected: None,
        }
    }

    pub fn rows(&self, lang: Locale, cx: &App) -> Vec<S> {
        let query = self.search.read(cx).text.to_lowercase().replace(' ', "");
        // A complete chord such as Ctrl+S must not match Ctrl+Shift+B.
        let typed = Chord::parse(self.map.client, &query.replace('⌘', "cmd"))
            .filter(|_| query.contains('+') || query.starts_with('f') && query.len() > 1);
        let exact = self
            .recorded_search
            .as_ref()
            .filter(|key| key.label() == self.search.read(cx).text)
            .or(typed.as_ref());
        let mut rows: Vec<_> = S::for_client(self.map.client)
            .filter(|&id| {
                if self.modified && self.map.keys(id) == self.defaults.keys(id) {
                    return false;
                }
                if let Some(key) = exact {
                    return self.map.keys(id).contains(key);
                }
                query.is_empty()
                    || label(id, lang)
                        .to_lowercase()
                        .replace(' ', "")
                        .contains(&query)
                    || id.id().contains(&query)
                    || self.map.keys(id).iter().any(|k| {
                        k.label().to_lowercase().contains(&query) || k.to_string().contains(&query)
                    })
            })
            .collect();
        rows.sort_by_key(|&id| match group(id) {
            Key::SettingsApp => 0,
            Key::ShortcutNavigation => 1,
            _ => 2,
        });
        rows
    }

    pub fn dialog_open(&self) -> bool {
        self.capture.is_some() || self.change.is_some()
    }

    pub fn cancel(&mut self) {
        self.recovery = false;
        self.capture = None;
        self.target = None;
        self.change = None;
        self.status = None;
    }

    pub fn propose(&mut self, id: Option<S>, next: Keymap) {
        self.cancel();
        if next == self.map {
            return;
        }
        self.change = Some(Change {
            action: id,
            next,
            conflict: None,
            swap: None,
            link: false,
        });
    }

    fn capture_input(&mut self, k: &Keystroke, cx: &mut Context<Desktop>) {
        if k.key == "escape" {
            self.cancel();
            return;
        }
        let Some(key) = recorded(self.map.client, k) else {
            self.status = Some(Key::ShortcutInvalid);
            return;
        };
        if let Some((id, slot)) = self.target {
            self.assign(id, slot, key);
        } else {
            self.search.update(cx, |f, cx| f.set(key.label(), cx));
            self.recorded_search = Some(key);
            self.cancel();
        }
    }

    pub fn reset(&mut self, id: Option<S>) {
        let Some(id) = id else {
            return self.propose(None, self.defaults.clone());
        };
        let mut next = self.map.clone();
        let keys = self.defaults.keys(id);
        next.set(id, keys.to_vec());
        let mut conflict = None;
        for other in S::for_client(next.client).filter(|&a| a != id && a.overlaps(id)) {
            let mut rest = next.keys(other).to_vec();
            rest.retain(|key| !keys.contains(key));
            if rest != next.keys(other) {
                next.set(other, rest);
                conflict = Some(other);
            }
        }
        self.propose(Some(id), next);
        if let Some(change) = &mut self.change {
            change.conflict = conflict;
        }
    }

    pub fn remove(&mut self, id: S, slot: usize) {
        let mut next = self.map.clone();
        let mut keys = next.keys(id).to_vec();
        keys.remove(slot);
        next.set(id, keys);
        self.propose(Some(id), next);
    }

    fn assign(&mut self, id: S, slot: usize, key: Chord) {
        let mut keys = self.map.keys(id).to_vec();
        if keys.get(slot) == Some(&key) {
            self.cancel();
            return;
        }
        if !id.accepts(&key) || keys.contains(&key) || slot > keys.len() {
            self.status = Some(Key::ShortcutInvalid);
            return;
        }
        let previous = keys.get(slot).cloned();
        if slot == keys.len() {
            keys.push(key.clone());
        } else {
            keys[slot] = key.clone();
        }
        let mut next = self.map.clone();
        next.set(id, keys);
        let conflicts: Vec<_> = S::for_client(next.client)
            .filter(|&other| id != other && id.overlaps(other) && next.keys(other).contains(&key))
            .collect();
        let mut swap = None;
        for &other in &conflicts {
            let mut rest = next.keys(other).to_vec();
            let index = rest.iter().position(|k| k == &key).unwrap();
            rest.remove(index);
            next.set(other, rest.clone());
            if conflicts.len() == 1
                && let Some(old) = previous.clone()
            {
                rest.insert(index, old);
                let mut exchanged = next.clone();
                exchanged.set(other, rest);
                if exchanged.validate().is_ok() {
                    swap = Some(exchanged);
                }
            }
        }
        let link = id == S::CompactSend
            && previous.is_some_and(|k| k.to_string() == "enter")
            && conflicts.is_empty();
        // Keep the original slot available for another take until the dialog closes.
        self.capture = None;
        self.status = None;
        self.change = Some(Change {
            action: Some(id),
            next,
            conflict: conflicts.first().copied(),
            swap,
            link,
        });
    }

    pub fn link_enter(&mut self) {
        if let Some(change) = &mut self.change
            && change.link
        {
            let mut keys = change.next.keys(S::CompactBreak).to_vec();
            keys.insert(0, self.defaults.keys(S::CompactSend)[0].clone());
            change.next.set(S::CompactBreak, keys);
            change.link = false;
        }
    }
}

fn recorded(client: Client, k: &Keystroke) -> Option<Chord> {
    let m = k.modifiers;
    let mut text = String::new();
    for (on, prefix) in [
        (m.platform, "cmd+"),
        (m.control, "ctrl+"),
        (m.alt, "alt+"),
        (m.shift, "shift+"),
    ] {
        if on {
            text.push_str(prefix);
        }
    }
    text.push_str(&k.key);
    Chord::parse(client, &text)
}

impl Desktop {
    pub(in crate::desktop) fn open_shortcuts(&mut self, client: Client, cx: &mut Context<Self>) {
        if self.preferences.shortcuts.as_ref().is_some_and(|e| e.busy) {
            return;
        }
        let mut editor = Editor::new(client, cx);
        if client == Client::Desktop
            && editor.error.is_none()
            && &editor.map != bindings::current(cx)
        {
            editor.error = bindings::apply(editor.map.clone(), cx)
                .err()
                .map(keybindings::KeymapError::Invalid);
            self.bar = None;
        }
        self.preferences.shortcuts = Some(editor);
        self.refocus = true;
        cx.notify();
    }

    pub(in crate::desktop) fn edit_shortcuts(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Editor),
    ) {
        if let Some(editor) = &mut self.preferences.shortcuts
            && !editor.busy
        {
            let was_open = editor.dialog_open();
            edit(editor);
            self.refocus |= was_open != editor.dialog_open();
            cx.notify();
        }
    }

    pub(in crate::desktop) fn undo_shortcuts(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.preferences.shortcuts
            && let Some(old) = editor.undo.clone()
        {
            editor.propose(None, old);
            self.save_shortcuts(false, cx);
        }
    }

    pub(in crate::desktop) fn record_shortcut(
        &mut self,
        target: Option<(S, usize)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(e) = &mut self.preferences.shortcuts else {
            return;
        };
        if e.busy || e.error.is_some() {
            return;
        }
        e.cancel();
        e.target = target;
        self.refocus = false;
        self.focus.focus(w, cx);
        let window = w.window_handle();
        let view = cx.weak_entity();
        let capture = cx.intercept_keystrokes(move |event, w, cx| {
            if w.window_handle() != window {
                return;
            }
            let k = &event.keystroke;
            let _ = view.update(cx, |s, cx| {
                let Some(editor) = s
                    .preferences
                    .shortcuts
                    .as_mut()
                    .filter(|e| e.capture.is_some())
                else {
                    return;
                };
                cx.stop_propagation();
                w.prevent_default();
                if matches!(
                    k.key.as_str(),
                    "shift" | "control" | "alt" | "platform" | "function"
                ) {
                    return;
                }
                editor.capture_input(k, cx);
                s.refocus |= !editor.dialog_open();
                cx.notify();
            });
        });
        let active = cx.observe_window_activation(w, |s, w, cx| {
            if !w.is_window_active()
                && let Some(editor) = &mut s.preferences.shortcuts
                && editor.capture.is_some()
            {
                editor.cancel();
                s.refocus = true;
                cx.notify();
            }
        });
        e.capture = Some((capture, active));
        cx.notify();
    }

    pub(in crate::desktop) fn shortcut_key(
        &mut self,
        k: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(e) = &mut self.preferences.shortcuts else {
            return;
        };
        if e.search.read(cx).composing() || e.busy {
            return;
        }
        match k.key.as_str() {
            "escape" if e.dialog_open() || e.recovery => {
                e.cancel();
                self.refocus = true;
            }
            "escape"
                if e.search.read(cx).focus.is_focused(w) && !e.search.read(cx).text.is_empty() =>
            {
                e.search
                    .update(cx, |field, cx| field.set(String::new(), cx));
            }
            "escape" => self.navigate_back(cx),
            "enter" if e.change.is_some() => self.save_shortcuts(false, cx),
            "up" | "down" | "tab" if e.change.is_none() => {
                let rows = e.rows(self.lang, cx);
                let current = rows.iter().position(|&id| Some(id) == e.selected);
                if let Some(i) = keyboard::next_index(rows.len(), current, keyboard::backwards(k)) {
                    e.selected = Some(rows[i]);
                    e.scroll.scroll_to_item(i);
                }
            }
            "enter" if e.error.is_none() => {
                if let Some(id) = e
                    .selected
                    .or_else(|| e.rows(self.lang, cx).first().copied())
                {
                    self.record_shortcut(Some((id, 0)), w, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(in crate::desktop) fn recover_shortcuts(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self
            .preferences
            .shortcuts
            .as_mut()
            .filter(|e| e.recovery && !e.busy)
        else {
            return;
        };
        let client = editor.map.client;
        editor.busy = true;
        cx.notify();
        let job = self.workers.background(async move {
            tokio::task::spawn_blocking(move || {
                let path = keybindings::path().ok_or(Key::ConfigFailed)?;
                runtime::settings::shortcuts::recover(&path, client)
            })
            .await
            .unwrap_or(Err(Key::ConfigFailed))
        });
        Self::on_config(job, cx, move |s, result, cx| {
            let Some(editor) = &mut s.preferences.shortcuts else {
                return;
            };
            editor.busy = false;
            match result {
                Ok(both) => {
                    if both && client != Client::Desktop {
                        let _ = bindings::apply(Keymap::defaults(Client::Desktop), cx);
                        s.bar = None;
                    }
                    s.open_shortcuts(client, cx)
                }
                Err(error) => editor.status = Some(error),
            }
        });
    }

    pub(in crate::desktop) fn save_shortcuts(&mut self, swap: bool, cx: &mut Context<Self>) {
        let Some(e) = &mut self.preferences.shortcuts else {
            return;
        };
        let Some(change) = &e.change else { return };
        if e.busy || e.error.is_some() {
            return;
        }
        let next = if swap {
            change.swap.as_ref().unwrap_or(&change.next)
        } else {
            &change.next
        }
        .clone();
        if next.validate().is_err() {
            e.status = Some(Key::ShortcutInvalid);
            cx.notify();
            return;
        }
        let old = e.map.clone();
        let prior = old.clone();
        let requested = next.clone();
        e.busy = true;
        e.status = None;
        cx.notify();
        let job = self.workers.background(async move {
            tokio::task::spawn_blocking(move || {
                let path = keybindings::path().ok_or(Key::ConfigFailed)?;
                runtime::settings::shortcuts::save(&path, &old, &next)
            })
            .await
            .unwrap_or(Err(Key::ConfigFailed))
        });
        Self::on_config(job, cx, move |s, result, cx| {
            let Some(editor) = &mut s.preferences.shortcuts else {
                return;
            };
            editor.busy = false;
            match result {
                Ok(map) => {
                    if map.client == Client::Desktop {
                        editor.error = bindings::apply(map.clone(), cx)
                            .err()
                            .map(keybindings::KeymapError::Invalid);
                        s.bar = None;
                    }
                    let mut undo = map.clone();
                    for id in
                        S::for_client(map.client).filter(|&id| prior.keys(id) != requested.keys(id))
                    {
                        undo.set(id, prior.keys(id).to_vec());
                    }
                    editor.undo = Some(undo);
                    editor.map = map;
                    s.refocus |= s.preferences.open
                        && s.preferences.section == Some(super::Section::Keybindings)
                        && editor.dialog_open();
                    editor.cancel();
                    editor.status = Some(Key::ShortcutSaved);
                }
                Err(key) => editor.status = Some(key),
            }
            cx.notify();
        });
    }
}
