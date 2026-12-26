//! Per-session workbench. A tab identifies a resource, never a layout position.
use super::commands::bindings::pressed;
use oven_app::keybindings::Shortcut as S;
mod browser;
mod files;
mod terminal;

use super::*;
use crate::ui::Icon;
use std::collections::BTreeMap;

pub(super) use crate::ui::workbench::{Entry, Tool};

impl Session {
    pub(super) fn tools(&self, lang: Locale) -> Vec<Entry> {
        let mut entries = Entry::builtins(lang);
        for plugin in self.frame.plugins.iter().filter(|p| p.generation.is_some()) {
            for (command, title) in &plugin.panels {
                entries.push(Entry {
                    tool: Tool::Plugin {
                        id: plugin.id.clone(),
                        command: command.clone(),
                    },
                    title: format!("{title} · {}", plugin.id),
                    icon: Icon::Plug,
                    key: "",
                });
            }
        }
        entries
    }

    pub(super) fn shows(&self, panel: Panel) -> bool {
        self.panel() == panel
            || (self.panel() == Panel::Session
                && self.dock.open
                && matches!(
                    (&self.dock.active, panel),
                    (Some(Tool::Changes), Panel::Files) | (Some(Tool::Patch), Panel::Patch)
                ))
    }
}

pub(super) struct Dock {
    pub open: bool,
    pub maximized: bool,
    pub width: Pixels,
    /// Distance from the divider to the initial pointer, while resizing.
    pub drag_offset: Option<Pixels>,
    pub focus: FocusHandle,
    pub tabs: Vec<Tool>,
    pub active: Option<Tool>,
    pub cursor: Option<usize>,
    pub scroll: ScrollHandle,
    pub choices: ScrollHandle,
    pub selection: Panel,
    pub side_selection: bool,
    pub explorer: files::Explorer,
    pub docs: BTreeMap<PathBuf, files::Document>,
    pub browser: browser::Browser,
    pub terminal: Option<Entity<terminal::Terminal>>,
    pub output: Option<(String, SharedString)>,
}

impl Dock {
    pub(super) fn new(cx: &mut Context<Desktop>) -> Self {
        let layout = cx.global::<runtime::preferences::Layout>();
        Self {
            open: layout.workbench_open,
            maximized: false,
            width: px(layout.workbench_width),
            drag_offset: None,
            focus: cx.focus_handle(),
            tabs: vec![],
            active: None,
            cursor: None,
            scroll: ScrollHandle::new(),
            choices: ScrollHandle::new(),
            selection: Panel::Session,
            side_selection: false,
            explorer: Default::default(),
            docs: Default::default(),
            browser: browser::Browser::new(cx),
            terminal: None,
            output: None,
        }
    }

    pub fn unsaved(&self, cx: &App) -> bool {
        self.docs.values().any(|doc| doc.dirty(cx) || doc.saving)
    }

    pub fn cancel_discard(&mut self) -> bool {
        if let Some(Tool::Document(path)) = &self.active
            && let Some(doc) = self.docs.get_mut(path)
        {
            return std::mem::take(&mut doc.confirm);
        }
        false
    }

    pub(super) fn set_open(&mut self, open: bool) {
        if !open {
            self.cancel_discard();
        }
        self.open = open;
        self.drag_offset = None;
        self.selection = Panel::Session;
        self.side_selection = false;
    }

    pub fn select(&mut self, tool: Option<Tool>) {
        if self.active != tool {
            self.cancel_discard();
        }
        self.set_open(true);
        self.cursor = None;
        if let Some(t) = &tool {
            let index = self
                .tabs
                .iter()
                .position(|entry| entry == t)
                .unwrap_or_else(|| {
                    self.tabs.push(t.clone());
                    self.tabs.len() - 1
                });
            self.scroll.scroll_to_item(index);
        }
        self.active = tool;
    }

    pub fn target(&self, cx: &App) -> FocusHandle {
        match &self.active {
            Some(Tool::Document(path))
                if let Some(doc) = self.docs.get(path)
                    && doc.original.is_some() =>
            {
                doc.field.read(cx).focus.clone()
            }
            Some(Tool::Browser) => self.browser.address.read(cx).focus.clone(),
            Some(Tool::Terminal) if let Some(term) = &self.terminal => term.read(cx).focus.clone(),
            _ => self.focus.clone(),
        }
    }
}

impl Desktop {
    pub(super) fn remember_workbench_focus(&mut self, w: &Window, cx: &App) {
        let Some(c) = self.active_session() else {
            return;
        };
        let Some(focus) = w.focused(cx) else { return };
        if c.dock.open && c.dock.focus.contains(&focus, w) {
            self.workbench_return = Some(focus.downgrade());
        } else if focus == c.composer.input().read(cx).focus
            || focus == c.prompt.answer.read(cx).focus
        {
            self.workbench_return = None;
        }
    }

    pub(super) fn unsaved_paths(&self, cx: &Context<Self>) -> Vec<String> {
        self.sessions
            .values()
            .flat_map(|c| {
                c.dock
                    .docs
                    .iter()
                    .filter(|(_, doc)| doc.dirty(cx) || doc.saving)
                    .map(|(path, _)| oven_host::display_path(c.root.join(path)))
            })
            .collect()
    }

    pub(super) fn confirm_quit(&self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let paths = self.unsaved_paths(cx);
        if paths.is_empty() {
            return true;
        }
        self.confirm_warning(
            Key::UnsavedEdits,
            &paths.join("\n"),
            Key::DiscardEdits,
            w,
            cx,
            |_, _, cx| cx.quit(),
        );
        false
    }

    pub(super) fn inspect_tool(
        &mut self,
        id: LocalSessionId,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let c = self.sessions.get_mut(&id).unwrap();
        let Some(row) = Activity::block(&c.frame, index) else {
            return;
        };
        let crate::model::BlockKind::Tool(label) = &row.kind else {
            return;
        };
        let tool = match &row.file {
            Some((path, true))
                if self.active == Some(id)
                    && c.frame.history.files.iter().any(|f| f.path == *path) =>
            {
                c.changes.clear_selection();
                c.files.reveal(path, &c.frame.history.files);
                Tool::Changes
            }
            Some((path, false)) if !row.failed => {
                let path = std::path::Path::new(path);
                Tool::Document(
                    oven_host::project_relative(path, &c.root)
                        .unwrap_or(path)
                        .to_owned(),
                )
            }
            _ => {
                let output = (label.clone(), row.body.clone().into());
                self.active_session_mut().unwrap().dock.output = Some(output);
                Tool::Output
            }
        };
        self.select_tool(Some(tool), w, cx)
    }

    pub(super) fn toggle_dock(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.in_settings()
            || self.schedules.is_some()
            || self.usage.is_some()
            || self.editor.is_some()
        {
            return;
        }
        let Some(c) = self
            .active
            .and_then(|id| self.sessions.get_mut(&id))
            .filter(|c| c.panel() == Panel::Session)
        else {
            return;
        };
        c.close_pickers();
        let open = !c.dock.open;
        c.dock.set_open(open);
        self.refocus = !open;
        if open {
            self.dock_target(cx).focus(w, cx);
        }
        self.remember_layout(cx, |layout| layout.workbench_open = open);
        cx.notify()
    }

    pub(super) fn select_tool(
        &mut self,
        tool: Option<Tool>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.active else { return };
        let c = self.sessions.get_mut(&id).unwrap();
        c.close_pickers();
        if let Some(Tool::SavedChat(key)) = &tool {
            let root = c.root.clone();
            self.open(root, Some(key.clone()), cx);
            return;
        }
        let fresh = tool.as_ref().is_some_and(|t| !c.dock.tabs.contains(t));
        let opening = !c.dock.open;
        c.dock.select(tool.clone());
        if fresh {
            match tool {
                Some(Tool::Trace) => self.load_trace(id, cx),
                Some(Tool::Patch) => self.load_patch(id, cx),
                Some(Tool::Files) => self.browse_dir(PathBuf::new(), w, cx),
                Some(Tool::Document(path)) => self.read_document(path, w, cx),
                Some(Tool::Terminal) => {
                    c.dock.terminal = Some(terminal::Terminal::start(c.root.clone(), cx))
                }
                _ => {}
            }
        }
        self.refocus = false;
        if opening {
            self.remember_layout(cx, |layout| layout.workbench_open = true);
        }
        if let Some(side) = self.side_id() {
            self.navigation.touch(side);
            self.navigation.touch(id);
        }
        self.dock_target(cx).focus(w, cx);
        cx.notify();
    }

    pub(super) fn close_tool(
        &mut self,
        tool: Tool,
        discard: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(c) = self.active_session_mut() else {
            return;
        };
        let dock = &mut c.dock;
        let Some(index) = dock.tabs.iter().position(|t| t == &tool) else {
            return;
        };
        match &tool {
            Tool::Document(path) => {
                if let Some(doc) = dock.docs.get_mut(path) {
                    if doc.saving {
                        return;
                    }
                    if !discard && doc.dirty(cx) {
                        doc.confirm = true;
                        dock.select(Some(tool));
                        dock.target(cx).focus(w, cx);
                        cx.notify();
                        return;
                    }
                }
                dock.docs.remove(path);
            }
            Tool::Terminal => dock.terminal = None,
            Tool::Browser => {
                dock.browser.hide();
                dock.browser = browser::Browser::new(cx);
            }
            Tool::Patch => c.patch = Default::default(),
            Tool::Output => dock.output = None,
            _ => {}
        }
        dock.tabs.remove(index);
        if dock.active.as_ref() == Some(&tool) {
            let next = dock.tabs.get(index).or_else(|| dock.tabs.last()).cloned();
            dock.active = None;
            self.select_tool(next, w, cx);
        } else if matches!(dock.active, Some(Tool::SideChat(_))) {
            self.dock_target(cx).focus(w, cx);
        }
        self.trim_sessions(cx);
        cx.notify();
    }

    pub(in crate::desktop) fn submit_side(
        &mut self,
        id: LocalSessionId,
        stop: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.side_id() != Some(id) {
            return;
        }
        let c = &self.sessions[&id];
        if c.read_only() || c.composer_field().read(cx).composing() {
            return;
        }
        if !stop && c.pending().is_none() && c.draft_needs_setup(cx) {
            self.open_panel(Panel::Providers, cx);
            return;
        }
        self.session_action(id, cx, |s, cx| if stop { s.cancel() } else { s.send(cx) });
        self.refocus = false;
        self.dock_target(cx).focus(w, cx);
        cx.notify();
    }

    pub(super) fn dock_key(
        &mut self,
        k: &Keystroke,
        cmd: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(c) = self.active_session() else {
            return false;
        };
        let dock = &c.dock;
        if k.key == "escape"
            && !cmd
            && c.trace.picker.is_some()
            && (c.panel() == Panel::Trace || dock.open && dock.active == Some(Tool::Trace))
        {
            self.active_session_mut().unwrap().trace.picker = None;
            cx.stop_propagation();
            cx.notify();
            return true;
        }
        if c.panel() != Panel::Session || !dock.open || !dock.focus.contains_focused(w, cx) {
            return false;
        }
        if match &dock.active {
            Some(Tool::Document(path)) => dock.docs[path].field.read(cx).composing(),
            Some(Tool::Browser) => dock.browser.address.read(cx).composing(),
            Some(Tool::SideChat(_)) => self
                .side_id()
                .is_some_and(|id| self.sessions[&id].composer_field().read(cx).composing()),
            _ => false,
        } {
            return true;
        }
        let prev = pressed(cx, k, S::PrevTab);
        if (prev || pressed(cx, k, S::NextTab)) && !dock.tabs.is_empty() {
            let index = dock
                .active
                .as_ref()
                .and_then(|active| dock.tabs.iter().position(|t| t == active));
            if let Some(next) = keyboard::next_index(dock.tabs.len(), index, prev) {
                self.select_tool(Some(dock.tabs[next].clone()), w, cx);
            }
            return true;
        }
        if k.key == "escape" && !cmd {
            if self.active_session_mut().unwrap().dock.cancel_discard() {
                cx.notify();
                return true;
            }
            self.toggle_dock(w, cx);
            return true;
        }
        match &dock.active {
            None if !cmd
                && !k.modifiers.alt
                && !k.modifiers.control
                && dock.focus.is_focused(w) =>
            {
                let tools = c.tools(self.lang);
                if matches!(k.key.as_str(), "up" | "down" | "tab") {
                    let next = keyboard::next_index(
                        tools.len(),
                        dock.cursor,
                        k.key == "up" || k.modifiers.shift,
                    );
                    if let Some(index) = next {
                        dock.choices.scroll_to_item(index);
                    }
                    self.sessions
                        .get_mut(&self.active.unwrap())
                        .unwrap()
                        .dock
                        .cursor = next;
                    cx.notify();
                } else {
                    let choice = if k.key == "enter" {
                        dock.cursor.and_then(|i| tools.get(i))
                    } else {
                        tools
                            .iter()
                            .find(|t| !t.key.is_empty() && k.key.eq_ignore_ascii_case(t.key))
                    };
                    if let Some(entry) = choice {
                        self.select_tool(Some(entry.tool.clone()), w, cx);
                    }
                }
            }
            Some(Tool::SideChat(_)) => {
                let Some(id) = self.side_id() else {
                    return true;
                };
                let field = self.sessions[&id].composer_field().clone();
                if field.read(cx).focus.is_focused(w) {
                    if pressed(cx, k, S::CompactSend) {
                        self.submit_side(id, false, w, cx);
                        cx.stop_propagation();
                    } else if pressed(cx, k, S::CompactBreak) {
                        field.update(cx, |f, cx| f.draft_newline(true, w, cx));
                        cx.stop_propagation();
                    }
                }
            }
            Some(Tool::Files) if !cmd && !k.modifiers.alt && !k.modifiers.control => {
                self.explorer_key(&k.key, w, cx)
            }
            Some(Tool::Document(path)) if pressed(cx, k, S::Save) => {
                self.save_document(path.clone(), cx)
            }
            Some(Tool::Browser) if k.key == "enter" => self.navigate_browser(false, w, cx),
            _ => {}
        }
        true
    }
}
