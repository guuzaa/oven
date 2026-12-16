use super::*;
impl WindowCheck {
    pub(super) fn providers(
        &mut self,
        desktop: &mut Desktop,
        w: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> Option<bool> {
        let active = desktop.active?;
        let chat = desktop.chats.get_mut(&active)?;
        *self = match *self {
            Self::Providers => {
                chat.configure(oven_llm::ProviderName::DeepSeek, cx);
                Self::Preset
            }
            Self::Preset => {
                if chat.setup.provider.read(cx).text != "deepseek" {
                    return Some(false);
                }
                chat.configure(oven_llm::ProviderName::Custom(String::new()), cx);
                Self::Custom
            }
            Self::Custom => {
                if !chat.setup.endpoint.read(cx).text.is_empty()
                    || !chat.setup.model.read(cx).text.is_empty()
                {
                    return Some(false);
                }
                for (field, value) in [
                    (&chat.setup.provider, "fixture"),
                    (&chat.setup.key, "dummy"),
                    (&chat.setup.model, "local"),
                    (&chat.setup.endpoint, "http://example:bad"),
                    (&chat.composer.draft, "第一条消息"),
                ] {
                    field.update(cx, |f, cx| f.set(value.to_owned(), cx));
                }
                let secret_ok = chat.setup.key.update(cx, |field, cx| {
                    field.replace_text_in_range(None, "1", w, cx);
                    field.key(&key(UNDO), w, cx);
                    let unchanged = field.text == "dummy1";
                    field.set("dummy".into(), cx);
                    unchanged
                });
                if !secret_ok || setup_command(chat, cx).is_some() || chat.error().is_none() {
                    return Some(false);
                }
                desktop.refocus = true;
                Self::InvalidEndpoint
            }
            Self::InvalidEndpoint => {
                let field = chat.setup.endpoint.read(cx);
                let viewport = chat.setup.scroll.bounds();
                if !field.focus.is_focused(w)
                    || field.bounds().top() < viewport.top()
                    || field.bounds().bottom() > viewport.bottom()
                {
                    return Some(false);
                }
                chat.setup
                    .endpoint
                    .update(cx, |f, cx| f.set("http://127.0.0.1/v1".into(), cx));
                if !setup_command(chat, cx).is_some_and(|s| s.contains("api_key=dummy")) {
                    return Some(false);
                }
                let mut frame = chat.frame.clone();
                frame.commands_processed += 1;
                frame.error = Some(Arc::new("API key rejected".to_owned().into()));
                chat.update(frame, cx);
                Self::Rejected
            }
            Self::Rejected => {
                if chat.panel() != Panel::Setup
                    || chat.setup.configuring
                    || chat.error().is_none()
                    || chat.setup.key.read(cx).text != "dummy"
                    || chat.setup.endpoint.read(cx).text != "http://127.0.0.1/v1"
                    || chat.setup.model.read(cx).text != "local"
                {
                    return Some(false);
                }
                chat.setup
                    .key
                    .update(cx, |f, cx| f.set("corrected".into(), cx));
                if !setup_command(chat, cx).is_some_and(|s| s.contains("api_key=corrected")) {
                    return Some(false);
                }
                let mut frame = chat.frame.clone();
                frame.commands_processed += 1;
                frame.error = None;
                frame.notice = Some(("已保存".into(), std::time::Instant::now()));
                frame.levels.provider.has_api_key = true;
                chat.update(frame, cx);
                if chat.panel() != Panel::Chat
                    || !chat.setup.key.read(cx).text.is_empty()
                    || chat.composer.draft.read(cx).text != "第一条消息"
                {
                    return Some(false);
                }
                chat.frame.levels.models = ["openai/example", "deepseek/example"]
                    .into_iter()
                    .map(|id| oven_app::ModelChoice {
                        id: id.into(),
                        provider: oven_llm::ProviderName::from(id.split_once('/').unwrap().0)
                            .to_string(),
                        effort_support: Default::default(),
                    })
                    .collect();
                chat.frame.levels.model = "openai/example".into();
                chat.switch_panel(Panel::Models);
                Self::Models
            }
            Self::Models => {
                if let Some(check) = &mut desktop.render_check {
                    check.stage = Some("settings-enter");
                }
                desktop.show_settings(cx);
                Self::Settings
            }
            _ => unreachable!("unexpected window check step {self:?}"),
        };
        cx.notify();
        None
    }
}
