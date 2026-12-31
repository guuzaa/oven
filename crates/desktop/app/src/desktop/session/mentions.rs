use crate::desktop::{
    Desktop, Key, LocalSessionId, Locale, Panel, Section, Session, Tool, keyboard,
};
use gpui::{App, Context, KeyDownEvent, Task, Window};
use oven_app::FileMentions;
use std::{
    ops::Range,
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Debug, PartialEq, Eq, Clone)]
struct Token {
    range: Range<usize>,
    query: String,
}

impl Token {
    fn at(text: &str, cursor: usize) -> Option<Self> {
        let before = text.get(..cursor)?;
        let start = before.rfind('@')?;
        if before[..start].ends_with(|c: char| c.is_ascii_alphanumeric() || "._+-@".contains(c)) {
            return None;
        }
        let path = &text[start + 1..];
        let (query, end) = if let Some(quoted) = path.strip_prefix('"') {
            let len = quoted.find(['"', '\n', '\u{fffc}']).unwrap_or(quoted.len());
            (&quoted[..len], start + 2 + len)
        } else {
            let len = path
                .find(|c: char| c.is_whitespace() || c == '\u{fffc}')
                .unwrap_or(path.len());
            (&path[..len], start + 1 + len)
        };
        if cursor > end {
            return None;
        }
        Some(Self {
            range: start..end,
            query: query.to_owned(),
        })
    }

    fn replacement(&self, text: &str, path: &str) -> (Range<usize>, String) {
        let mut range = self.range.clone();
        let directory = path.ends_with('/');
        let quoted = path.contains(char::is_whitespace);
        let mut insert = if quoted {
            format!("@\"{path}")
        } else {
            format!("@{path}")
        };
        if text[range.start..].starts_with("@\"") && text[range.end..].starts_with('"') {
            range.end += 1;
        }
        if !directory {
            if quoted {
                insert.push('"');
            }
            if !text[range.end..].starts_with(char::is_whitespace) {
                insert.push(' ');
            }
        }
        (range, insert)
    }
}

#[derive(Default)]
pub(in crate::desktop) struct Mentions {
    token: Option<Token>,
    index: Arc<Mutex<Option<FileMentions>>>,
    task: Option<Task<()>>,
    pub matches: Vec<String>,
    pub selected: usize,
    pub loading: bool,
}

impl Mentions {
    pub fn open(&self) -> bool {
        self.token.is_some()
    }
    fn close(&mut self) {
        self.token = None;
        self.task = None;
        self.matches.clear();
        self.selected = 0;
        self.loading = false;
    }
}

fn bundled_hint<'a>(lang: Locale, name: &str, fallback: &'a str) -> &'a str {
    lang.get(match name {
        "loop" => Key::LoopCommand,
        "usage" => Key::UsageCommand,
        "usage week" => Key::UsageWeek,
        "usage month" => Key::UsageMonth,
        "usage year" => Key::UsageYear,
        "usage all" => Key::NoteAll,
        _ => return fallback,
    })
}

const DESKTOP_COMMANDS: &[(&str, Key)] = &[
    ("model", Key::CommandModel),
    ("mode", Key::CommandMode),
    ("permissions", Key::CommandPermissions),
    ("agents", Key::CommandAgents),
    ("trace", Key::CommandTrace),
    ("plugins", Key::ManagePlugins),
];

const WATCH_COMMANDS: &[(&str, Key)] = &[
    ("watch", Key::CommandWatch),
    ("watch change", Key::CommandWatchChange),
    ("watch create", Key::CommandWatchCreate),
    ("watch remove", Key::CommandWatchRemove),
    ("watch after", Key::CommandWatchAfter),
    ("watch list", Key::CommandWatchList),
    ("watch stop", Key::CommandWatchStop),
];

fn native_command(name: &str) -> bool {
    DESKTOP_COMMANDS.iter().any(|(key, _)| *key == name)
}

fn accept_on_enter(prefix: &str, name: &str) -> bool {
    if prefix.is_empty() || prefix.ends_with(' ') {
        return false;
    }
    prefix != name
        || native_command(name)
        || matches!(
            name,
            "loop"
                | "watch change"
                | "watch create"
                | "watch remove"
                | "watch after"
                | "watch stop"
        )
}

impl Session {
    pub(in crate::desktop) fn typed_command(&self, cx: &App) -> Option<&'static str> {
        let text = self.composer.draft.read(cx).text.strip_prefix('/')?;
        DESKTOP_COMMANDS
            .iter()
            .find_map(|&(name, _)| text.eq_ignore_ascii_case(name).then_some(name))
    }

    pub(in crate::desktop) fn command_suggestions(
        &self,
        lang: Locale,
        cx: &App,
    ) -> Vec<(&str, &str)> {
        let field = self.composer.draft.read(cx);
        let Some(prefix) = field.text.strip_prefix('/') else {
            return vec![];
        };
        if self.composer.commands_hidden
            || self.has_initial_quote()
            || self.read_only()
            || self.access_changed
            || !self.showing_draft()
            || field.composing()
            || !field.items.is_empty()
            || self
                .frame
                .plugin_review
                .as_ref()
                .is_some_and(|review| !review.display_only)
            || self.composer.mentions.open()
            || field.caret() != Some(field.text.len())
        {
            return vec![];
        }
        let commands = self
            .frame
            .bundled_commands
            .iter()
            .map(|(name, hint)| (name.as_str(), bundled_hint(lang, name, hint)))
            .chain(
                self.frame
                    .plugins
                    .iter()
                    .flat_map(|p| p.commands.iter().chain(&p.subcommands))
                    .map(|(name, hint)| (name.as_str(), hint.as_str())),
            );
        let mut matches = DESKTOP_COMMANDS
            .iter()
            .chain(
                WATCH_COMMANDS
                    .iter()
                    .filter(|_| self.frame.levels.watch_available),
            )
            .map(|(name, hint)| (*name, lang.get(*hint)))
            .chain(commands)
            .filter(|(name, _)| oven_app::complete::slash_matches(name, prefix))
            .collect::<Vec<_>>();
        // An exact command such as /mode must win over a longer prefix (/model).
        if let Some(exact) = matches
            .iter()
            .position(|(name, _)| name.eq_ignore_ascii_case(prefix))
        {
            matches[..=exact].rotate_right(1);
        }
        matches
    }

    pub(in crate::desktop) fn command_argument(&self, cx: &App) -> Option<(usize, Key)> {
        let field = self.composer.draft.read(cx);
        if !self.showing_draft()
            || self.read_only()
            || self.has_initial_quote()
            || !field.items.is_empty()
            || field.composing()
            || self.access_changed
        {
            return None;
        }
        let body = field.text.strip_prefix('/')?;
        let (cmd, args) = body.split_once(' ')?;
        let (removed, hint) = match cmd {
            "watch" if self.frame.levels.watch_available => {
                let (verb, _) = args.split_once(' ')?;
                let hint = match verb {
                    "change" | "create" | "remove" => Key::CommandFile,
                    "after" => Key::CommandWatchAfter,
                    "stop" => Key::CommandWatchStop,
                    _ => return None,
                };
                (cmd.len() + verb.len() + 3, hint)
            }
            "loop"
                if self
                    .frame
                    .bundled_commands
                    .iter()
                    .any(|(name, _)| name == cmd) =>
            {
                (cmd.len() + 2, Key::CommandGoal)
            }
            name if self
                .frame
                .plugins
                .iter()
                .any(|p| p.commands.iter().any(|(n, _)| n == name)) =>
            {
                (cmd.len() + 2, Key::CommandArgument)
            }
            _ => return None,
        };
        Some((removed, hint))
    }
}

impl Desktop {
    /// The send button and the expanded composer's shortcut bypass the list's
    /// Enter handler. Honor the same exact native commands on those paths.
    pub(in crate::desktop) fn activate_typed_command(
        &mut self,
        id: LocalSessionId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(name) = self.sessions[&id].typed_command(cx) else {
            return false;
        };
        self.choose_command(id, name, true, w, cx)
    }

    pub(in crate::desktop) fn visible_commands<'a>(
        &self,
        c: &'a Session,
        cx: &App,
    ) -> Vec<(&'a str, &'a str)> {
        let mut items = c.command_suggestions(self.lang, cx);
        if self.side_id().is_some() {
            items.retain(|(name, _)| !native_command(name));
        }
        items
    }

    pub(in crate::desktop) fn fill_command(
        &mut self,
        id: LocalSessionId,
        name: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.choose_command(id, name, true, w, cx);
    }

    fn choose_command(
        &mut self,
        id: LocalSessionId,
        name: &str,
        activate: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(c) = self.sessions.get(&id) else {
            return false;
        };
        if self.reading_id() != Some(id)
            || c.panel() != Panel::Session
            || c.picker_open()
            || !self.visible_commands(c, cx).iter().any(|(n, _)| *n == name)
        {
            return false;
        }
        let open = activate && native_command(name);
        let value = if open {
            String::new()
        } else {
            format!("/{name} ")
        };
        c.composer.draft.update(cx, |field, cx| {
            field.replace_bytes(0..field.text.len(), &value, w, cx);
            field.focus.focus(w, cx);
        });
        if open {
            let c = self.sessions.get_mut(&id).unwrap();
            self.refocus = true;
            match name {
                "model" => c.open_model_menu(cx),
                "permissions" => c.open_permissions(),
                "mode" => c.open_modes(),
                "agents" => self.select_tool(Some(Tool::Subagents), w, cx),
                "trace" => self.select_tool(Some(Tool::Trace), w, cx),
                "plugins" => {
                    self.show_settings(cx);
                    self.show_section(Section::Plugins, cx);
                }
                _ => {}
            }
        }
        cx.notify();
        true
    }

    fn command_key(
        &mut self,
        id: LocalSessionId,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let c = &self.sessions[&id];
        let choices = self.visible_commands(c, cx);
        let n = choices.len();
        if n == 0 {
            return;
        }
        let cursor = c.composer.command_cursor;
        let key = e.keystroke.key.as_str();
        match key {
            "escape" => self.sessions.get_mut(&id).unwrap().composer.commands_hidden = true,
            "up" | "down" => {
                let c = self.sessions.get_mut(&id).unwrap();
                c.composer.command_cursor = keyboard::next_index(n, cursor, key == "up");
                if let Some(index) = c.composer.command_cursor {
                    c.composer.suggestion_scroll.scroll_to_item(index);
                }
            }
            "tab" | "enter" => {
                let prefix = &c.composer.draft.read(cx).text[1..];
                if key == "enter" && cursor.is_none() && !accept_on_enter(prefix, choices[0].0) {
                    return;
                }
                if !e.is_held
                    && let Some((name, _)) = choices.get(cursor.unwrap_or(0))
                {
                    let name = name.to_string();
                    self.choose_command(id, &name, key == "enter", w, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(in crate::desktop) fn refresh_mentions(
        &mut self,
        id: LocalSessionId,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.sessions.get_mut(&id) else {
            return;
        };
        session.composer.command_cursor = None;
        session.composer.commands_hidden = false;
        let field = session.composer.draft.read(cx);
        let token = field
            .caret()
            .and_then(|cursor| Token::at(&field.text, cursor));
        let m = &mut session.composer.mentions;
        if token != m.token || (token.is_none() && field.text.starts_with('/')) {
            session
                .composer
                .suggestion_scroll
                .set_offset(Default::default());
        }
        if token == m.token {
            return;
        }
        let fresh = !m.open();
        m.close();
        cx.notify();
        let Some(token) = token else { return };
        m.token = Some(token.clone());
        m.loading = true;
        let root = session.root.clone();
        let restricted = session.frame.levels.permissions.settings.guard_context();
        let index = m.index.clone();
        let workers = self.workers.clone();
        m.task = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
            let query = token.query.clone();
            let result = workers
                .rt
                .spawn_blocking(move || {
                    let mut guard = index.lock().unwrap_or_else(|e| e.into_inner());
                    if fresh
                        || guard
                            .as_ref()
                            .is_none_or(|index| index.restricted() != restricted)
                    {
                        *guard = Some(FileMentions::for_session(root, restricted));
                    }
                    let mut matches = guard.as_mut().unwrap().search(&query);
                    matches.retain(|p| {
                        !(query.ends_with('/') && p == &query) && !p.contains(['\n', '\r'])
                    });
                    matches.truncate(6);
                    matches
                })
                .await;
            let _ = view.update(cx, |s, cx| {
                let Some(c) = s.sessions.get_mut(&id) else {
                    return;
                };
                let m = &mut c.composer.mentions;
                if c.frame.levels.permissions.settings.guard_context() != restricted
                    || m.token.as_ref() != Some(&token)
                {
                    return;
                }
                m.matches = result.unwrap_or_default();
                m.loading = false;
                cx.notify();
            });
        }));
    }

    pub(in crate::desktop) fn fill_mention(
        &mut self,
        id: LocalSessionId,
        path: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.reading_id() != Some(id) {
            return;
        }
        let Some(c) = self.sessions.get_mut(&id) else {
            return;
        };
        if c.mode_cursor.is_some() || c.permission_menu.is_some() {
            return;
        }
        let m = &mut c.composer.mentions;
        let Some(token) = &m.token else { return };
        let draft = &c.composer.draft;
        let field = draft.read(cx);
        if field
            .caret()
            .and_then(|i| Token::at(&field.text, i))
            .as_ref()
            != Some(token)
            || !m.matches.iter().any(|p| p == path)
        {
            return;
        }
        let (range, insert) = token.replacement(&field.text, path);
        m.close();
        draft.update(cx, |f, cx| {
            if path.ends_with('/') {
                f.replace_bytes(range, &insert, w, cx);
            } else {
                use crate::ui::input::inline::{Fragment, Item};
                let mut data = Fragment::default();
                data.push(Item::File {
                    path: c.root.join(path),
                    bytes: None,
                });
                if insert.ends_with(' ') {
                    data.text.push(' ');
                }
                f.insert_fragment(range, data, cx);
                w.notify_text_input_changed(&f.focus);
            }
            f.focus.focus(w, cx);
        });
        cx.notify();
    }

    pub(in crate::desktop) fn mention_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.reading_id() else { return };
        let c = self.sessions.get_mut(&id).unwrap();
        let field = c.composer.draft.read(cx);
        let k = &e.keystroke;
        if self.preferences.open
            || self.sidebar.filtering
            || self.menu.is_some()
            || c.panel() != Panel::Session
            || c.pending().is_some()
            || c.picker_open()
            || !field.focus.is_focused(w)
            || field.composing()
            || k.modifiers.shift
            || k.modifiers.platform
            || k.modifiers.control
            || k.modifiers.alt
        {
            return;
        }
        let m = &mut c.composer.mentions;
        if !m.open() {
            self.command_key(id, e, w, cx);
            return;
        }
        let n = m.matches.len();
        match k.key.as_str() {
            "escape" => m.close(),
            "up" if n > 0 => m.selected = (m.selected + n - 1) % n,
            "down" if n > 0 => m.selected = (m.selected + 1) % n,
            "enter"
                if n > 0
                    && m.token
                        .as_ref()
                        .is_some_and(|t| t.query == m.matches[m.selected]) =>
            {
                return;
            }
            "tab" | "enter" if n > 0 => {
                let path = m.matches[m.selected].clone();
                self.fill_mention(id, &path, w, cx);
                cx.stop_propagation();
                return;
            }
            "tab" => {}
            "enter" if m.loading => {}
            _ => return,
        }
        if m.open() && n > 0 {
            c.composer.suggestion_scroll.scroll_to_item(m.selected);
        }
        cx.stop_propagation();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Locale, Token, bundled_hint};

    #[test]
    fn bundled_command_hints_follow_display_language() {
        for name in [
            "loop",
            "usage",
            "usage week",
            "usage month",
            "usage year",
            "usage all",
        ] {
            let english = bundled_hint(Locale::En, name, "fallback");
            assert_ne!(english, "fallback");
            for lang in [Locale::Zh, Locale::Ja, Locale::Ko] {
                let hint = bundled_hint(lang, name, "fallback");
                assert_ne!(hint, english);
                assert_ne!(hint, "fallback");
            }
        }
        assert_eq!(bundled_hint(Locale::Ja, "other", "original"), "original");
    }

    #[test]
    fn caret_boundaries_and_email() {
        assert!(Token::at("a@host", 6).is_none());
        assert!(Token::at("中文 @src", 1).is_none());
        assert!(Token::at("@src end", 5).is_none());
        let text = "请看@src/main 后文";
        let token = Token::at(text, "请看@src".len()).unwrap();
        assert_eq!(token.query, "src/main");
        let (range, insert) = token.replacement(text, "src/main.rs");
        let mut result = text.to_owned();
        result.replace_range(range, &insert);
        assert_eq!(result, "请看@src/main.rs 后文");
    }
    #[test]
    fn nested_paths_with_spaces_and_multiple_mentions() {
        let text = "@lib.rs @文";
        let token = Token::at(text, text.len()).unwrap();
        let (range, insert) = token.replacement(text, "文件 目录/");
        let mut next = text.to_owned();
        next.replace_range(range, &insert);
        let token = Token::at(&next, next.len()).unwrap();
        assert_eq!(token.query, "文件 目录/");
        let (range, insert) = token.replacement(&next, "文件 目录/a.cpp");
        next.replace_range(range, &insert);
        assert_eq!(next, "@lib.rs @\"文件 目录/a.cpp\" ");
        assert!(Token::at(&next, next.len()).is_none());
    }
}
