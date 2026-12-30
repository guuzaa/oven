use crate::desktop::{Desktop, Panel};
use gpui::{Context, Window};

impl Desktop {
    pub(in crate::desktop) fn restore_focus(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        // Capturing key-down alone does not block native paste or IME input.
        if self.project_review.is_some() {
            self.remember_workbench_focus(w, cx);
            self.focus.focus(w, cx);
            self.refocus = false;
            return;
        }
        if self.preview.is_some() || self.text_preview.is_some() {
            self.remember_workbench_focus(w, cx);
            self.focus.focus(w, cx);
            self.refocus = true;
            return;
        }
        if !std::mem::take(&mut self.refocus) {
            return;
        }
        if let Some(guide) = &self.guide {
            guide.focus(&self.focus, w, cx);
            return;
        }
        if self.schedules.is_some() {
            self.remember_workbench_focus(w, cx);
            let panel = self.schedules.as_ref().unwrap();
            let focus = panel
                .form
                .as_ref()
                .map(|f| f.name.read(cx).focus.clone())
                .unwrap_or_else(|| self.focus.clone());
            focus.focus(w, cx);
            return;
        }
        if let Some(editor) = &self.editor {
            editor.field.read(cx).focus.clone().focus(w, cx);
            return;
        }
        if self.sidebar.filtering {
            self.sidebar.search.read(cx).focus.clone().focus(w, cx);
            return;
        }
        let returning = if self.usage.is_some() || !self.showing_workspace() {
            self.remember_workbench_focus(w, cx);
            None
        } else {
            self.workbench_return
                .take()
                .and_then(|focus| focus.upgrade())
        };
        if self.usage.is_some() {
            self.focus.focus(w, cx);
            return;
        }
        if let Some(skills) = &self.skills {
            if let Some(market) = &skills.market
                && market.review.is_none()
            {
                market.search.read(cx).focus.clone().focus(w, cx);
            } else if let Some(form) = &skills.form
                && !skills.busy
            {
                form[0].read(cx).focus.clone().focus(w, cx);
            } else {
                self.focus.focus(w, cx);
            }
            return;
        }
        if self.preferences.open {
            if let Some(field) = &self.preferences.font_search {
                field.read(cx).focus.clone().focus(w, cx);
            } else if self.preferences.section == Some(crate::desktop::Section::Keybindings)
                && let Some(editor) = &self.preferences.shortcuts
                && editor.error.is_none()
                && !editor.dialog_open()
            {
                editor.search.read(cx).focus.clone().focus(w, cx);
            } else if self.preferences.section == Some(crate::desktop::Section::Config)
                && let Some(i) = self.preferences.cursor
                && let Some(form) = &self.preferences.config
                && let Some(field) = form.fields.get(i)
            {
                self.focus_config_field(i, field, w, cx);
                self.preferences.cursor = None;
            } else if let Some(id) = self.memory_session()
                && let Some(field) = self.sessions[&id].notes.focus()
            {
                field.read(cx).focus.clone().focus(w, cx);
            } else if let Some(ext) = &self.preferences.extension
                && ext.editing
                && !ext.busy
            {
                ext.fields[0].read(cx).focus.clone().focus(w, cx);
            } else {
                self.focus.focus(w, cx);
            }
            return;
        }
        if let Some(id) = self.side_id() {
            self.sessions[&id]
                .composer_field()
                .read(cx)
                .focus
                .clone()
                .focus(w, cx);
            return;
        }
        let Some(c) = self.active_session() else {
            self.focus.focus(w, cx);
            return;
        };
        if c.panel() == Panel::Session
            && c.dock.open
            && !c.picker_open()
            && let Some(focus) = returning
            && (focus == c.dock.focus || focus == c.dock.target(cx))
        {
            focus.focus(w, cx);
            return;
        }
        if c.panel() == Panel::Session
            && c.dock.open
            && c.pending().is_some()
            && c.dock.focus.contains_focused(w, cx)
        {
            // A background request must not turn workbench keystrokes into a response.
            return;
        }
        if c.panel() == Panel::Session && c.dock.open && self.dock_overlay(w) {
            c.dock.target(cx).focus(w, cx);
            return;
        }
        let input = match c.panel() {
            Panel::Setup => {
                if let Some(field) = &c.setup.invalid {
                    c.setup.reveal(field, w);
                    Some(field)
                } else {
                    c.setup.fields().first().copied()
                }
            }
            Panel::Session if c.model_menu => Some(&c.model),
            Panel::Models => Some(&c.model),
            Panel::Providers => Some(&c.provider_filter),
            Panel::Files | Panel::Patch | Panel::Trace => None,
            Panel::Session if c.picker_open() => None,
            Panel::Session => Some(c.composer_field()),
        };
        input
            .map(|e| e.read(cx).focus.clone())
            .unwrap_or_else(|| self.focus.clone())
            .focus(w, cx)
    }
}
