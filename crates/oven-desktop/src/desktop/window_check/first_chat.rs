use super::*;
impl WindowCheck {
    pub(super) fn first_chat(
        &mut self,
        desktop: &mut Desktop,
        w: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> Option<bool> {
        let active = desktop.active?;
        let chat = desktop.chats.get_mut(&active)?;
        *self = match *self {
            Self::Open => {
                if !open_first_setup(chat, cx)? {
                    return Some(false);
                }
                chat.select_mode(AgentMode::Ask);
                Self::FirstChat
            }
            Self::FirstChat => {
                if !chat.idle() || chat.frame.levels.mode != AgentMode::Ask {
                    return None;
                }
                if !submit_first_setup(desktop, active, w, cx) {
                    return Some(false);
                }
                Self::Refused
            }
            Self::Refused => {
                if chat.setup.configuring {
                    return None;
                }
                if chat.error().is_none()
                    || chat.panel() != Panel::Setup
                    || chat.setup.key.read(cx).text != "rejected"
                    || !chat.frame.levels.provider.needs_setup()
                {
                    return Some(false);
                }
                chat.setup
                    .key
                    .update(cx, |f, cx| f.set("corrected".into(), cx));
                chat.send(cx);
                Self::Configured
            }
            Self::Configured => {
                if chat.setup.configuring {
                    return None;
                }
                if chat.panel() != Panel::Chat
                    || !chat.setup.key.read(cx).text.is_empty()
                    || !chat
                        .frame
                        .levels
                        .models
                        .iter()
                        .any(|m| m.id == "fixture/second")
                {
                    return Some(false);
                }
                chat.open_model_menu(cx);
                chat.model.update(cx, |f, cx| f.set("secon".into(), cx));
                desktop.refocus = true;
                Self::ModelSearch
            }
            Self::ModelSearch => {
                // The search input must be mounted before it can receive keys.
                let field = chat.model.read(cx);
                if field.bounds().size.width <= px(0.) || !field.focus.is_focused(w) {
                    return None;
                }
                if !select_second_model(desktop, active, w, cx) {
                    return Some(false);
                }
                Self::Selected
            }
            Self::Selected => {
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
                    return Some(false);
                }
                if !chat.can_submit_message(cx) {
                    return Some(false);
                }
                // Warm the cache, then exercise the same invalidation path as Enter.
                desktop.groups(cx);
                desktop.chat_action(active, cx, crate::desktop::Chat::send);
                if desktop.chats[&active].can_submit_message(cx)
                    || !desktop
                        .groups(cx)
                        .iter()
                        .flat_map(|g| &g.chats)
                        .any(|item| item.title.as_str() == "/review 首次对话测试")
                {
                    return Some(false);
                }
                Self::Partial
            }
            Self::Partial => {
                if !chat
                    .frame
                    .live
                    .iter()
                    .any(|r| r.kind == RowKind::Assistant && r.body == "流式")
                {
                    return None;
                }
                Self::Complete
            }
            Self::Complete => {
                if !chat.idle() {
                    return None;
                }
                if chat.can_submit_message(cx) {
                    return Some(false);
                }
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
                if !desktop.sidebar.filtering {
                    return Some(false);
                }
                desktop
                    .sidebar
                    .search
                    .update(cx, |f, cx| f.set("首次对话".into(), cx));
                Self::SearchResult
            }
            Self::SearchResult => {
                if !check_search(desktop, active, w, cx) {
                    return Some(false);
                }
                Self::Ready
            }
            _ => unreachable!("unexpected window check step {self:?}"),
        };
        cx.notify();
        None
    }
}

fn open_first_setup(chat: &mut crate::desktop::Chat, cx: &mut Context<Desktop>) -> Option<bool> {
    // Only the package checker creates this empty, isolated test home.
    let home = std::env::home_dir()?;
    if chat.panel() != Panel::Chat
        || !home.file_name()?.to_str()?.starts_with("oven-chat-")
        || !home.join(".package-test").is_file()
        || !chat.frame.levels.provider.needs_setup()
        || chat.root.canonicalize().ok()? != home.join("首次 对话").canonicalize().ok()?
    {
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
