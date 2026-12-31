use super::*;

// Capture form submissions without writing any configuration or contacting a provider.
fn setup_command(session: &mut Session, cx: &mut Context<Desktop>) -> Option<String> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let worker = std::mem::replace(&mut session.tx, tx);
    session.send(cx);
    session.send(cx);
    session.tx = worker;
    match rx.try_recv().ok()? {
        Command::Submit {
            input: oven_app::Input::Slash { name, args },
        } if name == "setup" && rx.try_recv().is_err() => Some(args),
        _ => None,
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn fallback_model_stays_unselected_until_setup(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_accessibility_activation();
    ui.step(|d, _, cx| {
        d.observe_composer(d.active.unwrap(), cx);
        let levels = &mut d.active_session_mut().unwrap().frame.levels;
        levels.model = "deepseek/deepseek-v4-flash".into();
        levels.provider.name = Some("deepseek".into());
        levels.models.push(oven_app::ModelChoice {
            id: levels.model.clone(),
            provider: "deepseek".into(),
            supports_vision: None,
            effort_support: oven_llm::EffortSupport::Toggle,
        });
    });
    let labels = |ui: &mut Ui| {
        ui.cx.update(|w, cx| {
            w.simulate_next_frame(cx);
            let tree: serde_json::Value =
                serde_json::from_str(&w.debug_a11y_tree_json().unwrap()).unwrap();
            tree["nodes"]
                .as_object()
                .unwrap()
                .values()
                .filter_map(|node| node["aria"]["label"].as_str().map(str::to_owned))
                .collect::<Vec<_>>()
        })
    };
    let before = labels(&mut ui);
    assert!(before.iter().any(|s| s == Locale::En.get(Key::Models)));
    assert!(
        before
            .iter()
            .any(|s| s == Locale::En.get(Key::DraftBeforeSetup))
    );
    assert!(!before.iter().any(|s| s.contains("deepseek")));
    assert!(ui.cx.debug_bounds("effort").is_none());
    let send = ui.cx.debug_bounds("send").unwrap();
    let model = ui.cx.debug_bounds("model").unwrap();
    ui.cx.simulate_click(model.center(), Default::default());
    ui.advance_frame(160);
    assert!(ui.cx.debug_bounds("model-menu").is_some());
    assert!(ui.cx.debug_bounds("model-add").is_some());
    assert!(ui.cx.debug_bounds("model-manage").is_none());
    assert!(
        !labels(&mut ui)
            .iter()
            .any(|s| s.to_lowercase().contains("deepseek"))
    );
    ui.cx.simulate_keystrokes("escape");
    ui.cx.simulate_keystrokes("enter");
    ui.session(|c, _, cx| {
        assert_eq!(c.panel(), Panel::Session);
        assert!(!c.can_submit_message(cx));
        assert!(c.current_provider().is_none());
    });
    ui.cx.simulate_input("My task");
    ui.cx.simulate_click(send.center(), Default::default());
    ui.session(|c, _, _| assert_eq!(c.panel(), Panel::Providers));
    ui.cx.simulate_keystrokes("escape");
    ui.session(|c, _, cx| {
        assert_eq!(c.composer.draft.read(cx).text, "My task");
        c.frame.levels.provider.has_api_key = true;
        assert_eq!(c.current_provider(), Some("deepseek"));
    });
    let after = labels(&mut ui);
    assert!(after.iter().any(|s| s == "deepseek/deepseek-v4-flash"));
    assert!(after.iter().any(|s| s == Locale::En.get(Key::Draft)));
    assert!(ui.cx.debug_bounds("effort").is_some());
    assert_eq!(ui.cx.debug_bounds("send"), Some(send));
    let model = ui.cx.debug_bounds("model").unwrap();
    ui.cx.simulate_click(model.center(), Default::default());
    ui.advance_frame(160);
    assert!(
        ui.cx
            .debug_bounds("model-choice-deepseek/deepseek-v4-flash")
            .is_some()
    );
}

#[cfg(debug_assertions)]
#[gpui::test]
fn local_model_appears_without_a_key_once_selected(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|c, _, _| {
        let levels = &mut c.frame.levels;
        levels.provider.name = Some("ollama".into());
        levels.model = "ollama/qwen3:8b".into();
    });
    ui.session(|c, _, _| {
        assert!(c.active_model().is_none());
        c.frame.levels.provider.model = Some("qwen3:8b".into());
        assert_eq!(c.active_model(), Some("ollama/qwen3:8b"));
        assert!(c.draft_placeholder().is_none());
    });
}

#[gpui::test]
fn local_presets_need_only_a_model(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|session, _, cx| {
        for (slug, model, port) in [("ollama", "qwen3.5:9b", 11434), ("llamacpp", "tiny", 8080)] {
            session.configure(oven_llm::ProviderName::from(slug), cx);
            let form = &session.setup;
            assert!(form.local());
            assert_eq!(form.fields()[0], &form.model);
            assert_eq!(form.arguments(cx).unwrap_err().0, Key::InvalidModel);
            form.model.update(cx, |f, cx| f.set(model.into(), cx));
            let config = oven_app::parse_provider_setup(&form.arguments(cx).unwrap()).unwrap();
            assert_eq!(
                config.effective_base_url().unwrap(),
                format!("http://127.0.0.1:{port}")
            );
            assert_eq!(config.effective_model(), format!("{slug}/{model}"));
            assert!(config.api_key.is_none());
            assert!(!config.needs_setup());
        }
    });
}

#[gpui::test]
fn local_model_suggestions_follow_the_server(cx: &mut TestAppContext) {
    use crate::desktop::preferences::provider::LocalModels;
    use gpui::AppContext;
    let mut ui = Ui::new(cx);
    ui.step(|d, _, cx| d.open_panel(Panel::Providers, cx));
    ui.session(|s, _, cx| {
        s.configure(oven_llm::ProviderName::from("ollama"), cx);
        let form = &mut s.setup;
        let endpoint = form.endpoint.read(cx).text.clone();
        form.discovery = Some(cx.new(|_| LocalModels {
            kind: oven_llm::ProviderKind::Ollama,
            endpoint,
            result: Ok(vec!["qwen3.5:9b".into()]),
        }));
    });
    ui.session(|s, _, cx| {
        let form = &mut s.setup;
        assert_eq!(
            form.local_models(cx).unwrap().as_ref().unwrap(),
            &["qwen3.5:9b"]
        );
        form.endpoint
            .update(cx, |f, cx| f.set("http://localhost:4321".into(), cx));
        assert!(form.local_models(cx).is_none());
        s.configure(oven_llm::ProviderName::from("llamacpp"), cx);
        assert!(s.setup.discovery.is_none());
    });
}

#[gpui::test]
fn provider_validation_reveals_invalid_field_and_preserves_retry(cx: &mut TestAppContext) {
    // Given a new provider form, switch from a preset to a custom provider.
    let mut ui = Ui::new(cx);
    ui.session(|session, _, _| {
        session.switch_panel(Panel::Providers);
    });
    ui.session(|session, _, cx| {
        session.configure(oven_llm::ProviderName::DeepSeek, cx);
    });
    ui.session(|session, _, cx| {
        assert_eq!(session.setup.provider.read(cx).text, "deepseek");
        session.configure(oven_llm::ProviderName::Custom(String::new()), cx);
    });
    ui.step(|desktop, w, cx| {
        let active = desktop.active.unwrap();
        let session = desktop.sessions.get_mut(&active).unwrap();
        assert!(session.setup.endpoint.read(cx).text.is_empty());
        assert!(session.setup.model.read(cx).text.is_empty());
        // When the endpoint is invalid.
        for (field, value) in [
            (&session.setup.provider, "fixture"),
            (&session.setup.key, "dummy"),
            (&session.setup.model, "local"),
            (&session.setup.endpoint, "http://example:bad"),
            (&session.composer.draft, "第一条消息"),
        ] {
            field.update(cx, |f, cx| f.set(value.to_owned(), cx));
        }
        let secret_ok = session.setup.key.update(cx, |field, cx| {
            field.replace_text_in_range(None, "1", w, cx);
            field.key(&key(UNDO), w, cx);
            let unchanged = field.text == "dummy1";
            field.set("dummy".into(), cx);
            unchanged
        });
        assert!(secret_ok);
        assert!(setup_command(session, cx).is_none());
        assert!(session.error().is_some());
        desktop.refocus = true;
    });
    ui.session(|session, w, cx| {
        // Then the invalid field is focused and visible.
        let field = session.setup.endpoint.read(cx);
        let viewport = session.setup.scroll.bounds();
        assert!(field.focus.is_focused(w));
        assert!(field.bounds().top() >= viewport.top());
        assert!(field.bounds().bottom() <= viewport.bottom());
        session
            .setup
            .endpoint
            .update(cx, |f, cx| f.set("http://127.0.0.1/v1".into(), cx));
        assert!(setup_command(session, cx).is_some_and(|s| s.contains("api_key=dummy")));
        // When the provider rejects the first key.
        let mut frame = session.frame.clone();
        frame.commands_processed += 1;
        frame.error = Some(Arc::new("API key rejected".to_owned().into()));
        frame.levels.phase = AppPhase::Preparing;
        session.update(frame.clone(), cx);
        assert!(session.setup.configuring);
        assert_eq!(session.setup.key.read(cx).text, "dummy");
        frame.levels.phase = AppPhase::Idle;
        session.update(frame, cx);
    });
    ui.session(|session, _, cx| {
        // Then retrying keeps the draft and clears the secret on success.
        assert_eq!(session.panel(), Panel::Setup);
        assert!(!session.setup.configuring);
        assert!(session.error().is_some());
        assert_eq!(session.setup.key.read(cx).text, "dummy");
        assert_eq!(session.setup.endpoint.read(cx).text, "http://127.0.0.1/v1");
        assert_eq!(session.setup.model.read(cx).text, "local");
        session
            .setup
            .key
            .update(cx, |f, cx| f.set("corrected".into(), cx));
        assert!(setup_command(session, cx).is_some_and(|s| s.contains("api_key=corrected")));
        let mut frame = session.frame.clone();
        frame.commands_processed += 1;
        frame.error = None;
        frame.notice = Some(("已保存".into(), std::time::Instant::now()));
        frame.levels.provider.has_api_key = true;
        session.update(frame, cx);
        assert_eq!(session.panel(), Panel::Session);
        assert!(session.setup.key.read(cx).text.is_empty());
        assert_eq!(session.composer.draft.read(cx).text, "第一条消息");
    });
}

#[gpui::test]
#[cfg(debug_assertions)]
fn long_provider_list_scrolls_inside_settings_dialog(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let size = crate::minimum_size();
    ui.cx.simulate_resize(size);
    ui.step(|d, _, cx| {
        d.show_settings(cx);
        d.show_section(Section::Models, cx);
        d.open_panel(Panel::Providers, cx);
    });
    let dialog = ui.cx.debug_bounds("settings-dialog").unwrap();
    assert!(dialog.size.width <= px(640.));
    assert!((dialog.size.height - size.height * 0.85).abs() <= px(1.));
    ui.session(|session, _, _| {
        let scroll = &session.provider_scroll;
        assert!(scroll.bounds().is_contained_within(&dialog));
        assert!(scroll.bounds().size.height > px(0.) && scroll.max_offset().y > px(0.));
    });
}

#[gpui::test]
fn saving_model_returns_to_settings(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, _, cx| {
        d.show_settings(cx);
        d.show_section(Section::Models, cx);
        d.open_panel(Panel::Providers, cx);
        let session = d.sessions.get_mut(&d.active.unwrap()).unwrap();
        session.configure(oven_llm::ProviderName::DeepSeek, cx);
        session.setup.configuring = true;
    });
    ui.step(|d, _, cx| {
        let id = d.active.unwrap();
        let mut frame = d.sessions[&id].frame.clone();
        frame.notice = Some(("已保存".into(), std::time::Instant::now()));
        frame.levels.provider.has_api_key = true;
        d.apply_frame(id, frame, cx);
        assert!(d.preferences.open);
        assert_eq!(d.preferences.section, Some(Section::Models));
        assert!(!d.sessions[&id].in_settings());
    });
}

#[gpui::test]
fn settings_navigation_restores_chat_and_nested_provider_focus(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|s, _, cx| {
        s.frame.levels.provider.name = Some("openai".into());
        s.frame.levels.provider.has_api_key = true;
        s.composer
            .draft
            .update(cx, |f, cx| f.set("keep draft".into(), cx));
    });
    ui.step(|d, _, cx| {
        d.show_settings(cx);
        d.show_section(Section::Models, cx);
        assert_eq!(d.preferences.expanded_provider.as_deref(), Some("openai"));
        d.open_panel(Panel::Providers, cx);
    });
    ui.session(|s, w, cx| {
        assert!(s.provider_filter.read(cx).focus.is_focused(w));
        s.provider_filter
            .update(cx, |f, cx| f.set("DeepSeek".into(), cx));
    });
    ui.cx.simulate_keystrokes("enter");
    ui.session(|s, _, cx| {
        assert!(s.in_settings());
        assert_eq!(s.panel(), Panel::Setup);
        assert_eq!(s.setup.provider.read(cx).text, "deepseek");
        assert_eq!(s.frame.levels.model, "openai/example");
        s.setup.key.update(cx, |f, cx| f.set("test".into(), cx));
    });
    #[cfg(debug_assertions)]
    {
        assert!(ui.cx.debug_bounds("settings-section-Models").is_some());
        click(&mut ui, "dialog-back");
    }
    #[cfg(not(debug_assertions))]
    ui.step(|d, _, cx| d.navigate_back(cx));
    ui.session(|s, w, cx| {
        assert_eq!(s.panel(), Panel::Providers);
        assert!(s.in_settings() && s.setup.key.read(cx).text.is_empty());
        assert!(s.provider_filter.read(cx).focus.is_focused(w));
    });
    ui.cx.simulate_keystrokes("escape");
    ui.step(|d, _, cx| {
        assert!(d.preferences.open);
        assert_eq!(d.preferences.section, Some(Section::Models));
        assert_eq!(d.preferences.expanded_provider.as_deref(), Some("openai"));
        d.open_panel(Panel::Providers, cx);
        d.active_session_mut()
            .unwrap()
            .configure(oven_llm::ProviderName::DeepSeek, cx);
    });
    #[cfg(debug_assertions)]
    {
        let dialog = ui.cx.debug_bounds("settings-dialog").unwrap();
        let close = ui.cx.debug_bounds("settings-close").unwrap();
        assert!(close.is_contained_within(&dialog));
        ui.cx.simulate_click(close.center(), Default::default());
        assert!(ui.cx.debug_bounds("settings-dialog").is_none());
    }
    #[cfg(not(debug_assertions))]
    ui.step(|d, _, cx| d.dismiss_settings_dialog(cx));
    ui.step(|d, _, _| {
        assert!(d.preferences.open);
        assert_eq!(d.preferences.section, Some(Section::Models));
    });
    ui.cx.simulate_keystrokes("escape escape");
    ui.session(|s, w, cx| {
        assert!(!s.in_settings());
        assert_eq!(s.panel(), Panel::Session);
        assert!(s.composer.draft.read(cx).focus.is_focused(w));
        assert_eq!(s.composer.draft.read(cx).text, "keep draft");
    });
}

#[gpui::test]
#[cfg(debug_assertions)]
fn plan_and_metered_filters_keep_names_keys_and_endpoints_separate(cx: &mut TestAppContext) {
    use crate::desktop::preferences::provider::connection_choices;
    use crate::runtime::preferences::{Appearance, General};
    use oven_llm::ProviderName;
    let mut ui = Ui::new(cx);
    let catalog = oven_models::snapshot();
    ui.step(|d, _, cx| {
        d.show_settings(cx);
        d.show_section(Section::Models, cx);
        d.open_panel(Panel::Providers, cx);
    });
    for appearance in [Appearance::Light, Appearance::Dark] {
        ui.cx.update(|_, cx| {
            cx.set_global(General {
                appearance,
                ..Default::default()
            })
        });
        for viewport in [crate::minimum_size(), gpui::size(px(1080.), px(760.))] {
            ui.cx.simulate_resize(viewport);
            for lang in Locale::ALL {
                ui.step(|d, _, cx| {
                    d.lang = lang;
                    cx.set_global(lang);
                    cx.notify();
                });
                ui.cx.update(|w, cx| w.simulate_next_frame(cx));
                let modal = ui.cx.debug_bounds("settings-dialog").unwrap();
                for (id, key, include, exclude) in [
                    ("plan-connections", Key::CodingPlan, "zhipu-coding", "zhipu"),
                    (
                        "metered-connections",
                        Key::MeteredApi,
                        "zhipu",
                        "zhipu-coding",
                    ),
                ] {
                    let bounds = ui.cx.debug_bounds(id).unwrap();
                    assert!(bounds.is_contained_within(&modal));
                    ui.cx.simulate_click(bounds.center(), Default::default());
                    ui.session(|s, w, cx| {
                        let filter = s.provider_filter.read(cx);
                        assert!(filter.focus.is_focused(w));
                        assert_eq!(filter.text, lang.get(key));
                        let choices = connection_choices(&catalog, &[], &filter.text);
                        assert!(choices.contains(&ProviderName::from(include)));
                        assert!(!choices.contains(&ProviderName::from(exclude)));
                    });
                }
            }
        }
    }
    ui.session(|s, _, cx| {
        s.frame.levels.configured_providers = vec!["zhipu".into()];
        s.configure(ProviderName::Zhipu, cx);
        s.setup
            .key
            .update(cx, |f, cx| f.set("metered-test".into(), cx));
        s.configure(ProviderName::from("zhipu-coding"), cx);
        assert!(s.setup.key.read(cx).text.is_empty());
        assert_eq!(s.setup.arguments(cx).unwrap_err().0, Key::InvalidCredential);
        s.setup
            .key
            .update(cx, |f, cx| f.set("plan-test".into(), cx));
        let args = s.setup.arguments(cx).unwrap();
        assert!(args.contains("name=zhipu-coding"));
        assert!(args.contains("api_key=plan-test"));
        assert!(args.contains("base_url=https://open.bigmodel.cn/api/coding/paas/v4"));
        assert!(!args.contains("metered-test"));
    });
}

#[gpui::test]
fn search_featured_provider_and_submit_defaults(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|desktop, _, cx| desktop.open_panel(Panel::Providers, cx));
    ui.session(|session, w, cx| {
        assert!(session.provider_filter.read(cx).focus.is_focused(w));
        session
            .provider_filter
            .update(cx, |f, cx| f.set("MiMo".into(), cx));
    });
    ui.step(|desktop, w, cx| desktop.key(&key("enter"), w, cx));
    ui.session(|session, _, cx| {
        assert_eq!(session.panel(), Panel::Setup);
        assert_eq!(session.setup.provider.read(cx).text, "xiaomi");
        assert_eq!(session.setup.model.read(cx).text, "mimo-v2.6-pro");
        session
            .setup
            .key
            .update(cx, |f, cx| f.set("example".into(), cx));
        let args = setup_command(session, cx).unwrap();
        assert!(args.contains("base_url=https://api.xiaomimimo.com/v1"));
        assert!(args.contains("protocol=completions"));
    });
}

#[gpui::test]
fn onboarding_keyboard_validates_and_clears_secrets_on_back(cx: &mut TestAppContext) {
    use crate::desktop::onboarding::Step;
    use runtime::preferences::Onboarding;
    let (view, mut window) = desktop(cx);
    view.update(&mut window, |s, cx| {
        s.start_onboarding(Onboarding::Welcome, cx);
        cx.notify();
    });
    window.simulate_keystrokes("shift-tab enter up escape");
    view.read_with(&window, |s, _| {
        assert_eq!(s.lang, Locale::En);
        assert!(s.guide.as_ref().unwrap().language_cursor.is_none());
    });
    window.simulate_keystrokes("enter up enter enter enter enter");
    view.read_with(&window, |s, _| {
        assert_eq!(s.lang, Locale::Zh);
        let g = s.guide.as_ref().unwrap();
        assert!(g.step == Step::Setup);
        assert_eq!(g.issue, Some(Key::InvalidCredential));
        assert!(g.form.invalid.as_ref() == Some(&g.form.key));
    });
    window.simulate_input("dummy");
    window.simulate_keystrokes("tab");
    window.update(|w, cx| {
        view.read_with(cx, |s, cx| {
            let g = s.guide.as_ref().unwrap();
            assert!(g.form.model.read(cx).focus.is_focused(w));
            assert_eq!(g.form.key.read(cx).text, "dummy");
        })
    });
    window.simulate_keystrokes("escape");
    view.read_with(&window, |s, cx| {
        let g = s.guide.as_ref().unwrap();
        assert!(g.step == Step::Providers);
        assert!(g.form.key.read(cx).text.is_empty());
    });
    window.simulate_keystrokes("escape tab enter");
    view.read_with(&window, |s, _| assert!(s.guide.is_none()));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn onboarding_minimum_window_skip_cancel_and_reopen(cx: &mut TestAppContext) {
    use runtime::preferences::Onboarding;
    for lang in Locale::ALL {
        let (view, mut window) = desktop(cx);
        view.update(&mut window, |s, cx| {
            s.lang = lang;
            cx.set_global(lang);
            s.start_onboarding(Onboarding::Welcome, cx);
            cx.notify();
        });
        let click = |window: &mut VisualTestContext, selector| {
            window.update(|w, cx| w.simulate_next_frame(cx));
            let b = window
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("{selector}"));
            assert!(b.bottom() <= crate::minimum_size().height && b.top() >= px(0.));
            assert!(
                b.left() >= px(0.) && b.right() <= crate::minimum_size().width,
                "{lang:?} {selector} {b:?}"
            );
            window.simulate_click(b.center(), Default::default());
            window.run_until_parked();
        };
        click(&mut window, "guide-language");
        click(&mut window, "guide-locale-en");
        view.read_with(&window, |s, _| assert_eq!(s.lang, Locale::En));
        click(&mut window, "guide-language");
        click(
            &mut window,
            match lang {
                Locale::Zh => "guide-locale-zh-CN",
                Locale::En => "guide-locale-en",
                Locale::Ja => "guide-locale-ja",
                Locale::Ko => "guide-locale-ko",
            },
        );
        view.read_with(&window, |s, _| assert_eq!(s.lang, lang));
        click(&mut window, "guide-language");
        window.simulate_click(point(px(40.), px(160.)), Default::default());
        window.run_until_parked();
        view.read_with(&window, |s, _| {
            assert!(s.guide.as_ref().unwrap().language_cursor.is_none())
        });
        click(&mut window, "guide-start");
        click(&mut window, "guide-custom");
        click(&mut window, "guide-verify");
        view.read_with(&window, |s, _| {
            assert_eq!(s.guide.as_ref().unwrap().issue, Some(Key::InvalidProvider))
        });
        click(&mut window, "guide-skip");
        click(&mut window, "guide-open");
        assert!(window.debug_bounds("guide-language").is_none());
        view.read_with(&window, |s, _| assert_eq!(s.lang, lang));
        assert!(cx.did_prompt_for_paths());
        cx.simulate_path_prompt_response(|_| None);
        window.run_until_parked();
        view.update(&mut window, |s, cx| {
            assert!(s.choosing_workspace() && s.active.is_none());
            s.guide_drop(&[], cx);
            assert!(s.error.is_some());
        });
        click(&mut window, "guide-skip");
        view.update(&mut window, |s, cx| {
            assert!(s.guide.is_none());
            s.show_settings(cx);
            s.show_section(Section::Models, cx);
        });
        click(&mut window, "settings-guide");
        window.update(|w, cx| w.simulate_next_frame(cx));
        assert!(window.debug_bounds("guide-start").is_some());
    }
}

#[gpui::test]
fn onboarding_launch_with_workspace_only_prompts_for_missing_model(cx: &mut TestAppContext) {
    use runtime::preferences::Onboarding;
    let mut ui = Ui::new(cx);
    ui.step(|s, _, cx| {
        s.start_onboarding(Onboarding::Welcome, cx);
        assert!(s.guide.is_none());
        assert_eq!(s.active_session().unwrap().panel(), Panel::Providers);
    });
}

#[gpui::test]
fn provider_alternates_validate_switch_and_round_trip(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let primary = "https://primary.example/v1";
    let other = "https://other.example/v1";
    ui.session(|session, _, cx| {
        session.frame.levels.provider.name = Some("deepseek".into());
        session.frame.levels.provider.base_url = Some(primary.into());
        session.frame.levels.provider.alternate_urls = vec![other.into()];
        session.configure(oven_llm::ProviderName::DeepSeek, cx);
        session
            .setup
            .key
            .update(cx, |f, cx| f.set("dummy".into(), cx));
    });
    ui.step(|d, w, cx| d.endpoint_action(Key::ActivateUrl, 0, w, cx));
    ui.session(|session, _, cx| {
        let args = session.setup.arguments(cx).ok().unwrap();
        let cfg = oven_app::parse_provider_setup(&args).unwrap();
        let toml = toml::to_string(&cfg).unwrap();
        let saved: oven_app::config::ProviderConfig = toml::from_str(&toml).unwrap();
        assert_eq!(saved.effective_base_url().as_deref(), Some(other));
        assert_eq!(saved.view().alternate_urls, [primary]);
        session.setup.alternates[0].update(cx, |f, cx| f.set(other.into(), cx));
        assert_eq!(
            session.setup.arguments(cx).unwrap_err().0,
            Key::DuplicateUrl
        );
    });
    ui.step(|d, w, cx| d.endpoint_action(Key::RemoveUrl, 0, w, cx));
    ui.session(|session, _, cx| {
        let args = session.setup.arguments(cx).ok().unwrap();
        assert_eq!(
            oven_app::parse_provider_setup(&args)
                .unwrap()
                .alternate_urls,
            Some(vec![])
        );
    });
}

#[gpui::test]
fn saved_provider_switches_without_setup_and_adds_models_without_connection_fields(
    cx: &mut TestAppContext,
) {
    use oven_llm::ProviderName;
    let mut ui = Ui::new(cx);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    ui.session(|session, _, _| {
        session.tx = tx;
        let levels = &mut session.frame.levels;
        levels.provider.name = Some("openai".into());
        levels.provider.has_api_key = true;
        levels.configured_providers = vec!["openai".into(), "gateway".into()];
        levels.models = vec![oven_app::ModelChoice {
            supports_vision: None,
            id: "gateway/local".into(),
            provider: "Custom(gateway)".into(),
            effort_support: Default::default(),
        }];
    });
    ui.session(|s, _, cx| s.open_model_menu(cx));
    ui.step(|d, w, cx| {
        d.key(&key("down"), w, cx);
        d.key(&key("enter"), w, cx);
        assert!(!d.in_settings() && !d.active_session().unwrap().model_menu);
        assert!(matches!(rx.try_recv(), Ok(Command::Submit {
            input: oven_app::Input::Slash { name, args },
        }) if name == "model" && args == "gateway/local"));
        d.show_settings(cx);
        d.show_section(Section::Models, cx);
        d.active_session_mut()
            .unwrap()
            .prepare_setup(ProviderName::from("gateway"), None, cx);
        d.open_panel(Panel::Setup, cx);
    });
    ui.session(|session, w, cx| {
        let form = &session.setup;
        assert!(form.model.read(cx).focus.is_focused(w));
        assert_eq!(form.fields(), [&form.model, &form.window, &form.output]);
        assert_eq!(form.arguments(cx).unwrap_err().0, Key::InvalidModel);
        form.model.update(cx, |f, cx| f.set("second".into(), cx));
        form.window.update(cx, |f, cx| f.set("64000".into(), cx));
        assert_eq!(
            setup_command(session, cx).as_deref(),
            Some("name=gateway model=second context_window=64000 activate=false")
        );
        let mut frame = session.frame.clone();
        frame.commands_processed += 2;
        frame.error = Some(Arc::new(Key::CredentialRejected.into()));
        session.update(frame, cx);
        let form = &session.setup;
        assert!(form.invalid.as_ref() == Some(&form.key));
        assert!(form.fields().contains(&&form.key));
        form.key.update(cx, |f, cx| f.set("replacement".into(), cx));
        assert_eq!(
            form.arguments(cx).unwrap(),
            "name=gateway api_key=replacement model=second context_window=64000"
        );
        session.configure(ProviderName::DeepSeek, cx);
        assert!(session.setup.key.read(cx).text.is_empty());
        assert_eq!(
            session.setup.arguments(cx).unwrap_err().0,
            Key::InvalidCredential
        );
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn composer_opens_provider_management_without_changing_the_draft(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_accessibility_activation();
    ui.cx.simulate_resize(crate::minimum_size());
    ui.session(|s, _, cx| {
        let levels = &mut s.frame.levels;
        levels.provider.has_api_key = true;
        levels.provider.name = None;
        levels.model = "volcengine/doubao".into();
        levels.configured_providers = vec!["volcengine-coding".into()];
        for slug in ["volcengine", "volcengine-coding"] {
            Arc::make_mut(&mut levels.provider_settings).insert(
                slug.into(),
                oven_app::ProviderSettings {
                    base_url: Some("https://proxy.example/v1".into()),
                    ..Default::default()
                },
            );
        }
        s.composer
            .draft
            .update(cx, |f, cx| f.set("unfinished".into(), cx));
    });
    click(&mut ui, "model");
    ui.advance_frame(160);
    click(&mut ui, "model-manage");
    ui.step(|d, w, cx| {
        assert!(d.preferences.open);
        assert_eq!(d.preferences.section, Some(Section::Models));
        assert_eq!(
            d.preferences.expanded_provider.as_deref(),
            Some("volcengine")
        );
        assert!(!d.active_session().unwrap().model_menu);
        w.simulate_next_frame(cx);
        let tree = w.debug_a11y_tree_json().unwrap();
        assert!(tree.contains("Volcengine · Ark (volcengine)"));
        assert!(tree.contains("Volcengine · Ark (volcengine-coding)"));
    });
    click(&mut ui, "edit-provider-volcengine");
    ui.session(|s, _, cx| {
        assert_eq!(s.panel(), Panel::Setup);
        assert!(s.save_without_switching());
        assert_eq!(s.setup.endpoint.read(cx).text, "https://proxy.example/v1");
    });
    ui.step(|d, _, cx| d.close_settings(cx));
    ui.session(|s, _, cx| {
        assert_eq!(s.active_model(), Some("volcengine/doubao"));
        assert_eq!(s.composer.draft.read(cx).text, "unfinished");
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn configured_providers_are_manageable_without_discovery(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    ui.session(|session, _, _| {
        session.tx = tx;
        let levels = &mut session.frame.levels;
        levels.provider.name = Some("openai".into());
        levels.provider.has_api_key = true;
        levels.configured_providers = vec!["ollama".into(), "openai".into()];
        Arc::make_mut(&mut levels.provider_settings).insert(
            "ollama".into(),
            oven_app::ProviderSettings {
                base_url: Some("http://127.0.0.1:11435".into()),
                alternate_urls: vec!["http://127.0.0.1:11436".into()],
                protocol: Some(oven_llm::ProviderKind::Ollama),
                ..Default::default()
            },
        );
        assert!(levels.models.is_empty());
    });
    ui.step(|d, _, cx| {
        d.show_settings(cx);
        d.show_section(Section::Models, cx);
    });
    let active = ui.cx.debug_bounds("provider-group-openai").unwrap();
    let offline = ui.cx.debug_bounds("provider-group-ollama").unwrap();
    assert!(active.bottom() < offline.top());
    assert!(ui.cx.debug_bounds("settings-model").is_none());
    click(&mut ui, "edit-provider-ollama");
    ui.session(|s, _, cx| {
        assert_eq!(s.setup.endpoint.read(cx).text, "http://127.0.0.1:11435");
        assert_eq!(
            s.setup.alternates[0].read(cx).text,
            "http://127.0.0.1:11436"
        );
        assert!(s.setup.key.read(cx).text.is_empty());
        assert!(s.save_without_switching());
    });
    ui.cx.simulate_keystrokes("escape");
    click(&mut ui, "provider-group-ollama");
    click(&mut ui, "add-model");
    ui.session(|s, _, cx| {
        assert_eq!(s.setup.provider.read(cx).text, "ollama");
        assert!(s.setup.model.read(cx).text.is_empty());
        s.setup
            .model
            .update(cx, |f, cx| f.set("qwen:9b".into(), cx));
        s.send(cx);
        assert!(matches!(rx.try_recv(), Ok(Command::Submit {
            input: oven_app::Input::Slash { name, args },
        }) if name == "setup" && args == "name=ollama model=qwen:9b activate=false"));
    });
    ui.step(|d, _, cx| {
        let id = d.active.unwrap();
        let mut frame = d.sessions[&id].frame.clone();
        frame.commands_processed += 1;
        frame.notice = Some(("saved".into(), std::time::Instant::now()));
        frame.levels.models.push(oven_app::ModelChoice {
            id: "ollama/qwen:9b".into(),
            provider: "Custom(ollama)".into(),
            effort_support: Default::default(),
            supports_vision: None,
        });
        d.apply_frame(id, frame, cx);
        assert_eq!(d.preferences.expanded_provider.as_deref(), Some("ollama"));
        assert!(d.preferences.open);
    });
    click(&mut ui, "edit-model-ollama/qwen:9b");
    ui.session(|s, _, cx| {
        assert!(s.setup.editing_model);
        assert_eq!(s.setup.model.read(cx).text, "qwen:9b");
        assert_eq!(s.frame.levels.model, "openai/example");
        assert!(rx.try_recv().is_err());
    });
    ui.cx.simulate_keystrokes("escape");
    click(&mut ui, "settings-provider");
    ui.session(|s, _, cx| {
        assert_eq!(s.panel(), Panel::Providers);
        s.provider_filter
            .update(cx, |f, cx| f.set("ollama".into(), cx));
    });
    ui.cx.simulate_keystrokes("enter");
    ui.session(|s, _, _| assert_eq!(s.panel(), Panel::Providers));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn provider_settings_tab_opens_add_provider_without_switching(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, _, cx| {
        d.show_settings(cx);
        d.show_section(Section::Models, cx);
    });
    ui.cx.simulate_keystrokes("tab enter");
    ui.cx.update(|w, cx| {
        use gpui::{InputEvent, KeyUpEvent, Keystroke};
        let keystroke = Keystroke::parse_with_os("enter", cx.platform_info().os).unwrap();
        w.dispatch_event(KeyUpEvent { keystroke }.to_platform_input(), cx);
    });
    ui.session(|s, _, _| {
        assert!(s.in_settings());
        assert_eq!(s.panel(), Panel::Providers);
        assert!(!s.save_without_switching());
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn model_settings_open_the_active_group_and_separate_provider_actions(cx: &mut TestAppContext) {
    use crate::runtime::preferences::{Appearance, General};
    const ROW: &str = "edit-model-openai/a-very-long-model-id-that-should-be-truncated-without-hiding-the-settings-control-in-narrow-windows";
    let mut ui = Ui::new(cx);
    ui.session(|session, _, _| {
        let levels = &mut session.frame.levels;
        levels.provider.name = Some("openai".into());
        levels.provider.has_api_key = true;
        levels.provider.base_url = Some("https://proxy.example/v1".into());
        levels.provider.alternate_urls = vec!["https://other.example/v1".into()];
        levels.configured_providers = vec!["openai".into()];
        levels.model = ROW.strip_prefix("edit-model-").unwrap().into();
        Arc::make_mut(&mut levels.provider_settings).insert(
            "openai".into(),
            oven_app::ProviderSettings {
                base_url: Some(format!("https://proxy.example/{}/v1", "path".repeat(60))),
                ..Default::default()
            },
        );
        levels.models = vec![oven_app::ModelChoice {
            supports_vision: Some(true),
            id: levels.model.clone(),
            provider: "OpenAI".into(),
            effort_support: Default::default(),
        }];
    });
    ui.step(|d, _, cx| {
        d.show_settings(cx);
        d.show_section(Section::Models, cx);
    });
    for appearance in [Appearance::Light, Appearance::Dark] {
        ui.cx.update(|_, cx| {
            cx.set_global(General {
                appearance,
                ..Default::default()
            })
        });
        for size in [crate::minimum_size(), gpui::size(px(1080.), px(760.))] {
            ui.cx.simulate_resize(size);
            for lang in Locale::ALL {
                ui.step(|d, _, cx| {
                    d.lang = lang;
                    cx.set_global(lang);
                });
                ui.cx.update(|w, cx| w.simulate_next_frame(cx));
                let add = ui.cx.debug_bounds("add-model").unwrap();
                let edit = ui.cx.debug_bounds("edit-provider-openai").unwrap();
                let group = ui.cx.debug_bounds("provider-group-openai").unwrap();
                let create = ui.cx.debug_bounds("settings-provider").unwrap();
                let row = ui.cx.debug_bounds(ROW).unwrap();
                assert!(group.right() <= edit.left() && edit.right() <= size.width);
                assert!(create.bottom() <= group.top() && create.right() <= size.width);
                assert!(group.bottom() <= add.top() && add.bottom() <= row.top());
                assert!(row.right() <= size.width && row.bottom() <= size.height);
            }
        }
    }
    let add = ui.cx.debug_bounds("add-model").unwrap();
    ui.cx.simulate_click(add.center(), Default::default());
    ui.session(|session, w, cx| {
        let form = &session.setup;
        assert_eq!(form.fields(), [&form.model]);
        assert!(form.model.read(cx).focus.is_focused(w));
        form.model.update(cx, |f, cx| f.set("next".into(), cx));
        assert_eq!(form.arguments(cx).unwrap(), "name=openai model=next");
    });
    ui.step(|d, _, cx| d.navigate_back(cx));
    let edit = ui.cx.debug_bounds("edit-provider-openai").unwrap();
    ui.cx.simulate_click(edit.center(), Default::default());
    ui.session(|session, w, cx| {
        let form = &session.setup;
        assert!(form.key.read(cx).focus.is_focused(w));
        assert!(!form.fields().contains(&&form.model));
        assert!(form.key.read(cx).text.is_empty());
        let cfg = oven_app::parse_provider_setup(&form.arguments(cx).unwrap()).unwrap();
        assert!(cfg.api_key.is_none());
        assert_eq!(cfg.base_url.as_deref(), Some("https://proxy.example/v1"));
        assert_eq!(cfg.view().alternate_urls, ["https://other.example/v1"]);
    });
}

#[cfg(debug_assertions)]
fn click(ui: &mut Ui, id: &'static str) {
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    let bounds = ui
        .cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("missing {id}"));
    ui.cx.simulate_click(bounds.center(), Default::default());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn builtin_reasoning_settings_edit_deepseek_and_keep_its_protocol(cx: &mut TestAppContext) {
    use crate::desktop::preferences::reasoning::ReasoningMode;
    use oven_llm::{
        ProviderName,
        ReasoningEffort::{High, Low, Max, Off},
    };
    let mut ui = Ui::new(cx);
    ui.session(|session, _, _| {
        let levels = &mut session.frame.levels;
        levels.model = "deepseek/deepseek-v4-flash".into();
        levels.provider.name = Some("deepseek".into());
        levels.provider.has_api_key = true;
        levels.configured_providers = vec!["deepseek".into(), "openai".into()];
        levels.models = vec![oven_app::ModelChoice {
            supports_vision: None,
            id: levels.model.clone(),
            provider: "DeepSeek".into(),
            effort_support: oven_llm::model_support(&ProviderName::DeepSeek, "deepseek-v4-flash"),
        }];
    });
    ui.step(|d, _, cx| {
        d.show_settings(cx);
        d.show_section(Section::Models, cx);
    });
    click(&mut ui, "edit-model-deepseek/deepseek-v4-flash");
    ui.session(|s, _, cx| {
        assert!(s.setup.editing_model);
        assert_eq!(s.setup.reasoning.mode, ReasoningMode::Inherit);
        assert_eq!(
            s.setup.arguments(cx).unwrap(),
            "name=deepseek model=deepseek-v4-flash"
        );
    });
    click(&mut ui, "reasoning-levels");
    ui.session(|s, _, _| assert_eq!(s.setup.reasoning.levels, [Off, Low, High, Max]));
    click(&mut ui, "max");
    ui.session(|s, _, cx| {
        assert_eq!(
            s.setup.arguments(cx).unwrap(),
            "name=deepseek model=deepseek-v4-flash model_reasoning=none,low,high"
        );
    });
    ui.step(|d, _, cx| d.navigate_back(cx));
    click(&mut ui, "edit-provider-deepseek");
    click(&mut ui, "reasoning-toggle");
    ui.session(|s, _, cx| {
        assert_eq!(
            s.setup.arguments(cx).unwrap(),
            "name=deepseek reasoning=toggle"
        );
        s.prepare_setup(ProviderName::OpenAI, Some("gpt-5"), cx);
        assert!(!s.setup.supports_mode(ReasoningMode::Toggle));
        assert!(!s.setup.supports_mode(ReasoningMode::Budget));
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn custom_reasoning_editor_reads_saved_overrides_and_resets_to_inherit(cx: &mut TestAppContext) {
    use crate::desktop::preferences::reasoning::ReasoningMode;
    use oven_llm::{
        EffortSupport, ProviderKind,
        ReasoningEffort::{High, Low, Off},
    };
    let mut ui = Ui::new(cx);
    ui.session(|session, _, _| {
        let levels = &mut session.frame.levels;
        levels.model = "gateway/team/model".into();
        levels.provider.name = Some("gateway".into());
        levels.provider.has_api_key = true;
        levels.configured_providers = vec!["gateway".into()];
        let support = EffortSupport::Levels(vec![Off, Low, High].into());
        levels.models = vec![oven_app::ModelChoice {
            supports_vision: None,
            id: levels.model.clone(),
            provider: "Custom(gateway)".into(),
            effort_support: support.clone(),
        }];
        Arc::make_mut(&mut levels.provider_settings).insert(
            "gateway".into(),
            oven_app::ProviderSettings {
                protocol: Some(ProviderKind::Completions),
                reasoning: Some(EffortSupport::Toggle),
                models: [(
                    "gateway/team/model".into(),
                    oven_app::ModelSettings {
                        reasoning: Some(support),
                        context_window: Some(8192),
                        max_output_tokens: Some(4096),
                    },
                )]
                .into(),
                ..Default::default()
            },
        );
    });
    ui.step(|d, _, cx| {
        d.show_settings(cx);
        d.show_section(Section::Models, cx);
    });
    click(&mut ui, "edit-model-gateway/team/model");
    ui.session(|s, _, cx| {
        let form = &s.setup;
        assert!(form.editing_model);
        assert_eq!(form.reasoning.mode, ReasoningMode::Levels);
        assert_eq!(form.reasoning.levels, [Off, Low, High]);
        assert_eq!(form.window.read(cx).text, "8192");
        assert_eq!(form.output.read(cx).text, "4096");
        assert!(!form.arguments(cx).unwrap().contains("reasoning="));
    });
    click(&mut ui, "low");
    ui.session(|s, _, cx| {
        let args = s.setup.arguments(cx).unwrap();
        assert!(args.contains("model_reasoning=none,high"), "{args}");
        let config = oven_app::parse_provider_setup(&args).unwrap();
        assert_eq!(
            config.models["gateway/team/model"]
                .reasoning
                .as_ref()
                .unwrap()
                .0
                .levels(),
            &[Off, High]
        );
    });
    click(&mut ui, "reasoning-inherit");
    ui.session(|s, _, cx| {
        assert!(s.setup.arguments(cx).unwrap().contains("model_reasoning=-"));
    });
    ui.step(|d, _, cx| d.navigate_back(cx));
    click(&mut ui, "edit-provider-gateway");
    ui.session(|s, _, _| {
        assert!(s.setup.provider_scope());
        assert_eq!(s.setup.reasoning.mode, ReasoningMode::Toggle);
    });
    click(&mut ui, "reasoning-fixed");
    ui.session(|s, _, cx| {
        let args = s.setup.arguments(cx).unwrap();
        assert!(args.contains(" reasoning=fixed"), "{args}");
        assert!(!args.contains("model="));
    });
}

#[gpui::test]
fn custom_reasoning_budget_validates_only_visible_fields(cx: &mut TestAppContext) {
    use crate::desktop::preferences::reasoning::ReasoningMode;
    use oven_llm::{EffortSupport, ProviderKind, ProviderName};
    let mut ui = Ui::new(cx);
    ui.session(|session, _, cx| {
        let levels = &mut session.frame.levels;
        levels.configured_providers = vec!["proxy".into()];
        session.prepare_setup(ProviderName::from("proxy"), None, cx);
        let form = &mut session.setup;
        form.model.update(cx, |f, cx| f.set("m".into(), cx));
        form.reasoning.mode = ReasoningMode::Budget;
        assert!(form.fields().contains(&&form.reasoning.min));
        assert_eq!(form.arguments(cx).unwrap_err().0, Key::InvalidBudget);
        form.reasoning
            .min
            .update(cx, |f, cx| f.set("1024".into(), cx));
        form.reasoning
            .max
            .update(cx, |f, cx| f.set("32".into(), cx));
        assert_eq!(form.arguments(cx).unwrap_err().1, &form.reasoning.max);
        form.reasoning
            .max
            .update(cx, |f, cx| f.set("4096".into(), cx));
        form.output.update(cx, |f, cx| f.set("1024".into(), cx));
        assert_eq!(form.arguments(cx).unwrap_err().0, Key::BudgetOutputLimit);
        form.output.update(cx, |f, cx| f.set("8192".into(), cx));
        let config = oven_app::parse_provider_setup(&form.arguments(cx).unwrap()).unwrap();
        assert_eq!(
            config.models["m"].reasoning.as_ref().unwrap().0,
            EffortSupport::Budget {
                min: 1024,
                max: 4096
            }
        );
        form.reasoning.mode = ReasoningMode::Inherit;
        assert!(!form.fields().contains(&&form.reasoning.min));
        assert!(!form.arguments(cx).unwrap().contains("reasoning="));
        form.protocol = Some(ProviderKind::Responses);
        assert!(!form.supports_mode(ReasoningMode::Budget));
        assert!(!form.supports_mode(ReasoningMode::Toggle));
    });
}
