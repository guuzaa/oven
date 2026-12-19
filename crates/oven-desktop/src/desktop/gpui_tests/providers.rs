use super::*;

// Capture form submissions without writing any configuration or contacting a provider.
fn setup_command(chat: &mut Chat, cx: &mut Context<Desktop>) -> Option<String> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let worker = std::mem::replace(&mut chat.tx, tx);
    chat.send(cx);
    chat.send(cx);
    chat.tx = worker;
    match rx.try_recv().ok()? {
        Command::Submit {
            input: oven_app::Input::Slash { name, args },
        } if name == "setup" && rx.try_recv().is_err() => Some(args),
        _ => None,
    }
}

#[gpui::test]
fn provider_validation_reveals_invalid_field_and_preserves_retry(cx: &mut TestAppContext) {
    // Given a new provider form, switch from a preset to a custom provider.
    let mut ui = Ui::new(cx);
    ui.chat(|chat, _, _| {
        chat.switch_panel(Panel::Providers);
    });
    ui.chat(|chat, _, cx| {
        chat.configure(oven_llm::ProviderName::DeepSeek, cx);
    });
    ui.chat(|chat, _, cx| {
        assert_eq!(chat.setup.provider.read(cx).text, "deepseek");
        chat.configure(oven_llm::ProviderName::Custom(String::new()), cx);
    });
    ui.step(|desktop, w, cx| {
        let active = desktop.active.unwrap();
        let chat = desktop.chats.get_mut(&active).unwrap();
        assert!(chat.setup.endpoint.read(cx).text.is_empty());
        assert!(chat.setup.model.read(cx).text.is_empty());
        // When the endpoint is invalid.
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
        assert!(secret_ok);
        assert!(setup_command(chat, cx).is_none());
        assert!(chat.error().is_some());
        desktop.refocus = true;
    });
    ui.chat(|chat, w, cx| {
        // Then the invalid field is focused and visible.
        let field = chat.setup.endpoint.read(cx);
        let viewport = chat.setup.scroll.bounds();
        assert!(field.focus.is_focused(w));
        assert!(field.bounds().top() >= viewport.top());
        assert!(field.bounds().bottom() <= viewport.bottom());
        chat.setup
            .endpoint
            .update(cx, |f, cx| f.set("http://127.0.0.1/v1".into(), cx));
        assert!(setup_command(chat, cx).is_some_and(|s| s.contains("api_key=dummy")));
        // When the provider rejects the first key.
        let mut frame = chat.frame.clone();
        frame.commands_processed += 1;
        frame.error = Some(Arc::new("API key rejected".to_owned().into()));
        chat.update(frame, cx);
    });
    ui.chat(|chat, _, cx| {
        // Then retrying keeps the draft and clears the secret on success.
        assert_eq!(chat.panel(), Panel::Setup);
        assert!(!chat.setup.configuring);
        assert!(chat.error().is_some());
        assert_eq!(chat.setup.key.read(cx).text, "dummy");
        assert_eq!(chat.setup.endpoint.read(cx).text, "http://127.0.0.1/v1");
        assert_eq!(chat.setup.model.read(cx).text, "local");
        chat.setup
            .key
            .update(cx, |f, cx| f.set("corrected".into(), cx));
        assert!(setup_command(chat, cx).is_some_and(|s| s.contains("api_key=corrected")));
        let mut frame = chat.frame.clone();
        frame.commands_processed += 1;
        frame.error = None;
        frame.notice = Some(("已保存".into(), std::time::Instant::now()));
        frame.levels.provider.has_api_key = true;
        chat.update(frame, cx);
        assert_eq!(chat.panel(), Panel::Chat);
        assert!(chat.setup.key.read(cx).text.is_empty());
        assert_eq!(chat.composer.draft.read(cx).text, "第一条消息");
    });
}

#[gpui::test]
fn settings_navigation_restores_model_panel_and_focus(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.chat(|chat, _, _| {
        // Given two models and an open model panel.
        chat.frame.levels.models = ["openai/example", "deepseek/example"]
            .into_iter()
            .map(|id| oven_app::ModelChoice {
                id: id.into(),
                provider: oven_llm::ProviderName::from(id.split_once('/').unwrap().0).to_string(),
                effort_support: Default::default(),
            })
            .collect();
        chat.frame.levels.model = "openai/example".into();
        chat.switch_panel(Panel::Models);
    });
    ui.step(|desktop, _, cx| {
        // When settings opens a nested provider form.
        desktop.show_settings(cx);
        desktop.show_section(Section::Models, cx);
        desktop.preferences.expanded_provider = Some("OpenAI".into());
    });
    ui.step(|desktop, _, cx| {
        let active = desktop.active.unwrap();
        let chat = desktop.chats.get_mut(&active).unwrap();
        assert_eq!(desktop.preferences.section, Some(Section::Models));
        let choice = chat.frame.levels.models[1].clone();
        desktop.activate_model(&choice, cx);
    });
    ui.step(|desktop, _, cx| {
        let active = desktop.active.unwrap();
        let chat = desktop.chats.get_mut(&active).unwrap();
        assert!(chat.in_settings());
        assert_eq!(chat.panel(), Panel::Setup);
        assert_eq!(chat.setup.preset, Some(oven_llm::ProviderName::DeepSeek));
        assert_eq!(chat.setup.model.read(cx).text, "example");
        assert_eq!(chat.frame.levels.model, "openai/example");
        desktop.navigate_back(cx);
        assert!(desktop.preferences.open);
        assert_eq!(desktop.preferences.section, Some(Section::Models));
        desktop.open_panel(Panel::Providers, cx);
    });
    ui.step(|desktop, _, cx| {
        let active = desktop.active.unwrap();
        let chat = desktop.chats.get_mut(&active).unwrap();
        assert!(!desktop.preferences.open);
        assert_eq!(chat.panel(), Panel::Providers);
        chat.model.update(cx, |f, cx| f.set("example".into(), cx));
        desktop.open_panel(Panel::Models, cx);
    });
    ui.step(|desktop, w, cx| {
        let active = desktop.active.unwrap();
        let chat = desktop.chats.get_mut(&active).unwrap();
        assert_eq!(chat.panel(), Panel::Models);
        assert!(chat.in_settings());
        desktop.key(&key("enter"), w, cx);
        assert_eq!(desktop.chats[&active].panel(), Panel::Models);
        desktop.key(&key("up"), w, cx);
        desktop.key(&key("enter"), w, cx);
        let chat = &desktop.chats[&active];
        assert_eq!(chat.panel(), Panel::Setup);
        assert_eq!(chat.setup.provider.read(cx).text, "deepseek");
        desktop.key(&key("escape"), w, cx);
        assert_eq!(desktop.chats[&active].panel(), Panel::Models);
        assert!(desktop.chats[&active].in_settings());
        desktop.key(&key("escape"), w, cx);
    });
    ui.step(|desktop, _, cx| {
        let active = desktop.active.unwrap();
        let chat = desktop.chats.get_mut(&active).unwrap();
        assert_eq!(chat.panel(), Panel::Providers);
        assert!(chat.in_settings());
        desktop.navigate_back(cx);
    });
    ui.step(|desktop, w, cx| {
        assert!(desktop.preferences.open);
        assert_eq!(desktop.preferences.section, Some(Section::Models));
        assert_eq!(
            desktop.preferences.expanded_provider.as_deref(),
            Some("OpenAI")
        );
        desktop.key(&key("escape"), w, cx);
    });
    ui.step(|desktop, w, cx| {
        assert!(desktop.preferences.open);
        assert!(desktop.preferences.section.is_none());
        desktop.key(&key("escape"), w, cx);
    });
    ui.step(|desktop, w, cx| {
        let active = desktop.active.unwrap();
        let chat = desktop.chats.get_mut(&active).unwrap();
        assert!(!desktop.preferences.open);
        assert_eq!(chat.panel(), Panel::Models);
        // Then backing out restores focus to the original model filter.
        assert!(chat.model.read(cx).focus.is_focused(w));
        desktop.show_settings(cx);
        desktop.show_section(Section::Models, cx);
        desktop.open_panel(Panel::Providers, cx);
    });
    ui.step(|desktop, _, cx| {
        let active = desktop.active.unwrap();
        let chat = desktop.chats.get_mut(&active).unwrap();
        assert!(chat.in_settings());
        assert_eq!(chat.panel(), Panel::Providers);
        desktop.close_settings(cx);
    });
    ui.step(|desktop, _, _| {
        let active = desktop.active.unwrap();
        let chat = desktop.chats.get_mut(&active).unwrap();
        assert!(!desktop.preferences.open);
        assert!(!chat.in_settings());
        assert_eq!(chat.panel(), Panel::Models);
    });
}

#[gpui::test]
fn search_featured_provider_and_submit_defaults(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|desktop, _, cx| desktop.open_panel(Panel::Providers, cx));
    ui.chat(|chat, w, cx| {
        assert!(chat.provider_filter.read(cx).focus.is_focused(w));
        chat.provider_filter
            .update(cx, |f, cx| f.set("MiMo".into(), cx));
    });
    ui.step(|desktop, w, cx| desktop.key(&key("enter"), w, cx));
    ui.chat(|chat, _, cx| {
        assert_eq!(chat.panel(), Panel::Setup);
        assert_eq!(chat.setup.provider.read(cx).text, "xiaomi");
        assert_eq!(chat.setup.model.read(cx).text, "mimo-v2.6-pro");
        chat.setup
            .key
            .update(cx, |f, cx| f.set("example".into(), cx));
        let args = setup_command(chat, cx).unwrap();
        assert!(args.contains("base_url=https://api.xiaomimimo.com/v1"));
        assert!(args.contains("protocol=completions"));
    });
}
