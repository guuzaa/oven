use super::*;
use crate::desktop::Dropdown;
fn check_config_draft(desktop: &mut Desktop, cx: &mut Context<Desktop>) -> bool {
    let Some(form) = &desktop.preferences.config else {
        return false;
    };
    let field = form.fields[0].clone();
    let original = field.read(cx).text.clone();
    field.update(cx, |f, cx| f.set("42".into(), cx));
    desktop.show_section(Section::General, cx);
    desktop.show_section(Section::Config, cx);
    let kept = !desktop.preferences.busy
        && desktop
            .preferences
            .config
            .as_ref()
            .is_some_and(|form| form.fields[0] == field && field.read(cx).text == "42");
    field.update(cx, |f, cx| f.set(original, cx));
    kept
}

impl WindowCheck {
    pub(super) fn settings(
        &mut self,
        desktop: &mut Desktop,
        w: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> Option<bool> {
        *self = match *self {
            Self::Settings => {
                if !desktop.preferences.open
                    || desktop.preferences.section.is_some()
                    || desktop.preferences.config.is_some()
                    || desktop.preferences.busy
                {
                    return Some(false);
                }
                desktop.key(&key("down"), w, cx);
                desktop.key(&key("enter"), w, cx);
                Self::Languages
            }
            Self::Languages => {
                if desktop.preferences.section != Some(Section::General) {
                    return Some(false);
                }
                desktop.key(&key("down"), w, cx);
                desktop.key(&key("enter"), w, cx);
                Self::ModeDropdown
            }
            Self::ModeDropdown => {
                if desktop.preferences.dropdown != Some(Dropdown::Mode) {
                    return Some(false);
                }
                // Only change saved defaults in the disposable render fixture.
                if desktop.render_check.is_none() {
                    desktop.key(&key("escape"), w, cx);
                } else if w.viewport_size().width == px(780.)
                    && w.viewport_size().height == px(580.)
                {
                    left_click(gpui::point(px(650.), px(190.)), w, cx);
                } else {
                    desktop.key(&key("down"), w, cx);
                    desktop.key(&key("enter"), w, cx);
                }
                Self::ModeSelected
            }
            Self::ModeSelected => {
                if desktop.preferences.dropdown.is_some() {
                    return Some(false);
                }
                if desktop.render_check.is_some() {
                    if cx.global::<crate::runtime::preferences::General>().mode
                        != Some(AgentMode::Ask)
                    {
                        return Some(false);
                    }
                    desktop.key(&key("enter"), w, cx);
                    desktop.key(&key("up"), w, cx);
                    desktop.key(&key("enter"), w, cx);
                }
                desktop.key(&key("down"), w, cx);
                desktop.key(&key("enter"), w, cx);
                Self::LanguageDropdown
            }
            Self::LanguageDropdown => {
                if desktop.preferences.dropdown != Some(Dropdown::Language) {
                    return Some(false);
                }
                desktop.key(&key("down"), w, cx);
                desktop.key(&key("up"), w, cx);
                if desktop
                    .preferences
                    .cursor
                    .map(|i| crate::desktop::Locale::ALL[i])
                    != Some(desktop.lang)
                {
                    return Some(false);
                }
                desktop.key(&key("enter"), w, cx);
                if desktop.preferences.dropdown.is_some() {
                    return Some(false);
                }
                desktop.key(&key("escape"), w, cx);
                desktop.key(&key("down"), w, cx);
                desktop.key(&key("down"), w, cx);
                desktop.key(&key("enter"), w, cx);
                Self::Config
            }
            Self::Config => {
                if desktop.preferences.busy {
                    return None;
                }
                if desktop.preferences.section != Some(Section::Config)
                    || !check_config_draft(desktop, cx)
                {
                    return Some(false);
                }
                desktop.key(&key("escape"), w, cx);
                desktop.key(&key("tab"), w, cx);
                desktop.key(&key("enter"), w, cx);
                Self::Plugins
            }
            Self::Plugins => {
                if desktop.preferences.section != Some(Section::Plugins) {
                    return Some(false);
                }
                desktop.key(&key("escape"), w, cx);
                desktop.key(&key("down"), w, cx);
                desktop.key(&key("enter"), w, cx);
                Self::Extension(Section::Mcp)
            }
            _ => unreachable!("unexpected window check step {self:?}"),
        };
        cx.notify();
        None
    }
    pub(super) fn check_extensions(
        &mut self,
        desktop: &mut Desktop,
        w: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> Option<bool> {
        *self = match *self {
            Self::Extension(section) => {
                if desktop.preferences.section != Some(section) {
                    return Some(false);
                }
                let ext = desktop.preferences.extension.as_ref()?;
                if ext.busy {
                    return None;
                }
                if ext.status.is_some() {
                    return Some(false);
                }
                if section == Section::Mcp {
                    desktop.edit_server(None, cx);
                    Self::ServerForm
                } else {
                    desktop.edit_extension(true, cx);
                    Self::ExtensionEditor(section)
                }
            }
            Self::ServerForm => {
                let ext = desktop.preferences.extension.as_ref()?;
                if ext.server.as_ref()?.remote || !ext.fields[0].read(cx).focus.is_focused(w) {
                    return Some(false);
                }
                desktop.key(&key("tab"), w, cx);
                if !desktop.preferences.extension.as_ref()?.fields[1]
                    .read(cx)
                    .focus
                    .is_focused(w)
                {
                    return Some(false);
                }
                if w.viewport_size() == gpui::size(px(780.), px(580.)) {
                    left_click(gpui::point(px(600.), px(157.)), w, cx);
                    Self::RemoteForm
                } else {
                    Self::CheckForm
                }
            }
            Self::RemoteForm => {
                let ext = desktop.preferences.extension.as_ref()?;
                if !ext.server.as_ref()?.remote {
                    return Some(false);
                }
                desktop.key(&key("tab"), w, cx);
                if !desktop.preferences.extension.as_ref()?.fields[3]
                    .read(cx)
                    .focus
                    .is_focused(w)
                {
                    return Some(false);
                }
                Self::CheckForm
            }
            Self::CheckForm => {
                desktop.save_extension(cx);
                if desktop.preferences.extension.as_ref()?.status != Some(Key::McpBadName) {
                    return Some(false);
                }
                desktop.key(&key("escape"), w, cx);
                desktop.edit_extension(true, cx);
                Self::ExtensionEditor(Section::Mcp)
            }
            Self::ExtensionEditor(section) => {
                let ext = desktop.preferences.extension.as_ref()?;
                if !ext.editing || !ext.fields[0].read(cx).focus.is_focused(w) {
                    return Some(false);
                }
                desktop.key(&key("escape"), w, cx);
                desktop.key(&key("escape"), w, cx);
                desktop.key(&key("down"), w, cx);
                if section == Section::Mcp {
                    desktop.key(&key("enter"), w, cx);
                    Self::Extension(Section::Skills)
                } else {
                    desktop.key(&key("down"), w, cx);
                    desktop.key(&key("down"), w, cx);
                    desktop.key(&key("enter"), w, cx);
                    desktop.preferences.expanded_provider = Some("OpenAI".into());
                    Self::ModelPreferences
                }
            }
            _ => unreachable!("unexpected window check step {self:?}"),
        };
        cx.notify();
        None
    }
}
