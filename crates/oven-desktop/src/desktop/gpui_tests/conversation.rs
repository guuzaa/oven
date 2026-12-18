use super::*;

fn start_streaming(chat: &mut Chat, cx: &mut Context<Desktop>) {
    let mut frame = chat.frame.clone();
    frame.levels.phase = AppPhase::Running {
        turn_id: TurnId::next(),
    };
    frame.step = Some(1);
    frame.levels.todos.items = vec![oven_app::TodoItem {
        id: "review".into(),
        content: "检查项目".into(),
        status: oven_app::TodoStatus::InProgress,
    }];
    chat.todos_open = true;
    Arc::make_mut(&mut frame.history).rows = vec![Arc::new(Row::new(
        RowKind::User,
        "检查项目 日本語 한국어 Oven ".repeat(5),
    ))];
    let mut thought = Row::new(RowKind::Thinking(None), "检查输入\n读取文件");
    thought.running = true;
    frame.live = vec![Arc::new(thought)];
    chat.update(frame, cx);
}

fn check_model_menu(
    desktop: &mut Desktop,
    active: ChatId,
    bounds: gpui::Bounds<gpui::Pixels>,
    w: &mut Window,
    cx: &mut Context<Desktop>,
) -> bool {
    let chat = &desktop.chats[&active];
    let search = chat.model.read(cx);
    if chat.panel() != Panel::Chat
        || chat.composer.draft.read(cx).bounds() != bounds
        || !search.focus.is_focused(w)
        || search.bounds().top() < px(0.)
        || search.bounds().size.width < px(80.)
        || chat.model_scroll.bounds().size.height <= px(0.)
    {
        return false;
    }
    desktop.key(&key("escape"), w, cx);
    let chat = &desktop.chats[&active];
    if chat.model_menu || chat.composer.draft.read(cx).text != "/plug" {
        return false;
    }
    chat.composer.draft.read(cx).focus.clone().focus(w, cx);
    true
}

fn check_commands(
    desktop: &mut Desktop,
    id: ChatId,
    w: &mut Window,
    cx: &mut Context<Desktop>,
) -> bool {
    let draft = desktop.chats[&id].composer.draft.clone();
    desktop.mention_key(&key("down"), w, cx);
    if desktop.chats[&id].composer.command_cursor != Some(0) {
        return false;
    }
    desktop.mention_key(&key("tab"), w, cx);
    if draft.read(cx).text != "/plugins " {
        return false;
    }
    draft.update(cx, |f, cx| f.key(&key(UNDO), w, cx));
    if draft.read(cx).text != "/plug" {
        return false;
    }
    desktop.mention_key(&key("escape"), w, cx);
    if !desktop.chats[&id]
        .command_suggestions(desktop.lang, cx)
        .is_empty()
    {
        return false;
    }
    draft.update(cx, |f, cx| f.set(String::new(), cx));
    true
}

#[gpui::test]
fn mode_and_model_pickers_keep_the_draft_in_place(cx: &mut TestAppContext) {
    // Given an unfinished slash command.
    let mut ui = Ui::new(cx);
    ui.step(|desktop, _, cx| {
        let active = desktop.active.unwrap();
        let chat = desktop.chats.get_mut(&active).unwrap();
        chat.composer
            .draft
            .update(cx, |f, cx| f.set("/plug".into(), cx));
        desktop.refocus = true;
    });
    // When the mode picker opens above a slash command.
    let bounds = ui.step(|desktop, _, cx| {
        let active = desktop.active.unwrap();
        let chat = desktop.chats.get_mut(&active).unwrap();
        let bounds = chat.composer.draft.read(cx).bounds();
        assert!(bounds.size.height > px(0.) && bounds.size.height < px(112.));
        chat.mode_cursor = Some(0);
        desktop.refocus = true;
        bounds
    });
    ui.step(|desktop, w, cx| {
        let active = desktop.active.unwrap();
        let chat = desktop.chats.get_mut(&active).unwrap();
        // Then navigation and switching pickers leave the draft in place.
        assert_eq!(chat.composer.draft.read(cx).bounds(), bounds);
        let menu = chat.mode_scroll.bounds();
        assert!(menu.size.height > px(0.));
        assert!(menu.top() >= px(0.));
        assert!(menu.bottom() <= bounds.top());
        desktop.key(&key("up"), w, cx);
    });
    ui.step(|desktop, _, cx| {
        let active = desktop.active.unwrap();
        let chat = desktop.chats.get_mut(&active).unwrap();
        let last = chat.frame.modes.len().checked_sub(1).unwrap();
        assert_eq!(chat.mode_cursor, Some(last));
        assert_eq!(chat.mode_scroll.bottom_item(), last);
        assert_eq!(chat.composer.draft.read(cx).bounds(), bounds);
        chat.open_model_menu(cx);
        desktop.refocus = true;
    });
    ui.step(|desktop, w, cx| {
        let active = desktop.active.unwrap();
        assert!(check_model_menu(desktop, active, bounds, w, cx));
        assert!(check_commands(desktop, active, w, cx));
    });
}

pub(super) fn expand_activity(ui: &mut Ui) {
    // Given a streaming reply with a single-line reasoning preview.
    ui.chat(|chat, _, cx| {
        start_streaming(chat, cx);
    });
    // When the reply completes with a thought and a tool call.
    let reply = "## 概要\n\n已读取 **README.md**。\n\n```rust\nlet x = 1;\n```\n\n|文件|数量|\n|---|---:|\n|`README.md`|1|";
    ui.chat(|chat, _, cx| {
        let bounds = chat.list.bounds_for_item(1).unwrap();
        assert_eq!(bounds.size.height, px(40.));
        assert!(chat.list.bounds_for_item(0).unwrap().size.height > px(32.));
        let mut frame = chat.frame.clone();
        frame.levels.phase = AppPhase::Idle;
        frame.step = None;
        let mut thought = frame.live.pop().unwrap();
        Arc::make_mut(&mut thought).running = false;
        Arc::make_mut(&mut frame.history).rows.extend([
            thought,
            Arc::new(Row::new(RowKind::Tool("Read README.md".into()), "Oven")),
            Arc::new(Row::new(RowKind::Assistant, reply)),
        ]);
        chat.update(frame, cx);
        chat.list.scroll_to(gpui::ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        });
    });
    // Then the group starts folded and expands to show both rows.
    ui.chat(|chat, _, _| {
        chat.list.bounds_for_item(2).unwrap();
        let Item::Summary {
            first,
            thoughts: 1,
            tools: 1,
            open: false,
            ..
        } = chat.activity.item(1)
        else {
            panic!("unexpected view state");
        };
        assert_eq!(chat.list.item_count(), 3);
        assert!(chat.list.bounds_for_item(0).unwrap().size.height >= px(90.));
        chat.activity
            .toggle(first, &chat.frame.history.rows, &chat.list);
        chat.list.scroll_to_end();
    });
    ui.chat(|chat, _, _| {
        chat.list.bounds_for_item(4).unwrap();
        assert_eq!(chat.list.item_count(), 5);
        assert!(matches!(
            chat.activity.item(1),
            Item::Summary { open: true, .. }
        ));
    });
}

#[gpui::test]
fn streaming_thought_folds_with_the_tool_and_expands(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    expand_activity(&mut ui);
}

#[gpui::test]
fn long_multilingual_draft_reveals_its_last_line(cx: &mut TestAppContext) {
    // Given a focused composer at minimum window size.
    let mut ui = Ui::new(cx);

    // When a multilingual draft wraps onto hundreds of lines.
    ui.chat(|chat, _, cx| {
        chat.composer.draft.update(cx, |field, cx| {
            field.set(
                "检查这段代码。日本語 한국어 Cafe 🦀 A message from the user.\n".repeat(500),
                cx,
            );
        })
    });
    ui.cx.update(|w, _| w.refresh());

    // Then the composer stays capped and the final caret is visible.
    ui.chat(|chat, w, cx| {
        chat.composer.draft.update(cx, |field, cx| {
            let end = field.text.encode_utf16().count();
            let bounds = field.bounds();
            assert_eq!(bounds.size.height, px(112.));
            let caret = field.bounds_for_range(end..end, bounds, w, cx).unwrap();
            assert!(caret.top() >= bounds.top());
            assert!(caret.bottom() <= bounds.bottom() + px(1.));
        })
    });
}
