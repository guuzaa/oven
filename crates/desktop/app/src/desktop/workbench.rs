//! Per-session workbench. A tab identifies a resource, never a layout position.
use super::commands::bindings::pressed;
use super::session::agents::Agents;
use oven_app::keybindings::Shortcut as S;
mod browser;
mod files;
pub(super) use files::{DocumentAction, resolve};
mod report;
pub(super) use report::{Report, is_report};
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
    // Only a tab that opened a hidden workbench can close it again.
    opened_for: Option<Tool>,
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
    pub agents: Agents,
    pub selection: Panel,
    pub explorer: files::Explorer,
    pub docs: BTreeMap<PathBuf, files::Document>,
    pub report: Option<Report>,
    pub browser: browser::Browser,
    pub terminal: Option<Entity<terminal::Terminal>>,
    pub output: Option<(String, SharedString)>,
}

impl Dock {
    pub(super) fn new(cx: &mut Context<Desktop>) -> Self {
        let layout = cx.global::<runtime::preferences::Layout>();
        Self {
            open: layout.workbench_open,
            opened_for: None,
            maximized: false,
            width: px(layout.workbench_width),
            drag_offset: None,
            focus: cx.focus_handle(),
            tabs: vec![],
            active: None,
            cursor: None,
            scroll: ScrollHandle::new(),
            choices: ScrollHandle::new(),
            agents: Default::default(),
            selection: Panel::Session,
            explorer: Default::default(),
            docs: Default::default(),
            report: None,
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
            self.report = None;
            self.cancel_discard();
            self.opened_for = None;
        }
        self.open = open;
        self.drag_offset = None;
        self.selection = Panel::Session;
    }

    pub fn select(&mut self, tool: Option<Tool>) {
        self.report = None;
        if !self.open {
            self.opened_for = tool.clone();
        }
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
                    && self.report.is_none()
                    && doc.original.is_some() =>
            {
                doc.field.read(cx).focus.clone()
            }
            Some(Tool::Browser) => self.browser.address.read(cx).focus.clone(),
            Some(Tool::Terminal) if let Some(term) = &self.terminal => term.read(cx).focus.clone(),
            Some(Tool::Subagents) if let Some(view) = self.agents.current() => {
                view.draft.read(cx).focus.clone()
            }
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

    pub(super) fn unsaved_changes(&self, cx: &Context<Self>) -> Vec<String> {
        let mut changes = Vec::new();
        let mut forms = self.editor.is_some()
            || self
                .guide
                .as_ref()
                .is_some_and(|g| g.step == onboarding::Step::Setup && g.form.unsaved(cx))
            || self.schedules.as_ref().is_some_and(|p| p.form.is_some())
            || self
                .preferences
                .config
                .as_ref()
                .is_some_and(|form| form.dirty(cx))
            || self
                .preferences
                .extension
                .as_ref()
                .is_some_and(|ext| ext.editing);
        for session in self.sessions.values() {
            for (path, doc) in &session.dock.docs {
                if doc.dirty(cx) || doc.saving {
                    changes.push(oven_host::display_path(session.root.join(path)));
                }
            }
            if session.unsaved_input(cx) {
                let label = if session.chat.origin.is_some() {
                    Key::SideChat
                } else {
                    Key::UnsentMessage
                };
                changes.push(format!(
                    "{} · {}",
                    self.lang.get(label),
                    oven_host::display_path(&session.root)
                ));
            }
            forms |= session.notes.editing
                || !session.setup.key.read(cx).text.is_empty()
                || (session.panel() == Panel::Setup && session.setup.unsaved(cx));
        }
        if forms {
            changes.push(self.lang.get(Key::UnsavedForm).to_owned());
        }
        changes
    }

    pub(super) fn quit(&self, cx: &mut Context<Self>) {
        // GPUI's Windows toast queue runs on the foreground executor, which
        // stops pumping messages before on_app_quit observers run.
        #[cfg(windows)]
        {
            let pending = self.sidebar.dismiss_notifications(cx);
            cx.spawn(async move |_, cx| {
                pending.await;
                cx.update(|cx| cx.quit());
            })
            .detach();
        }
        #[cfg(not(windows))]
        cx.quit();
    }

    #[cfg(not(windows))]
    pub(super) fn confirm_quit(&self, w: &mut Window, cx: &mut Context<Self>) {
        let changes = self.unsaved_changes(cx);
        if changes.is_empty() {
            return self.quit(cx);
        }
        self.confirm_warning(
            Key::UnsavedEdits,
            &changes.join("\n"),
            Key::DiscardEdits,
            w,
            cx,
            |s, _, cx| s.quit(cx),
        );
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
                let path = path.clone();
                c.show_files(None);
                c.changes.clear_selection();
                c.files.reveal(&path, &c.frame.history.files);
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
        if !self.showing_workspace()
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
        let refresh = open && c.dock.active == Some(Tool::Patch);
        self.refocus = !open;
        if open {
            c.dock.target(cx).focus(w, cx);
        }
        if refresh {
            self.refresh_patch(self.active.unwrap(), cx);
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
        if tool == Some(Tool::Changes) {
            c.show_files(None);
        } else if tool == Some(Tool::Subagents) && c.selected_child().is_none() {
            c.select_child(None, cx);
        }
        let fresh = tool.as_ref().is_some_and(|t| !c.dock.tabs.contains(t));
        let opening = !c.dock.open;
        let returning = tool == Some(Tool::Patch) && (opening || c.dock.active != tool);
        c.dock.select(tool.clone());
        if returning && !fresh {
            self.refresh_patch(id, cx);
        } else if fresh {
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
        self.sessions[&id].dock.target(cx).focus(w, cx);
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
        let auto_close = dock.opened_for.as_ref() == Some(&tool);
        let was_active = dock.active.as_ref() == Some(&tool);
        if was_active {
            dock.select(dock.tabs.get(index).or_else(|| dock.tabs.last()).cloned());
        }
        if auto_close {
            self.toggle_dock(w, cx);
            return;
        }
        if was_active {
            dock.target(cx).focus(w, cx);
            if dock.active == Some(Tool::Patch) {
                self.refresh_patch(self.active.unwrap(), cx);
            }
        }
        cx.notify();
    }

    fn child_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active else { return };
        let c = &self.sessions[&id];
        let Some(view) = c.dock.agents.current() else {
            return;
        };
        let draft = view.draft.read(cx);
        let focused = draft.focus.is_focused(w);
        if focused && pressed(cx, k, S::CompactSend) {
            self.sessions.get_mut(&id).unwrap().send_child(false, cx);
        } else if focused && pressed(cx, k, S::CompactBreak) {
            view.draft
                .update(cx, |field, cx| field.draft_newline(true, w, cx));
        } else if !k.modifiers.alt
            && !k.modifiers.platform
            && !k.modifiers.control
            && (k.key == "tab"
                || matches!(k.key.as_str(), "up" | "down") && (!focused || draft.text.is_empty()))
        {
            let mut rows = c.child_rows_by_status();
            if c.dock.agents.folded {
                rows.retain(|n| !session::agents::finished(n));
            }
            let i = rows
                .iter()
                .position(|n| Some(n.id) == c.dock.agents.selected);
            if let Some(next) = keyboard::next_index(rows.len(), i, keyboard::backwards(k)) {
                self.open_child(id, rows[next].id, cx);
            }
        } else if k.key == "enter" && !focused {
            draft.focus.clone().focus(w, cx);
        } else {
            return;
        }
        cx.stop_propagation();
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
            Some(Tool::Subagents) => dock
                .agents
                .current()
                .is_some_and(|view| view.draft.read(cx).composing()),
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
            Some(Tool::Files) if !cmd && !k.modifiers.alt && !k.modifiers.control => {
                self.explorer_key(&k.key, w, cx)
            }
            Some(Tool::Document(path)) if pressed(cx, k, S::Save) => {
                self.save_document(path.clone(), cx)
            }
            Some(Tool::Browser) if k.key == "enter" => self.navigate_browser(false, w, cx),
            Some(Tool::Subagents) => self.child_key(k, w, cx),
            _ => {}
        }
        true
    }
}
