use super::*;
impl WindowCheck {
    pub(super) fn navigation(
        &mut self,
        desktop: &mut Desktop,
        w: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> Option<bool> {
        let active = desktop.active?;
        let chat = desktop.chats.get_mut(&active)?;
        *self = match *self {
            Self::ModelPreferences => {
                if desktop.preferences.section != Some(Section::Models) {
                    return Some(false);
                }
                let choice = chat.frame.levels.models[1].clone();
                desktop.activate_model(&choice, cx);
                Self::ModelParameters
            }
            Self::ModelParameters => {
                if !chat.in_settings()
                    || chat.panel() != Panel::Setup
                    || chat.setup.preset != Some(oven_llm::ProviderName::DeepSeek)
                    || chat.setup.model.read(cx).text != "example"
                    || chat.frame.levels.model != "openai/example"
                {
                    return Some(false);
                }
                desktop.navigate_back(cx);
                if !desktop.preferences.open || desktop.preferences.section != Some(Section::Models)
                {
                    return Some(false);
                }
                desktop.open_panel(Panel::Providers, cx);
                Self::SettingsProviders
            }
            Self::SettingsProviders => {
                if desktop.preferences.open || chat.panel() != Panel::Providers {
                    return Some(false);
                }
                chat.model.update(cx, |f, cx| f.set("example".into(), cx));
                desktop.open_panel(Panel::Models, cx);
                Self::SettingsModels
            }
            Self::SettingsModels => {
                if chat.panel() != Panel::Models || !chat.in_settings() {
                    return Some(false);
                }
                desktop.key(&key("enter"), w, cx);
                if desktop.chats[&active].panel() != Panel::Models {
                    return Some(false);
                }
                desktop.key(&key("up"), w, cx);
                desktop.key(&key("enter"), w, cx);
                let chat = &desktop.chats[&active];
                if chat.panel() != Panel::Setup || chat.setup.provider.read(cx).text != "deepseek" {
                    return Some(false);
                }
                desktop.key(&key("escape"), w, cx);
                if desktop.chats[&active].panel() != Panel::Models
                    || !desktop.chats[&active].in_settings()
                {
                    return Some(false);
                }
                desktop.key(&key("escape"), w, cx);
                Self::BackToProviders
            }
            Self::BackToProviders => {
                if chat.panel() != Panel::Providers || !chat.in_settings() {
                    return Some(false);
                }
                desktop.navigate_back(cx);
                Self::BackToSettings
            }
            Self::BackToSettings => {
                if !desktop.preferences.open
                    || desktop.preferences.section != Some(Section::Models)
                    || desktop.preferences.expanded_provider.as_deref() != Some("OpenAI")
                {
                    return Some(false);
                }
                desktop.key(&key("escape"), w, cx);
                Self::SettingsHome
            }
            Self::SettingsHome => {
                if !desktop.preferences.open || desktop.preferences.section.is_some() {
                    return Some(false);
                }
                desktop.key(&key("escape"), w, cx);
                Self::BackFromSettings
            }
            Self::BackFromSettings => {
                if desktop.preferences.open
                    || chat.panel() != Panel::Models
                    || !chat.model.read(cx).focus.is_focused(w)
                {
                    return Some(false);
                }
                desktop.show_settings(cx);
                desktop.show_section(Section::Models, cx);
                desktop.open_panel(Panel::Providers, cx);
                Self::CloseSettingsDialog
            }
            Self::CloseSettingsDialog => {
                if !chat.in_settings() || chat.panel() != Panel::Providers {
                    return Some(false);
                }
                desktop.close_settings(cx);
                Self::SettingsClosed
            }
            Self::SettingsClosed => {
                if desktop.preferences.open || chat.in_settings() || chat.panel() != Panel::Models {
                    return Some(false);
                }
                if !std::env::args_os()
                    .nth(3)
                    .is_some_and(|a| a == "--check-upgrade")
                {
                    return Some(true);
                }
                let root = chat.root.clone();
                desktop.open(root, Some("upgrade-fixture".into()), cx);
                Self::Restored
            }
            _ => unreachable!("unexpected window check step {self:?}"),
        };
        cx.notify();
        None
    }
}
