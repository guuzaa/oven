use super::*;
use crate::desktop::gpui_tests::fixture::Ui;
use oven_app::{AppPhase, ModelChoice};

#[gpui::test]
fn headless_first_chat(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::first_chat, |run| {
        first_chat(run)?;
        branching::branch(run)
    });
}

fn first_chat(run: &mut Scenario) -> anyhow::Result<()> {
    let project = fixture_home(".first-chat-test")?
        .join("首次 对话")
        .canonicalize()?;
    run.step(
        "Given an empty home and local provider",
        |desktop, _, cx| {
            let active = desktop.active?;
            let chat = desktop.chats.get_mut(&active)?;
            assert_eq!(chat.root.canonicalize().unwrap(), project);
            assert!(open_first_setup(chat, cx)?);
            chat.select_mode(AgentMode::Ask);
            Some(())
        },
    )?;
    run.step("When setup submits a rejected key", |desktop, w, cx| {
        let active = desktop.active?;
        let chat = desktop.chats.get_mut(&active)?;
        if !chat.idle() || chat.frame.levels.mode != AgentMode::Ask {
            return None;
        }
        assert!(submit_first_setup(desktop, active, w, cx));
        Some(())
    })?;
    run.step(
        "Then the form retains the key for correction",
        |desktop, _, cx| {
            let active = desktop.active?;
            let chat = desktop.chats.get_mut(&active)?;
            if chat.setup.configuring {
                return None;
            }
            assert_eq!(
                chat.error()?.render(desktop.lang),
                desktop.lang.get(Key::CredentialRejected)
            );
            assert_eq!(chat.setup.invalid.as_ref(), Some(&chat.setup.key));
            assert_eq!(chat.panel(), Panel::Setup);
            assert_eq!(chat.setup.key.read(cx).text, "rejected");
            assert!(chat.frame.levels.provider.needs_setup());
            chat.setup
                .key
                .update(cx, |f, cx| f.set("corrected".into(), cx));
            chat.send(cx);
            Some(())
        },
    )?;
    run.step(
        "When setup succeeds and model search opens",
        open_model_search_after_setup,
    )?;
    run.step("When the second model is selected", |desktop, w, cx| {
        let active = desktop.active?;
        let chat = desktop.chats.get_mut(&active)?;
        // The search input must be mounted before it can receive keys.
        let field = chat.model.read(cx);
        if field.bounds().size.width <= px(0.) || !field.focus.is_focused(w) {
            return None;
        }
        assert!(select_second_model(desktop, active, w, cx));
        Some(())
    })?;
    send_and_observe(run)?;
    run.step("When the completed chat is searched", |desktop, w, cx| {
        let active = desktop.active?;
        let chat = desktop.chats.get_mut(&active)?;
        if !chat.idle() {
            return None;
        }
        assert!(!chat.can_submit_message(cx));
        chat.list.scroll_to(gpui::ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        });
        cx.notify();
        desktop
            .sidebar
            .merge_recent(vec![chat.root.join("首次对话-空项目")]);
        desktop.show_search(w, cx);
        desktop.key(&key("enter"), w, cx);
        assert!(desktop.sidebar.filtering);
        desktop
            .sidebar
            .search
            .update(cx, |f, cx| f.set("首次对话".into(), cx));
        Some(())
    })?;
    run.step("Then the result reopens the chat", |desktop, w, cx| {
        let active = desktop.active?;
        assert!(check_search(desktop, active, w, cx));
        Some(())
    })?;
    Ok(())
}

fn open_model_search_after_setup(
    desktop: &mut Desktop,
    _: &mut Window,
    cx: &mut Context<Desktop>,
) -> Option<()> {
    let active = desktop.active?;
    let chat = desktop.chats.get_mut(&active)?;
    // The setup notice can arrive one frame before the worker returns to Idle.
    if !chat.idle() {
        return None;
    }
    assert_eq!(chat.panel(), Panel::Chat);
    assert!(chat.setup.key.read(cx).text.is_empty());
    assert!(
        chat.frame
            .levels
            .models
            .iter()
            .any(|m| m.id == "fixture/second")
    );
    chat.open_model_menu(cx);
    chat.model.update(cx, |f, cx| f.set("secon".into(), cx));
    desktop.refocus = true;
    Some(())
}

#[gpui::test]
fn first_chat_waits_for_idle_after_setup_notice(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    // Keep the worker channel open so idle() checks the runtime phase.
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    ui.chat(|chat, _, cx| {
        chat.tx = tx;
        chat.switch_panel(Panel::Setup);
        chat.setup.configuring = true;
        let mut frame = chat.frame.clone();
        frame.levels.phase = AppPhase::Preparing;
        frame.levels.provider.has_api_key = true;
        frame.levels.models.push(ModelChoice {
            id: "fixture/second".into(),
            provider: "fixture".into(),
            effort_support: Default::default(),
        });
        frame.notice = Some(("provider updated".into(), Instant::now()));
        chat.update(frame, cx);
        assert!(!chat.setup.configuring);
        assert_eq!(chat.panel(), Panel::Chat);
    });

    assert!(ui.step(open_model_search_after_setup).is_none());
    ui.chat(|chat, _, cx| {
        assert!(!chat.model_menu);
        let mut frame = chat.frame.clone();
        frame.levels.phase = AppPhase::Idle;
        chat.update(frame, cx);
    });
    assert!(ui.step(open_model_search_after_setup).is_some());
    ui.step(|desktop, w, cx| {
        assert!(select_second_model(desktop, desktop.active.unwrap(), w, cx));
    });
}

fn send_and_observe(run: &mut Scenario) -> anyhow::Result<()> {
    run.step(
        "Then the original draft can be sent once",
        |desktop, _, cx| {
            let active = desktop.active?;
            let chat = desktop.chats.get_mut(&active)?;
            if !chat.idle() || chat.frame.levels.model != "fixture/second" {
                return None;
            }
            let port = std::env::var("OVEN_TEST_PORT").ok()?.parse::<u16>().ok()?;
            if chat.model_menu
                || chat.panel() != Panel::Chat
                || chat.frame.levels.provider.base_url.as_deref()
                    != Some(&format!("http://127.0.0.1:{port}/v1"))
                || chat.composer.draft.read(cx).text != "/review 首次对话测试"
            {
                panic!("unexpected Selected state");
            }
            assert!(chat.can_submit_message(cx));
            desktop.groups(cx);
            Some(())
        },
    )?;
    let recording = observation::Recording::start(&mut run.app);
    #[cfg(debug_assertions)]
    {
        let send = run.app.debug_bounds("send").expect("send first draft");
        run.app.simulate_click(send.center(), Default::default());
    }
    #[cfg(not(debug_assertions))]
    run.app.simulate_keystrokes("enter");
    run.step(
        "Then the sidebar reflects the submitted draft",
        |desktop, _, cx| {
            let active = desktop.active?;
            assert!(!desktop.chats[&active].can_submit_message(cx));
            assert!(
                desktop
                    .groups(cx)
                    .iter()
                    .flat_map(|g| &g.chats)
                    .any(|item| item.title.as_str() == "/review 首次对话测试")
            );
            Some(())
        },
    )?;
    run.step("Then a partial reply appears", |desktop, _, _| {
        let chat = desktop.chats.get(&desktop.active?)?;
        chat.frame
            .live
            .iter()
            .any(|r| r.kind == RowKind::Assistant && r.body == "流式")
            .then_some(())
    })?;
    let samples = recording.take("send first message");
    let initial = samples.first().unwrap();
    assert!(initial.empty, "{samples:?}");
    let docked = samples.last().unwrap().draft.unwrap();
    assert!(
        initial.matches(docked) && docked.bottom() <= initial.window.height,
        "{samples:?}"
    );
    let first = samples
        .iter()
        .position(|s| !s.empty)
        .expect("conversation mounted");
    for sample in &samples[..first] {
        assert!(
            sample.matches(initial.draft.unwrap()),
            "empty chat jumped: {samples:?}"
        );
    }
    for sample in &samples[first..] {
        assert!(
            !sample.empty && sample.matches(docked),
            "first message jumped: {samples:?}"
        );
    }
    #[cfg(debug_assertions)]
    {
        assert!(run.app.debug_bounds("intro").is_none());
        assert!(run.app.debug_bounds("cancel").is_some());
    }
    std::fs::write(
        fixture_home(".first-chat-test")?.join(common::PARTIAL_SEEN),
        "",
    )?;
    run.step("Then the response is committed", |desktop, _, _| {
        let chat = desktop.chats.get(&desktop.active?)?;
        if !chat.idle() {
            return None;
        }
        let rows = &chat.frame.history.rows;
        assert_eq!(rows.iter().filter(|r| r.kind == RowKind::User).count(), 1);
        assert_eq!(rows.last().unwrap().body, "流式回复");
        Some(())
    })?;
    let completed = recording.take("commit streaming reply");
    assert!(
        completed.iter().all(|s| !s.empty && s.matches(docked)),
        "reply jumped: {completed:?}"
    );
    #[cfg(debug_assertions)]
    {
        assert!(run.app.debug_bounds("cancel").is_none());
        assert!(run.app.debug_bounds("send").is_some());
    }
    run.app
        .update(|_, cx| cx.remove_global::<observation::Recording>());
    Ok(())
}

fn open_first_setup(chat: &mut crate::desktop::Chat, cx: &mut Context<Desktop>) -> Option<bool> {
    if chat.panel() != Panel::Chat || !chat.frame.levels.provider.needs_setup() {
        return Some(false);
    }
    let bounds = chat.composer.draft.read(cx).bounds();
    if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
        return None;
    }
    if !chat.can_submit_message(cx) {
        return None;
    }
    chat.send(cx);
    Some(chat.panel() == Panel::Providers)
}

fn select_second_model(
    desktop: &mut Desktop,
    active: ChatId,
    w: &mut Window,
    cx: &mut Context<Desktop>,
) -> bool {
    let chat = &desktop.chats[&active];
    if !chat.model_menu || chat.panel() != Panel::Chat {
        return false;
    }
    desktop.key(&key("down"), w, cx);
    if desktop.chats[&active].model_cursor.as_deref() != Some("fixture/second") {
        return false;
    }
    desktop.key(&key("enter"), w, cx);
    desktop.chats[&active].show_empty_chat()
}

fn check_search(
    desktop: &mut Desktop,
    active: ChatId,
    w: &mut Window,
    cx: &mut Context<Desktop>,
) -> bool {
    desktop.key(&key("up"), w, cx);
    desktop.key(&key("shift-f10"), w, cx);
    if !matches!(desktop.menu.as_ref().map(|m| &m.subject),
        Some(crate::desktop::menu::Subject::Project(root)) if root.ends_with("首次对话-空项目"))
    {
        return false;
    }
    desktop.menu_key(&key("escape"), w, cx);
    desktop.key(&key("down"), w, cx);
    if !desktop
        .sidebar
        .search_target
        .as_ref()
        .is_some_and(|t| t.matches(&crate::desktop::sessions::Target::Live(active)))
    {
        return false;
    }
    desktop.key(&key("shift-f10"), w, cx);
    if desktop.menu.is_none() {
        return false;
    }
    desktop.menu_key(&key("escape"), w, cx);
    let toggle = if cfg!(target_os = "macos") {
        "cmd-b"
    } else {
        "ctrl-b"
    };
    desktop.key(&key(toggle), w, cx);
    if desktop.sidebar.open
        || desktop.sidebar.filtering
        || !desktop.sidebar.search.read(cx).text.is_empty()
    {
        return false;
    }
    desktop.show_search(w, cx);
    desktop
        .sidebar
        .search
        .update(cx, |f, cx| f.set("首次对话".into(), cx));
    desktop.key(&key("enter"), w, cx);
    !desktop.sidebar.filtering
}

fn submit_first_setup(
    desktop: &mut Desktop,
    active: ChatId,
    w: &mut Window,
    cx: &mut Context<Desktop>,
) -> bool {
    let Some(port) = std::env::var("OVEN_TEST_PORT")
        .ok()
        .and_then(|p| p.parse::<u16>().ok())
    else {
        return false;
    };
    let url = format!("http://127.0.0.1:{port}/v1");
    desktop.key(&key("up"), w, cx);
    desktop.key(&key("enter"), w, cx);
    let chat = desktop.chats.get_mut(&active).unwrap();
    if chat.panel() != Panel::Setup || !chat.setup.provider.read(cx).text.is_empty() {
        return false;
    }
    for (field, value) in [
        (&chat.setup.provider, "fixture"),
        (&chat.setup.endpoint, url.as_str()),
        (&chat.setup.model, "first"),
        (&chat.setup.key, "rejected"),
        (&chat.composer.draft, "/review 首次对话测试"),
    ] {
        field.update(cx, |f, cx| f.set(value.to_owned(), cx));
    }
    chat.send(cx);
    true
}
