use super::bindings::pressed;
use super::menu;
use crate::desktop::preferences::GeneralControl;
use crate::desktop::{
    Desktop, Dropdown, Field, LocalSessionId, Locale, Panel, Section, Session, preferences,
    runtime, sidebar,
};
use gpui::{App, Context, Entity, KeyDownEvent, Keystroke, ScrollStrategy, Window, px};
use oven_app::keybindings::Shortcut as S;

pub(in crate::desktop) fn backwards(k: &Keystroke) -> bool {
    k.key == "up" || (k.key == "tab" && k.modifiers.shift)
}

pub(in crate::desktop) fn next_index(
    len: usize,
    current: Option<usize>,
    reverse: bool,
) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(if reverse {
        (current.unwrap_or(0) + len - 1) % len
    } else {
        current.map_or(0, |i| (i + 1) % len)
    })
}

pub(in crate::desktop) fn cycle_focus(
    fields: &[&Entity<Field>],
    reverse: bool,
    w: &mut Window,
    cx: &mut App,
) -> Option<usize> {
    let current = fields.iter().position(|f| f.read(cx).focus.is_focused(w));
    let next = next_index(fields.len(), current, reverse)?;
    fields[next].read(cx).focus.clone().focus(w, cx);
    Some(next)
}

impl Session {
    fn navigate_prompt(&mut self, k: &Keystroke) -> bool {
        let Some(prompt) = self.pending().filter(|_| self.panel() == Panel::Session) else {
            return false;
        };
        match k.key.as_str() {
            "up" | "down" if !prompt.options.is_empty() => {
                self.prompt.selected =
                    next_index(prompt.options.len(), self.prompt.selected, k.key == "up");
                if let Some(i) = self.prompt.selected {
                    self.prompt.options.scroll_to_item(i);
                }
            }
            "pageup" | "pagedown" => {
                let direction = if k.key == "pageup" { -1.0 } else { 1.0 };
                let handle = if k.modifiers.shift {
                    &self.prompt.options
                } else {
                    &self.prompt.question
                };
                let mut offset = handle.offset();
                offset.y = (offset.y - handle.bounds().size.height * direction)
                    .clamp(-handle.max_offset().y, px(0.));
                handle.set_offset(offset);
            }
            _ => return false,
        }
        true
    }
}

impl Desktop {
    fn escape_stops_side_reply(&self, c: &Session, cx: &App) -> bool {
        use oven_app::AppPhase;
        matches!(
            c.frame.levels.phase,
            AppPhase::Running { .. } | AppPhase::Awaiting { .. } | AppPhase::Compacting { .. }
        ) && c.panel() == Panel::Session
            && !c.composer.expanded
            && !c.picker_open()
            && !c.composer.mentions.open()
            && !c.reading.has_selection()
            && c.has_side_followup(cx)
            && self.visible_commands(c, cx).is_empty()
    }

    fn skip_key(
        &mut self,
        id: LocalSessionId,
        k: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let c = &self.sessions[&id];
        if k.modifiers.platform
            || k.modifiers.control
            || k.modifiers.alt
            || !c.pending().is_some_and(|p| p.free)
            || !c.can_respond(cx)
        {
            return false;
        }
        let skip = &c.prompt.skip;
        let input = &c.prompt.answer.read(cx).focus;
        match k.key.as_str() {
            "tab" if input.is_focused(w) => skip.clone().focus(w, cx),
            "tab" | "escape" if skip.is_focused(w) => input.clone().focus(w, cx),
            "enter" | "space" if skip.is_focused(w) && !k.modifiers.shift => {
                self.session_action(id, cx, Session::skip_question);
            }
            _ => return false,
        }
        cx.stop_propagation();
        cx.notify();
        true
    }

    fn overlay_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.guide.is_some() {
            self.guide_key(k, w, cx);
            return true;
        }
        if self.schedules.is_some() {
            self.schedule_key(k, w, cx);
            return true;
        }
        if self.usage.is_some() {
            self.usage_key(k, cx);
            cx.stop_propagation();
            return true;
        }
        if self.navigation.popup.is_some() {
            self.side_key(k, w, cx);
            return true;
        }
        false
    }

    fn side_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        let field = self
            .side_id()
            .map(|id| self.sessions[&id].composer_field().clone());
        if field.as_ref().is_some_and(|f| f.read(cx).composing()) {
            return;
        }
        if self.side_id().is_some_and(|id| self.skip_key(id, k, w, cx)) {
            return;
        }
        if k.key == "escape" {
            if self.side_id().is_some() && self.dismiss_selection(w) {
                self.request_refocus(cx);
            } else if let Some(id) = self.side_id()
                && self.escape_stops_side_reply(&self.sessions[&id], cx)
            {
                self.submit_side(id, true, cx);
            } else {
                self.close_side(cx);
            }
            cx.stop_propagation();
            return;
        }
        let Some(id) = self.side_id() else { return };
        let Some(field) = field.filter(|f| f.read(cx).focus.is_focused(w)) else {
            return;
        };
        let c = self.sessions.get_mut(&id).unwrap();
        if !k.modifiers.platform && !k.modifiers.control && c.navigate_prompt(k) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if pressed(cx, k, S::CompactSend) {
            self.submit_side(id, false, cx);
            cx.stop_propagation();
        } else if c.pending().is_none_or(|p| p.free) && pressed(cx, k, S::CompactBreak) {
            field.update(cx, |f, cx| f.draft_newline(true, w, cx));
            cx.stop_propagation();
        }
    }

    fn session_composing(&self, w: &Window, cx: &App) -> bool {
        self.active_session().is_some_and(|c| {
            [
                c.composer_field(),
                &c.prompt.answer,
                &c.notes.search,
                &c.notes.description,
                &c.notes.body,
                &c.provider_picker.query,
                &c.model,
            ]
            .into_iter()
            .chain(c.setup.fields())
            .any(|f| f.read(cx).focus.is_focused(w) && f.read(cx).composing())
        })
    }

    pub(in crate::desktop) fn key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let k = &e.keystroke;
        if e.is_held && matches!(k.key.as_str(), "escape" | "enter") {
            return;
        }
        #[cfg(any(target_os = "macos", windows))]
        if k.key == "escape" && k.modifiers == Default::default() && self.interrupt_browser(cx) {
            cx.stop_propagation();
            return;
        }
        if self.overlay_key(k, w, cx) {
            return;
        }
        if self.session_composing(w, cx) {
            return;
        }
        if self.editor.is_some() {
            self.editor_key(k, cx);
            return;
        }
        let cmd = if cfg!(target_os = "macos") {
            k.modifiers.platform
        } else {
            k.modifiers.control
        };
        // A modal search can temporarily lose focus to a native menu. Never
        // redirect its navigation or submission to the covered session.
        if self.sidebar.filtering {
            let search = self.sidebar.search.read(cx);
            if search.focus.is_focused(w) && search.composing() {
                return;
            }
            if k.key == "escape" {
                self.dismiss_search(w, cx);
                cx.stop_propagation();
            } else if cmd {
                self.workspace_shortcut(k, w, cx);
            } else if search.focus.is_focused(w) {
                self.search_key(k, w, cx);
            }
            return;
        }
        if self.skills.is_some() {
            if !self.workspace_shortcut(k, w, cx) {
                self.skills_key(k, w, cx);
            }
            return;
        }
        if k.key == "escape" && !cmd && self.dismiss_selection(w) {
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if k.key == "f6"
            && k.modifiers == Default::default()
            && !e.is_held
            && super::bindings::notice_key_available(cx)
            && self.open_notice_details(None, cx)
        {
            cx.stop_propagation();
            return;
        }
        if !self.in_settings() && self.dock_key(k, cmd, w, cx) {
            return;
        }
        if !cmd
            && (self.permission_key(k, cx)
                || self.active_session_mut().is_some_and(|c| c.effort_key(k)))
        {
            self.request_refocus(cx);
            cx.stop_propagation();
            return;
        }
        if let Some(c) = self.active_session_mut()
            && c.model_menu
            && !cmd
        {
            if k.key == "escape" {
                c.close_pickers();
                self.refocus = true;
            } else if !self.picker_key(k, cx) && k.key != "enter" {
                return;
            }
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.preferences.open && self.settings_search_key(k, w, cx) {
            return;
        }
        if let Some(id) = self.memory_session() {
            self.memory_key(id, k, cmd, w, cx);
            return;
        }
        if self.preferences.open {
            self.preferences_key(k, w, cx);
            return;
        }
        if self.workspace_shortcut(k, w, cx) {
            return;
        }
        if self.active.is_none() && self.focus.is_focused(w) {
            self.workspace_picker_key(k, cx);
            return;
        }
        if !cmd && self.picker_key(k, cx) {
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.in_settings() && (cmd || !matches!(k.key.as_str(), "escape" | "tab" | "enter")) {
            return;
        }
        self.session_key(k, cmd, e.is_held, w, cx);
    }

    // These commands are also available from the menu while searching.
    fn workspace_shortcut(
        &mut self,
        k: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if pressed(cx, k, S::Settings) {
            self.show_settings(cx);
        } else if self.in_settings() {
            return false;
        } else if pressed(cx, k, S::Usage) {
            self.show_usage(cx);
        } else if pressed(cx, k, S::Find) {
            self.show_search(w, cx);
        } else if pressed(cx, k, S::Open) {
            self.choose(cx);
        } else if self.active.is_some() && pressed(cx, k, S::Sidebar) {
            self.toggle_sidebar(w, cx);
        } else if let Some(c) = self.active_session()
            && pressed(cx, k, S::New)
        {
            self.open(c.root.clone(), None, cx);
        } else {
            return false;
        }
        cx.stop_propagation();
        true
    }

    fn memory_key(
        &mut self,
        id: LocalSessionId,
        k: &Keystroke,
        cmd: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let notes = &mut self.sessions.get_mut(&id).unwrap().notes;
        match k.key.as_str() {
            "escape" if notes.selected.is_none() && !notes.search.read(cx).text.is_empty() => {
                notes.search.update(cx, Field::clear);
            }
            "escape" => self.navigate_back(cx),
            "up" | "down" if !notes.busy && notes.selected.is_none() => {
                let results = &mut notes.results;
                results.cursor =
                    next_index(results.len(notes.rows.len()), results.cursor, k.key == "up");
                if let Some(position) = results.cursor {
                    notes
                        .scroll
                        .scroll_to_item(position, ScrollStrategy::Center);
                }
                cx.notify();
            }
            "enter" if !notes.busy && notes.selected.is_none() => {
                if notes.results.len(notes.rows.len()) > 0 {
                    let index = notes.results.index(notes.results.cursor.unwrap_or(0));
                    self.inspect_note(index, cx);
                }
            }
            "enter" if notes.selected.is_some() && !notes.editing => {
                notes.edit(cx);
                self.request_refocus(cx);
            }
            "c" if cmd && notes.selected.is_some() && !notes.editing => {
                self.copy_note(id, cx);
            }
            _ if pressed(cx, k, S::Save) && notes.editing => self.save_note(false, cx),
            "tab" if notes.editing => {
                cycle_focus(&[&notes.description, &notes.body], k.modifiers.shift, w, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn editor_key(&mut self, k: &Keystroke, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        if editor.field.read(cx).composing() {
            return;
        }
        match k.key.as_str() {
            "enter" => self.save_editor(cx),
            "escape" => self.close_editor(cx),
            _ => return,
        }
        cx.stop_propagation();
    }
    fn search_key(&mut self, k: &Keystroke, w: &Window, cx: &mut Context<Self>) {
        if k.key == "tab" && !k.modifiers.alt && !k.modifiers.control && !k.modifiers.platform {
            let scopes = sidebar::SEARCH_SCOPES;
            let current = scopes.iter().position(|&scope| scope == self.sidebar.scope);
            if let Some(next) = next_index(scopes.len(), current, k.modifiers.shift) {
                self.set_search_scope(scopes[next], cx);
            }
            cx.stop_propagation();
            return;
        }
        if !(matches!(k.key.as_str(), "up" | "down" | "enter")
            || (k.key == "f10" && k.modifiers.shift))
        {
            return;
        }
        cx.stop_propagation();
        use sidebar::SearchTarget;
        let actions = self.search_actions(cx);
        let groups = self.sidebar.results(&self.sessions, self.lang, cx);
        let mut current = actions
            .iter()
            .position(|key| self.sidebar.search_target == Some(SearchTarget::Action(*key)));
        let mut count = actions.len();
        for group in groups {
            if current.is_none()
                && let Some(target) = &self.sidebar.search_target
            {
                current = group.result_position(target).map(|i| count + i);
            }
            count += group.result_count();
        }
        let index = if matches!(k.key.as_str(), "enter" | "f10") {
            // A background response can remove the highlighted session. Don't
            // silently run the same keypress on the next matching result.
            if current.is_none()
                && (self.sidebar.search_target.is_some()
                    || self.sidebar.search.read(cx).text.trim().is_empty())
            {
                return;
            }
            current.unwrap_or(0)
        } else if let Some(next) = next_index(count, current, k.key == "up") {
            next
        } else {
            return;
        };
        if let Some(&key) = actions.get(index) {
            match k.key.as_str() {
                "enter" => self.run_search_action(key, w, cx),
                "f10" => return,
                _ => self.sidebar.search_target = Some(SearchTarget::Action(key)),
            }
            cx.notify();
            return;
        }
        let Some((row, group, index)) = sidebar::result_at(groups, index - actions.len()) else {
            return;
        };
        let root = &group.root;
        let item = group.sessions.get(index);
        match k.key.as_str() {
            "enter" => match item {
                Some(item) => self.select_session(item.target.clone(), cx),
                None => self.open(root.clone(), None, cx),
            },
            "f10" => {
                let subject = match item {
                    Some(item) => menu::Subject::Session(item.clone()),
                    None => menu::Subject::Workspace(root.clone()),
                };
                self.show_menu(self.sidebar.search.read(cx).bounds().bottom_left(), subject);
            }
            _ => {
                self.sidebar
                    .result_scroll
                    .scroll_to_item(row, ScrollStrategy::Nearest);
                self.sidebar.search_target = Some(group.result_target(index));
            }
        }
        cx.notify();
    }
    fn settings_search_key(
        &mut self,
        k: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let p = &self.preferences;
        let Some(field) = &p.search else { return false };
        if self.settings_dialog_open() {
            return false;
        }
        let search = field.read(cx);
        if pressed(cx, k, S::Find) {
            let focus = search.focus.clone();
            self.close_dropdown(cx);
            self.refocus = false;
            focus.focus(w, cx);
            cx.notify();
        } else if !search.focus.is_focused(w) {
            return false;
        } else if search.composing() {
            return true;
        } else {
            match k.key.as_str() {
                "escape" => self.clear_settings_search(cx),
                "down" | "up" | "tab" => {
                    let next = next_index(
                        self.settings_results(cx).len(),
                        p.search_cursor,
                        backwards(k),
                    );
                    if let Some(i) = next {
                        p.navigation_scroll.scroll_to_item(i);
                    }
                    self.preferences.search_cursor = next;
                    cx.notify();
                }
                "enter" => {
                    if let Some(&result) =
                        self.settings_results(cx).get(p.search_cursor.unwrap_or(0))
                    {
                        self.select_setting(result, cx);
                    }
                }
                _ => return true,
            }
        }
        cx.stop_propagation();
        true
    }
    fn preferences_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        if self.preferences.section == Some(Section::Keybindings) {
            return self.shortcut_key(k, w, cx);
        }
        if let Some(ext) = &self.preferences.extension
            && ext.editing
        {
            let fields: Vec<_> = if let Some(form) = &ext.server {
                form.fields()
                    .iter()
                    .map(|&(index, _)| &ext.fields[index])
                    .collect()
            } else {
                ext.fields.iter().collect()
            };
            if fields.iter().any(|f| f.read(cx).composing()) {
                return;
            }
            match k.key.as_str() {
                _ if pressed(cx, k, S::Save) => self.save_extension(cx),
                "tab" => {
                    cycle_focus(&fields, k.modifiers.shift, w, cx);
                }
                "escape" => self.edit_extension(false, cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        let p = &self.preferences;
        if let Some(field) = &p.font_search
            && field.read(cx).composing()
        {
            return;
        }
        let fields = p
            .config
            .as_ref()
            .filter(|_| p.section == Some(Section::Config) && !p.busy)
            .map(|form| &form.fields);
        if fields.is_some_and(|fields| fields.iter().any(|f| f.read(cx).composing())) {
            return;
        }
        let has_workspace = self.active.is_some();
        let choices = match p.section {
            None => Section::available(has_workspace).count(),
            Some(Section::Storage) if p.storage.pending.is_none() => {
                runtime::storage::Cleanup::ALL.len() + 1
            }
            Some(Section::About) => preferences::ABOUT_LINKS.len() + 2,
            Some(Section::Browser) if cx.global::<runtime::preferences::General>().browser_use => {
                preferences::BROWSER_OPTIONS.len()
            }
            Some(Section::Browser) => 1,
            Some(Section::Plugins) if cfg!(any(target_os = "macos", windows)) => 1,
            Some(Section::General) => match p.dropdown {
                Some(Dropdown::Preset) => oven_ui::Preset::ALL.len(),
                Some(Dropdown::Font) => self.font_options(cx).len(),
                Some(Dropdown::Language) => Locale::ALL.len(),
                Some(Dropdown::Mode) => self.preference_modes().len() + 1,
                Some(Dropdown::Steps | Dropdown::Replies) => 2,
                None => GeneralControl::ALL.len(),
            },
            _ => 0,
        };
        match k.key.as_str() {
            "escape" if p.dropdown.is_some() => {
                self.close_dropdown(cx);
                self.refocus = true;
            }
            "escape" => self.navigate_back(cx),
            "up" | "down" | "tab" if choices > 0 => {
                let reverse = backwards(k);
                let mut next = next_index(choices, p.cursor, reverse);
                if p.section == Some(Section::General) && p.dropdown.is_none() {
                    let g = cx.global::<runtime::preferences::General>();
                    while next.is_some_and(|i| !GeneralControl::ALL[i].enabled(g)) {
                        next = next_index(choices, next, reverse);
                    }
                }
                if p.section == Some(Section::Storage) {
                    while next.is_some_and(|i| !p.storage.enabled(i)) {
                        next = next_index(choices, next, reverse);
                    }
                }
                if p.dropdown == Some(Dropdown::Font)
                    && let Some(i) = next
                {
                    p.font_scroll.scroll_to_item(i);
                }
                if let Some(i) = next {
                    if p.section.is_none() {
                        p.navigation_scroll.scroll_to_item(i);
                    } else if p.section == Some(Section::General) && p.dropdown.is_none() {
                        p.reveal_general(i);
                    }
                }
                self.preferences.cursor = next;
                cx.notify();
            }
            "enter" if choices > 0 => {
                let Some(i) = p.cursor else { return };
                match p.section {
                    None => {
                        if let Some(section) = Section::available(has_workspace).nth(i) {
                            self.show_section(section, cx)
                        }
                    }
                    Some(Section::Storage) => self.activate_storage(i, w, cx),
                    Some(Section::About) => match preferences::ABOUT_LINKS.get(i) {
                        Some(url) => cx.open_url(url),
                        None if i == preferences::ABOUT_LINKS.len() => self.toggle_auto_updates(cx),
                        None => self.activate_update(w, cx),
                    },
                    Some(Section::Browser) => self.toggle_browser_option(i, cx),
                    Some(Section::Plugins) => self.show_section(Section::Browser, cx),
                    _ if p.dropdown.is_some() => self.choose_option(i, cx),
                    _ => self.activate_general(GeneralControl::ALL[i], cx),
                }
            }
            "tab" if p.section == Some(Section::Models) => {
                if backwards(k) {
                    w.focus_prev(cx);
                } else {
                    w.focus_next(cx);
                }
            }
            _ if p.section != Some(Section::Config) => return,
            _ if pressed(cx, k, S::Save) => self.config_task(true, cx),
            "enter"
                if fields.is_some_and(|fields| {
                    fields.iter().any(|f| f.read(cx).focus.is_focused(w))
                }) =>
            {
                self.config_task(true, cx)
            }
            "tab" => self.tab_config(k.modifiers.shift, w, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
    pub(in crate::desktop) fn toggle_sidebar(&mut self, w: &Window, cx: &mut Context<Self>) {
        if self.compact_agents(w) {
            self.active_session_mut().unwrap().dock.set_open(false);
            self.refocus = true;
            if self.sidebar.open {
                cx.notify();
                return;
            }
        }
        let open = !self.sidebar.open;
        self.dismiss_search(w, cx);
        self.sidebar.open = open;
        self.remember_layout(cx, |layout| layout.sidebar_open = open);
        cx.notify();
    }

    fn session_key(
        &mut self,
        k: &Keystroke,
        cmd: bool,
        held: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(i) = self.active else { return };
        if self.skip_key(i, k, w, cx) {
            return;
        }
        let c = self.sessions.get_mut(&i).unwrap();
        if c.panel() == Panel::Session
            && !c.picker_open()
            && c.pending().is_some()
            && !c.prompt.answer.read(cx).focus.is_focused(w)
            && matches!(k.key.as_str(), "up" | "down" | "enter")
        {
            return;
        }
        if c.pending().is_none() && c.panel() == Panel::Session && !c.picker_open() {
            let (submit, newline) = if c.composer.expanded {
                (S::ExpandedSend, S::ExpandedBreak)
            } else {
                (S::CompactSend, S::CompactBreak)
            };
            if pressed(cx, k, submit) {
                cx.stop_propagation();
                if held {
                    return;
                }
                if c.composer.edit.is_some() {
                    self.confirm_message_edit(cx);
                } else if !self.activate_typed_command(i, w, cx) {
                    self.session_action(i, cx, Session::send);
                }
                cx.notify();
                return;
            }
            if pressed(cx, k, newline) {
                let literal = !c.composer.expanded || k.modifiers.shift;
                c.composer
                    .input()
                    .update(cx, |field, cx| field.draft_newline(literal, w, cx));
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if k.key == "enter" {
                return;
            }
        }
        if cmd {
            if k.key == "c" && self.reading_focused(w) {
                self.copy_reading(None, cx);
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if let Some(index) = c.mode_cursor {
            match k.key.as_str() {
                "escape" => c.mode_cursor = None,
                "up" | "down" => {
                    c.mode_cursor = next_index(c.frame.modes.len(), Some(index), k.key == "up");
                    if let Some(next) = c.mode_cursor {
                        c.mode_scroll.scroll_to_item(next);
                    }
                }
                "enter" => {
                    if let Some(&mode) = c.frame.modes.get(index) {
                        c.select_mode(mode);
                    }
                }
                _ => return,
            }
            self.refocus = true;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        match k.key.as_str() {
            _ if c.navigate_prompt(k) => {}
            "escape" if c.composer.expanded => {
                c.composer.expanded = false;
                self.refocus = true;
            }
            "escape" if c.panel() != Panel::Session => {
                self.navigate_back(cx);
            }
            "escape" if c.composer.edit.is_some() && c.pending().is_none() => {
                self.cancel_message_edit(cx);
            }
            "escape" => c.cancel(),
            "tab" if c.panel() == Panel::Setup => {
                let fields = c.setup.fields();
                if let Some(next) = cycle_focus(&fields, k.modifiers.shift, w, cx) {
                    c.setup.reveal(fields[next], w);
                }
            }
            "enter" if !k.modifiers.shift => {
                self.session_action(i, cx, Session::send);
            }
            "pageup" | "pagedown"
                if matches!(c.panel(), Panel::Session | Panel::Files | Panel::Patch) =>
            {
                let direction = if k.key == "pageup" { -1.0 } else { 1.0 };
                let distance = w.viewport_size().height * 0.55 * direction;
                match c.panel() {
                    Panel::Patch => c.patch.list.scroll_by(distance),
                    Panel::Files => c.files.state.scroll_by(distance),
                    _ => c.scroll_transcript_by(distance),
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify()
    }
}

#[cfg(test)]
mod tests {
    use super::next_index;

    #[test]
    fn keyboard_selection_starts_at_either_end_and_wraps() {
        assert_eq!(next_index(0, None, true), None);
        assert_eq!(next_index(3, None, false), Some(0));
        assert_eq!(next_index(3, None, true), Some(2));
        assert_eq!(next_index(3, Some(2), false), Some(0));
        assert_eq!(next_index(3, Some(0), true), Some(2));
    }
}
