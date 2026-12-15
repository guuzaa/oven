use super::*;
impl WindowCheck {
    pub(super) fn settings(
        &mut self,
        desktop: &mut Desktop,
        w: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> Option<bool> {
        *self = match *self {
            Self::Settings => {
                if !desktop.preferences.open || desktop.preferences.section.is_some() {
                    return Some(false);
                }
                desktop.key(&key("down"), w, cx);
                desktop.key(&key("enter"), w, cx);
                Self::Languages
            }
            Self::Languages => {
                if desktop.preferences.section != Some(Section::Language) {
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
                desktop.key(&key("escape"), w, cx);
                desktop.key(&key("down"), w, cx);
                desktop.key(&key("down"), w, cx);
                desktop.key(&key("enter"), w, cx);
                Self::Config
            }
            Self::Config => {
                if desktop.preferences.section != Some(Section::Config) {
                    return Some(false);
                }
                desktop.key(&key("escape"), w, cx);
                desktop.key(&key("tab"), w, cx);
                desktop.key(&key("enter"), w, cx);
                Self::Environment
            }
            Self::Environment => {
                if desktop.preferences.section != Some(Section::Environment) {
                    return Some(false);
                }
                desktop.key(&key("escape"), w, cx);
                desktop.key(&key("down"), w, cx);
                desktop.key(&key("enter"), w, cx);
                Self::Extension(Section::Mcp)
            }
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
                desktop.edit_extension(true, cx);
                Self::ExtensionEditor(section)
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
