use super::*;
impl WindowCheck {
    pub(super) fn conversation(
        &mut self,
        desktop: &mut Desktop,
        w: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> Option<bool> {
        let active = desktop.active?;
        let chat = desktop.chats.get_mut(&active)?;
        *self = match *self {
            Self::Open if desktop.render_check.is_some() => {
                chat.switch_panel(Panel::Chat);
                chat.composer.draft.update(cx, |f, cx| {
                    f.set(
                        "检查这段代码。日本語 한국어 Cafe 🦀 A message from the user.\n"
                            .repeat(500),
                        cx,
                    );
                });
                desktop.refocus = true;
                Self::LongDraft
            }
            Self::Open | Self::LongDraft => {
                if let Some(check) = &mut desktop.render_check {
                    if check.sample("draft", cx) {
                        return None;
                    }
                    if !draft_end_visible(chat, w, cx) {
                        return Some(false);
                    }
                }
                let Some(next) = switch_empty_chat_mode(desktop, active, cx) else {
                    return Some(false);
                };
                Self::Mode(next)
            }
            Self::Mode(mode) => {
                if chat.frame.levels.mode != mode {
                    return None;
                }
                let bounds = chat.composer.draft.read(cx).bounds();
                if bounds.size.height <= px(0.) || bounds.size.height >= px(112.) {
                    return None;
                }
                if let Some(check) = &mut desktop.render_check {
                    check.stage = Some("mode-enter");
                }
                chat.mode_cursor = Some(0);
                desktop.refocus = true;
                Self::ModeMenu(bounds)
            }
            Self::ModeMenu(bounds) => {
                if chat.composer.draft.read(cx).bounds() != bounds {
                    return Some(false);
                }
                let menu = chat.mode_scroll.bounds();
                if menu.size.height <= px(0.) || menu.top() < px(0.) || menu.bottom() > bounds.top()
                {
                    return Some(false);
                }
                desktop.key(&key("up"), w, cx);
                Self::ModeMoved(bounds)
            }
            Self::ModeMoved(bounds) => {
                let last = chat.frame.modes.len().checked_sub(1)?;
                if chat.mode_cursor != Some(last)
                    || chat.mode_scroll.bottom_item() != last
                    || chat.composer.draft.read(cx).bounds() != bounds
                {
                    return Some(false);
                }
                chat.open_model_menu(cx);
                desktop.refocus = true;
                Self::ModelMenu(bounds)
            }
            Self::ModelMenu(bounds) => {
                if !check_model_menu(desktop, active, bounds, w, cx)
                    || !check_commands(desktop, active, w, cx)
                {
                    return Some(false);
                }
                let chat = desktop.chats.get_mut(&active)?;
                start_streaming(chat, cx);
                Self::Streaming
            }
            Self::Streaming => {
                let bounds = chat.list.bounds_for_item(1)?;
                if bounds.size.height != px(40.)
                    || chat.list.bounds_for_item(0)?.size.height <= px(32.)
                {
                    return Some(false);
                }
                let mut frame = chat.frame.clone();
                frame.levels.phase = AppPhase::Idle;
                frame.step = None;
                let mut thought = frame.live.pop()?;
                Arc::make_mut(&mut thought).running = false;
                Arc::make_mut(&mut frame.history).rows.extend([
                    thought,
                    Arc::new(Row::new(RowKind::Tool("Read README.md".into()), "Oven")),
                    Arc::new(Row::new(
                        RowKind::Assistant,
                        "## 概要\n\n已读取 **README.md**。\n\n```rust\nlet x = 1;\n```\n\n|文件|数量|\n|---|---:|\n|`README.md`|1|",
                    )),
                ]);
                chat.update(frame, cx);
                chat.list.scroll_to(gpui::ListOffset {
                    item_ix: 0,
                    offset_in_item: px(0.),
                });
                Self::Folded
            }
            Self::Folded => {
                chat.list.bounds_for_item(2)?;
                let Item::Summary {
                    first,
                    thoughts: 1,
                    tools: 1,
                    open: false,
                    ..
                } = chat.activity.item(1)
                else {
                    return Some(false);
                };
                if chat.list.item_count() != 3
                    || chat.list.bounds_for_item(0)?.size.height < px(90.)
                {
                    return Some(false);
                }
                chat.activity
                    .toggle(first, &chat.frame.history.rows, &chat.list);
                chat.list.scroll_to_end();
                Self::Expanded
            }
            Self::Expanded => {
                chat.list.bounds_for_item(4)?;
                if chat.list.item_count() != 5
                    || !matches!(chat.activity.item(1), Item::Summary { open: true, .. })
                {
                    return Some(false);
                }
                ask_question(chat, cx);
                Self::Question
            }
            _ => unreachable!("unexpected window check step {self:?}"),
        };
        cx.notify();
        None
    }
}

fn ask_question(chat: &mut super::super::Chat, cx: &mut Context<Desktop>) {
    let mut frame = chat.frame.clone();
    frame.levels.phase = AppPhase::Awaiting {
        turn_id: TurnId::next(),
    };
    frame.pending = crate::model::Prompt::from_event(oven_app::AgentEvent::Tool(
        oven_app::ToolEvent::QuestionAsked {
            request_id: oven_app::UserRequestId::next(),
            question: oven_app::Question {
                question: "选择 **项目** 中的文件。\n\n".repeat(40),
                options: (0..20)
                    .map(|i| oven_app::QuestionOption {
                        label: format!("选项 {i}"),
                        description: Some("包含空格的路径 ".repeat(8)),
                    })
                    .collect(),
            },
        },
    ));
    chat.update(frame, cx);
}

fn draft_end_visible(chat: &super::super::Chat, w: &mut Window, cx: &mut Context<Desktop>) -> bool {
    chat.composer.draft.update(cx, |f, cx| {
        let end = f.text.encode_utf16().count();
        let bounds = f.bounds();
        bounds.size.height == px(112.)
            && f.bounds_for_range(end..end, bounds, w, cx)
                .is_some_and(|caret| {
                    caret.top() >= bounds.top() && caret.bottom() <= bounds.bottom() + px(1.)
                })
    })
}

fn start_streaming(chat: &mut super::super::Chat, cx: &mut Context<Desktop>) {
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

fn switch_empty_chat_mode(
    desktop: &mut Desktop,
    active: ChatId,
    cx: &mut Context<Desktop>,
) -> Option<AgentMode> {
    let chat = desktop.chats.get_mut(&active)?;
    let next = if chat.frame.levels.mode == AgentMode::Plan {
        AgentMode::Agent
    } else {
        AgentMode::Plan
    };
    chat.switch_panel(Panel::Chat);
    chat.composer
        .draft
        .update(cx, |f, cx| f.set("/plug".into(), cx));
    desktop.refocus = true;
    if let Some(check) = &mut desktop.render_check {
        check.mode_change = Some((next, Instant::now()));
    }
    chat.select_mode(next);
    chat.show_empty_chat().then_some(next)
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
