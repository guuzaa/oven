//! User-level keyboard shortcuts shared by the interactive clients.
use std::{collections::BTreeMap, fs, io, path::PathBuf};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Client {
    Desktop,
    Tui,
}

impl Client {
    pub fn table(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Tui => "tui",
        }
    }
}

pub fn path() -> Option<PathBuf> {
    crate::dirs::config_home().map(|dir| dir.join("keybindings.toml"))
}

macro_rules! shortcuts {
    ($($name:ident: $client:ident, $id:literal, $keys:expr;)+) => {
        #[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
        pub enum Shortcut { $($name,)+ }
        impl Shortcut {
            pub const ALL: &'static [Self] = &[$(Self::$name,)+];
            pub fn id(self) -> &'static str {
                match self { $(Self::$name => $id,)+ }
            }
            pub fn client(self) -> Client {
                match self { $(Self::$name => Client::$client,)+ }
            }
            pub fn defaults(self) -> &'static [&'static str] {
                match self { $(Self::$name => $keys,)+ }
            }
        }
    };
}
const MAC: bool = cfg!(target_os = "macos");
shortcuts! {
    Settings: Desktop, "app.settings", &["mod+comma"];
    Open: Desktop, "project.open", &["mod+o"];
    Reveal: Desktop, "project.reveal", &["mod+shift+r"];
    New: Desktop, "chat.new", &["mod+n"];
    Find: Desktop, "app.search", &["mod+f"];
    Sidebar: Desktop, "view.sidebar", &["mod+b"];
    Workbench: Desktop, "view.workspace", &["mod+shift+b"];
    Usage: Desktop, "view.usage", &["mod+shift+u"];
    Model: Desktop, "chat.model", &["mod+l"];
    Attach: Desktop, "chat.attach", &["mod+shift+i"];
    FullScreen: Desktop, "window.fullscreen", if MAC { &["ctrl+mod+f"] } else { &["f11"] };
    Close: Desktop, "window.close", &["mod+w"];
    Help: Desktop, "app.help", if MAC { &["mod+shift+slash"] } else { &["f1"] };
    Save: Desktop, "editor.save", &["mod+s"];
    CompactSend: Desktop, "composer.compact.send", &["enter"];
    CompactBreak: Desktop, "composer.compact.newline", &["shift+enter"];
    ExpandedSend: Desktop, "composer.expanded.send", &["mod+enter"];
    ExpandedBreak: Desktop, "composer.expanded.newline", &["enter","shift+enter"];
    Bold: Desktop, "draft.bold", &["mod+b"];
    Italic: Desktop, "draft.italic", &["mod+i"];
    Code: Desktop, "draft.code", &["mod+e"];
    Strike: Desktop, "draft.strike", &["mod+shift+x"];
    Ordered: Desktop, "draft.ordered", &["mod+shift+7"];
    Bullet: Desktop, "draft.bullet", &["mod+shift+8"];
    Task: Desktop, "draft.task", &["mod+shift+9"];
    NextTab: Desktop, "workspace.next", &["ctrl+tab"];
    PrevTab: Desktop, "workspace.previous", &["ctrl+shift+tab"];
    Rename: Desktop, "chat.rename", &[];
    Pin: Desktop, "chat.pin", &[];
    Terminal: Desktop, "project.terminal", &[];
    TuiSend: Tui, "composer.send", &["enter"];
    TuiBreak: Tui, "composer.newline", &["alt+enter"];
    Mode: Tui, "mode.next", &["shift+tab"];
    PasteImage: Tui, "image.paste", &["ctrl+v"];
    Preview: Tui, "image.preview", &["alt+p"];
    Earlier: Tui, "history.earlier", &["f2"];
    Newer: Tui, "history.newer", &["f3"];
    Summary: Tui, "history.summary", &["f4"];
    Plugin: Tui, "plugin.fill", &["ctrl+y"];
}

impl Shortcut {
    pub fn for_client(client: Client) -> impl Iterator<Item = Self> {
        Self::ALL
            .iter()
            .copied()
            .filter(move |s| s.client() == client)
    }

    pub fn overlaps(self, other: Self) -> bool {
        use Shortcut::{Bold, CompactBreak, CompactSend, ExpandedBreak, ExpandedSend, Sidebar};
        self.client() == other.client()
            && !matches!(
                (self, other),
                (Bold, Sidebar)
                    | (Sidebar, Bold)
                    | (CompactSend | CompactBreak, ExpandedSend | ExpandedBreak)
                    | (ExpandedSend | ExpandedBreak, CompactSend | CompactBreak)
            )
    }

    pub fn accepts(self, key: &Chord) -> bool {
        use Shortcut::{CompactBreak, CompactSend, ExpandedBreak, ExpandedSend, NextTab, PrevTab};
        let name = key.key.as_str();
        if self.client() == Client::Tui {
            return !key.command
                && !(key.ctrl && name == "c")
                && !matches!(
                    key.to_string().as_str(),
                    "ctrl+m" | "ctrl+i" | "ctrl+[" | "ctrl+h"
                )
                && (key.function()
                    || (name == "tab" && key.shift && !key.ctrl && !key.alt)
                    || (name == "enter" && !key.ctrl && !key.shift)
                    || (name.len() == 1 && (key.alt || key.ctrl) && !key.shift));
        }
        if name == "tab" {
            return matches!(self, NextTab | PrevTab) && key.ctrl && !key.alt && !key.command;
        }
        if name == "enter" {
            return matches!(
                self,
                CompactSend | CompactBreak | ExpandedSend | ExpandedBreak
            );
        }
        if name == "f10" && cfg!(windows) {
            return false;
        }
        if key.function() {
            return true;
        }
        if !key.ctrl && !key.command && !key.alt {
            return false;
        }
        let canonical = key.to_string();
        !matches!(
            canonical.as_str(),
            "mod+a" | "mod+c" | "mod+v" | "mod+x" | "mod+z" | "mod+shift+z"
        ) && !(MAC
            && matches!(
                canonical.as_str(),
                "mod+q" | "mod+h" | "mod+alt+h" | "mod+m"
            ))
            && (MAC || canonical != "mod+y")
    }
}

/// Physical modifiers are resolved before comparing alternatives.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Chord {
    pub key: String,
    pub ctrl: bool,
    pub command: bool,
    pub alt: bool,
    pub shift: bool,
    client: Client,
}

impl Chord {
    pub fn parse(client: Client, text: &str) -> Option<Self> {
        let lower = text.trim().to_ascii_lowercase();
        let mut parts = lower.split('+');
        let key = match parts.next_back()? {
            "comma" => ",",
            "slash" => "/",
            "period" => ".",
            "minus" => "-",
            "equal" => "=",
            name => name,
        };
        let mut chord = Self {
            key: key.into(),
            ctrl: false,
            command: false,
            alt: false,
            shift: false,
            client,
        };
        if !(key.len() == 1
            && (key.as_bytes()[0].is_ascii_alphanumeric() || ",./-=[];'`\\".contains(key))
            || matches!(key, "enter" | "tab" | "space")
            || chord.function())
        {
            return None;
        }
        for part in parts {
            let flag = match part {
                "mod" if client == Client::Desktop && MAC => &mut chord.command,
                "mod" if client == Client::Desktop => &mut chord.ctrl,
                "cmd" if client == Client::Desktop && MAC => &mut chord.command,
                "ctrl" => &mut chord.ctrl,
                "alt" => &mut chord.alt,
                "shift" => &mut chord.shift,
                _ => return None,
            };
            if *flag {
                return None;
            }
            *flag = true;
        }
        Some(chord)
    }

    fn function(&self) -> bool {
        self.key.strip_prefix('f').is_some_and(|n| {
            !n.starts_with('0')
                && n.bytes().all(|b| b.is_ascii_digit())
                && matches!(n.parse::<u8>(), Ok(1..=12))
        })
    }

    pub fn label(&self) -> String {
        let mut text = String::new();
        for (pressed, label) in [
            (self.ctrl, "Ctrl+"),
            (self.command, "⌘+"),
            (self.alt, "Alt+"),
            (self.shift, "Shift+"),
        ] {
            if pressed {
                text.push_str(label);
            }
        }
        let mut chars = self.key.chars();
        if let Some(c) = chars.next() {
            text.push(c.to_ascii_uppercase());
        }
        text.push_str(chars.as_str());
        text
    }
}

impl std::fmt::Display for Chord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.ctrl {
            f.write_str(if !MAC && self.client == Client::Desktop {
                "mod+"
            } else {
                "ctrl+"
            })?;
        }
        if self.command {
            f.write_str("mod+")?;
        }
        if self.alt {
            f.write_str("alt+")?;
        }
        if self.shift {
            f.write_str("shift+")?;
        }
        f.write_str(match self.key.as_str() {
            "," => "comma",
            "/" => "slash",
            "." => "period",
            "-" => "minus",
            "=" => "equal",
            key => key,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keymap {
    pub client: Client,
    bindings: BTreeMap<Shortcut, Vec<Chord>>,
}

#[derive(Debug, thiserror::Error)]
pub enum KeymapError {
    #[error("Unsupported keybindings.toml version")]
    UnsupportedVersion,
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Read(#[from] io::Error),
}

impl KeymapError {
    pub fn can_recover(&self) -> bool {
        matches!(self, Self::Invalid(_))
    }
}

impl Keymap {
    pub fn defaults(client: Client) -> Self {
        let bindings = Shortcut::for_client(client)
            .map(|action| {
                (
                    action,
                    action
                        .defaults()
                        .iter()
                        .map(|key| Chord::parse(client, key).expect("built-in shortcut"))
                        .collect(),
                )
            })
            .collect();
        Self { client, bindings }
    }

    pub fn keys(&self, action: Shortcut) -> &[Chord] {
        self.bindings.get(&action).map_or(&[], Vec::as_slice)
    }

    pub fn primary(&self, action: Shortcut) -> String {
        self.keys(action)
            .first()
            .map(Chord::label)
            .unwrap_or_default()
    }

    pub fn set(&mut self, action: Shortcut, keys: Vec<Chord>) {
        self.bindings.insert(action, keys);
    }

    pub fn conflict(&self, action: Shortcut, key: &Chord) -> Option<Shortcut> {
        self.bindings
            .iter()
            .find(|(other, keys)| {
                **other != action && action.overlaps(**other) && keys.contains(key)
            })
            .map(|(&id, _)| id)
    }

    pub fn validate(&self) -> Result<(), String> {
        for (&action, keys) in &self.bindings {
            for (i, key) in keys.iter().enumerate() {
                if key.client != self.client
                    || action.client() != self.client
                    || !action.accepts(key)
                    || keys[..i].contains(key)
                {
                    return Err(format!("{} · {key}", action.id()));
                }
                if let Some(other) = self.conflict(action, key) {
                    return Err(format!("{} · {key} · {}", action.id(), other.id()));
                }
            }
        }
        Ok(())
    }

    pub fn parse(client: Client, source: &str) -> Result<Self, KeymapError> {
        let mut map = Self::defaults(client);
        if source.is_empty() {
            return Ok(map);
        }
        let doc = source
            .parse::<toml::Table>()
            .map_err(|e| KeymapError::Invalid(e.to_string()))?;
        if doc
            .get("version")
            .is_some_and(|v| v.as_integer() != Some(1))
        {
            return Err(KeymapError::UnsupportedVersion);
        }
        let Some(section) = doc.get(client.table()) else {
            return Ok(map);
        };
        let table = section
            .as_table()
            .ok_or_else(|| KeymapError::Invalid(client.table().to_owned()))?;
        for action in Shortcut::for_client(client) {
            if let Some(value) = table.get(action.id()) {
                let keys = value
                    .as_array()
                    .and_then(|a| {
                        a.iter()
                            .map(|k| Chord::parse(client, k.as_str()?))
                            .collect::<Option<Vec<_>>>()
                    })
                    .ok_or_else(|| {
                        KeymapError::Invalid(format!("{} · {}", client.table(), action.id()))
                    })?;
                map.set(action, keys);
            }
        }
        // A pre-pagination keymap may already use F2–F4. Keep its explicit
        // bindings and leave only the conflicting new defaults unbound.
        if client == Client::Tui {
            for action in [Shortcut::Earlier, Shortcut::Newer, Shortcut::Summary] {
                if !table.contains_key(action.id())
                    && map
                        .keys(action)
                        .iter()
                        .any(|key| map.conflict(action, key).is_some())
                {
                    map.set(action, Vec::new());
                }
            }
        }
        map.validate().map_err(KeymapError::Invalid)?;
        Ok(map)
    }

    pub fn load(client: Client) -> Result<Self, KeymapError> {
        let Some(path) = path() else {
            return Ok(Self::defaults(client));
        };
        match fs::read_to_string(path) {
            Ok(source) => Self::parse(client, &source),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::defaults(client)),
            Err(e) => Err(e.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Client, Keymap, Shortcut};
    #[test]
    fn recovery_depends_on_the_failure_kind() {
        assert!(
            !Keymap::parse(Client::Desktop, "version = 2")
                .unwrap_err()
                .can_recover()
        );
        assert!(
            super::KeymapError::Invalid("Unsupported keybindings.toml version".into())
                .can_recover()
        );
        assert!(!super::KeymapError::Read(std::io::Error::other("broken")).can_recover());
    }

    #[test]
    fn defaults_and_scopes() {
        for client in [Client::Desktop, Client::Tui] {
            let map = Keymap::defaults(client);
            map.validate().unwrap();
            for action in Shortcut::for_client(client) {
                for chord in map.keys(action) {
                    assert_eq!(
                        Some(chord.clone()),
                        super::Chord::parse(client, &chord.to_string())
                    );
                }
            }
        }
    }
    #[test]
    fn desktop_action_ids_survive_the_workspace_and_workbench_rename() {
        for (action, id) in [
            (Shortcut::Open, "project.open"),
            (Shortcut::Reveal, "project.reveal"),
            (Shortcut::Terminal, "project.terminal"),
            (Shortcut::Sidebar, "view.sidebar"),
            (Shortcut::New, "chat.new"),
            (Shortcut::Model, "chat.model"),
            (Shortcut::Attach, "chat.attach"),
            (Shortcut::Rename, "chat.rename"),
            (Shortcut::Pin, "chat.pin"),
            (Shortcut::Workbench, "view.workspace"),
            (Shortcut::NextTab, "workspace.next"),
            (Shortcut::PrevTab, "workspace.previous"),
        ] {
            assert_eq!(action.id(), id);
            let source = format!("[desktop]\n'{id}' = ['f7']");
            let map = Keymap::parse(Client::Desktop, &source).unwrap();
            assert_eq!(map.keys(action)[0].to_string(), "f7", "{id}");
        }
    }

    #[test]
    fn history_defaults_respect_existing_tui_bindings() {
        let source = "[tui]\n'mode.next'=['f2']\n'image.preview'=['f4']";
        let map = Keymap::parse(Client::Tui, source).unwrap();
        assert_eq!(map.keys(Shortcut::Mode)[0].to_string(), "f2");
        assert!(map.keys(Shortcut::Earlier).is_empty());
        assert_eq!(map.keys(Shortcut::Newer)[0].to_string(), "f3");
        assert!(map.keys(Shortcut::Summary).is_empty());
        let conflict = format!("{source}\n'history.summary'=['f4']");
        assert!(Keymap::parse(Client::Tui, &conflict).is_err());
    }

    #[test]
    fn scoped_replacement_and_unbinding() {
        let source = r#"version=1
[desktop]
"chat.new"=["shift+mod+n","f7"]
"view.usage"=[]
"future.command"=12
[tui]
"mode.next"=["ctrl+c"]"#;
        let map = Keymap::parse(Client::Desktop, source).unwrap();
        assert!(map.keys(Shortcut::Usage).is_empty());
        assert_eq!(map.keys(Shortcut::New)[0].to_string(), "mod+shift+n");
        assert!(Keymap::parse(Client::Tui, source).is_err());
        for invalid in [
            "version=3",
            "[desktop]\n\"chat.new\"=[\"mod+o\"]",
            "[desktop]\n\"chat.new\"=[\"g\"]",
            "[desktop]\n\"chat.new\"=[\"mod+c\"]",
        ] {
            assert!(Keymap::parse(Client::Desktop, invalid).is_err());
        }
    }
}
