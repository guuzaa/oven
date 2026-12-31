use super::{Desktop, Field, Key, Locale, runtime};
use crate::desktop::{commands::bindings, keyboard};
use gpui::{App, Context, Entity, Keystroke, ScrollHandle, Subscription, Window};
use oven_app::keybindings::{self, Chord, Client, Keymap, Shortcut as S};
use runtime::settings::{self, shortcuts};

fn shortcut(id: S) -> (Key, Key, Option<Key>) {
    let reveal = if cfg!(windows) {
        Key::MenuExplorer
    } else {
        Key::MenuFinder
    };
    let app = Key::SettingsApp;
    let editing = Key::ShortcutEditing;
    let navigation = Key::ShortcutNavigation;
    let selection = Some(Key::ShortcutSelection);
    let expanded = Some(Key::ShortcutExpanded);
    let compact = Some(Key::ShortcutCompact);
    match id {
        S::Settings => (app, Key::Preferences, None),
        S::Find => (app, Key::Search, None),
        S::Sidebar => (app, Key::ShortcutSidebar, None),
        S::Workbench => (app, Key::Workbench, None),
        S::Usage => (app, Key::TraceUsage, None),
        S::FullScreen => (app, Key::MenuFull, None),
        S::Close => (app, Key::MenuClose, None),
        S::Help => (app, Key::MenuDocs, None),
        S::Open => (navigation, Key::Open, None),
        S::Reveal => (navigation, reveal, None),
        S::New => (navigation, Key::New, None),
        S::Model => (navigation, Key::Models, None),
        S::NextTab => (navigation, Key::ShortcutNext, Some(Key::Workbench)),
        S::PrevTab => (navigation, Key::ShortcutPrevious, Some(Key::Workbench)),
        S::Rename => (navigation, Key::RenameSession, None),
        S::Pin => (navigation, Key::PinSession, None),
        S::Terminal => (navigation, Key::MenuTerminal, None),
        S::Mode => (navigation, Key::ShortcutMode, None),
        S::Earlier => (navigation, Key::EarlierMessages, None),
        S::Newer => (navigation, Key::NewerMessages, None),
        S::Summary => (navigation, Key::ShortcutSummary, None),
        S::Plugin => (navigation, Key::ShortcutPlugin, None),
        S::Attach => (editing, Key::AddAttachment, None),
        S::Save => (editing, Key::NoteSave, None),
        S::CompactSend => (editing, Key::Send, compact),
        S::ExpandedSend => (editing, Key::Send, expanded),
        S::TuiSend => (editing, Key::Send, None),
        S::CompactBreak => (editing, Key::ShortcutNewline, compact),
        S::ExpandedBreak => (editing, Key::ShortcutNewline, expanded),
        S::TuiBreak => (editing, Key::ShortcutNewline, None),
        S::Bold => (editing, Key::Bold, selection),
        S::Italic => (editing, Key::Italic, selection),
        S::Code => (editing, Key::InlineCode, selection),
        S::Strike => (editing, Key::Strikethrough, selection),
        S::Ordered => (editing, Key::OrderedList, None),
        S::Bullet => (editing, Key::BulletList, None),
        S::Task => (editing, Key::TaskList, None),
        S::PasteImage => (editing, Key::ShortcutPaste, None),
        S::Preview => (editing, Key::ShortcutPreview, None),
    }
}

pub(in crate::desktop) fn group(id: S) -> Key {
    shortcut(id).0
}

pub(in crate::desktop) fn label(id: S, lang: Locale) -> String {
    let (_, key, scope) = shortcut(id);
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
    Chord::parse(client, &bindings::shortcut_text(&k.key, k.modifiers, '+'))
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
        self.request_refocus(cx);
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
                s.request_refocus(cx);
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
                e.search.update(cx, Field::clear);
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
        let job = self.workers.background(settings::blocking(move || {
            let path = keybindings::path().ok_or(Key::ConfigFailed)?;
            shortcuts::recover(&path, client)
        }));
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
        e.busy = true;
        e.status = None;
        cx.notify();
        let job = self.workers.background(settings::blocking(move || {
            let path = keybindings::path().ok_or(Key::ConfigFailed)?;
            let map = shortcuts::save(&path, &old, &next)?;
            Ok((map, old, next))
        }));
        Self::on_config(job, cx, move |s, result, cx| {
            let Some(editor) = &mut s.preferences.shortcuts else {
                return;
            };
            editor.busy = false;
            match result {
                Ok((map, prior, requested)) => {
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
        });
    }
}
