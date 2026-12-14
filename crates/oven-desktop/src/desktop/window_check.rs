//! Native smoke check. Only the isolated first-chat fixture submits a prompt.
use super::{ChatId, Desktop, Item, Panel, Section};
use crate::{
    i18n::Key,
    model::{Row, RowKind},
};
use gpui::{Context, EntityInputHandler, KeyDownEvent, Keystroke, Window, px};
use oven_app::{AgentMode, AnswerResponse, AppPhase, Command, TurnId, UserRequestId, UserResponse};
use std::sync::Arc;

#[derive(Default, Debug)]
pub(crate) enum WindowCheck {
    #[default]
    Open,
    Mode(AgentMode),
    Streaming,
    Folded,
    Expanded,
    Question,
    Diagnostic,
    Away(UserRequestId),
    Returned(UserRequestId),
    Reading,
    Updated,
    Latest,
    Files,
    Patch,
    Timeline,
    Providers,
    Preset,
    Custom,
    InvalidEndpoint,
    Rejected,
    Models,
    Settings,
    Languages,
    Config,
    Environment,
    Extension(Section),
    ExtensionEditor(Section),
    ModelPreferences,
    ModelParameters,
    SettingsHome,
    SettingsProviders,
    SettingsModels,
    BackToProviders,
    BackToSettings,
    BackFromSettings,
    CloseSettingsDialog,
    SettingsClosed,
    Restored,
    Notes,
    NotePreview,
    NoteEditor,
    Handoff,
    FirstChat,
    Refused,
    Configured,
    Selected,
    Partial,
    Complete,
    SearchResult,
    Ready,
    AnswerMenu,
    AnswerFooter,
    EditInput,
    FieldMenu,
    Branched(String),
    DraftBranch,
}

impl WindowCheck {
    pub fn advance(
        &mut self,
        desktop: &mut Desktop,
        w: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> Option<bool> {
        if desktop.navigation.loading() || desktop.branching {
            return None;
        }
        if desktop.error.is_some() || desktop.chats.is_empty() {
            return Some(false);
        }
        let active = desktop.active?;
        let chat = desktop.chats.get_mut(&active)?;
        if chat.error().is_some()
            && !matches!(
                self,
                Self::Diagnostic | Self::InvalidEndpoint | Self::Rejected | Self::Refused
            )
        {
            return Some(false);
        }
        *self = match *self {
            Self::Open
                if std::env::args_os()
                    .nth(3)
                    .is_some_and(|a| a == "--first-chat") =>
            {
                // Only the package checker creates this empty, isolated test home.
                let home = std::env::home_dir()?;
                if chat.panel != Panel::Providers
                    || !home.file_name()?.to_str()?.starts_with("oven-chat-")
                    || !home.join(".package-test").is_file()
                    || !chat.frame.levels.provider.needs_setup()
                    || chat.root.canonicalize().ok()?
                        != home.join("首次 对话").canonicalize().ok()?
                {
                    return Some(false);
                }
                chat.select_mode(AgentMode::Ask);
                Self::FirstChat
            }
            Self::FirstChat => {
                if !chat.idle() || chat.frame.levels.mode != AgentMode::Ask {
                    return None;
                }
                let port = std::env::var("OVEN_TEST_PORT").ok()?.parse::<u16>().ok()?;
                let url = format!("http://127.0.0.1:{port}/v1");
                chat.configure(oven_llm::ProviderName::Custom(String::new()), cx);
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
                Self::Refused
            }
            Self::Refused => {
                if chat.setup.configuring {
                    return None;
                }
                if chat.error().is_none()
                    || chat.panel != Panel::Setup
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
                if chat.panel != Panel::Chat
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
                chat.switch_panel(Panel::Models);
                chat.select_model("fixture/second".into());
                Self::Selected
            }
            Self::Selected => {
                if !chat.idle() || chat.frame.levels.model != "fixture/second" {
                    return None;
                }
                let port = std::env::var("OVEN_TEST_PORT").ok()?.parse::<u16>().ok()?;
                if chat.frame.levels.provider.base_url.as_deref()
                    != Some(&format!("http://127.0.0.1:{port}/v1"))
                    || chat.composer.draft.read(cx).text != "/review 首次对话测试"
                {
                    return Some(false);
                }
                if !chat.can_submit_message(cx) {
                    return Some(false);
                }
                chat.send(cx);
                if chat.can_submit_message(cx) {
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
                desktop.show_search(w, cx);
                desktop
                    .search
                    .update(cx, |f, cx| f.set("首次对话".into(), cx));
                Self::SearchResult
            }
            Self::SearchResult => {
                desktop.key(&key("down"), w, cx);
                if desktop.search_target != Some(super::sessions::Target::Live(active)) {
                    return Some(false);
                }
                desktop.key(&key("shift-f10"), w, cx);
                if desktop.menu.is_none() {
                    return Some(false);
                }
                desktop.menu_key(&key("escape"), w, cx);
                desktop.key(&key("enter"), w, cx);
                if desktop.filtering {
                    return Some(false);
                }
                Self::Ready
            }
            Self::Ready => {
                let position = chat
                    .list
                    .bounds_for_item(chat.list.item_count().checked_sub(1)?)?
                    .center();
                right_click(position, w, cx);
                Self::AnswerMenu
            }
            Self::AnswerMenu => {
                let super::menu::Subject::Message(index) = desktop.menu.as_ref()?.subject else {
                    return Some(false);
                };
                if chat.frame.history.rows.get(index)?.body != "流式回复" {
                    return Some(false);
                }
                desktop.menu_key(&key("down"), w, cx);
                if desktop.menu.as_ref()?.selected != Some(Key::Copy) {
                    return Some(false);
                }
                desktop.menu_key(&key("escape"), w, cx);
                if desktop.menu.is_some() {
                    return Some(false);
                }
                Self::AnswerFooter
            }
            Self::AnswerFooter => {
                let bounds = chat
                    .list
                    .bounds_for_item(chat.list.item_count().checked_sub(1)?)?;
                // Hit the first control at the bottom of the answer, below the text.
                let position = gpui::point(bounds.left() + px(38.), bounds.bottom() - px(25.));
                w.defer(cx, move |w, cx| {
                    w.dispatch_event(
                        gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                            position,
                            button: gpui::MouseButton::Left,
                            click_count: 1,
                            ..Default::default()
                        }),
                        cx,
                    );
                    w.dispatch_event(
                        gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                            position,
                            button: gpui::MouseButton::Left,
                            click_count: 1,
                            ..Default::default()
                        }),
                        cx,
                    );
                });
                Self::Branched(chat.frame.levels.session.id.clone()?)
            }
            Self::Branched(ref original) => {
                if chat.frame.levels.session.id.as_ref() == Some(original)
                    || chat.frame.history.rows.last()?.body != "流式回复"
                    || chat.frame.levels.session.id.is_none()
                {
                    return Some(false);
                }
                let index = chat
                    .frame
                    .history
                    .rows
                    .iter()
                    .position(|r| r.kind == RowKind::User)?;
                desktop.message_action(index, Key::Edit, w, cx);
                Self::EditInput
            }
            Self::EditInput => {
                let editor = desktop.editor.as_ref()?;
                if editor.field.read(cx).text != "首次对话测试" {
                    return Some(false);
                }
                editor.field.update(cx, |f, cx| {
                    f.key(
                        &key(if cfg!(target_os = "macos") {
                            "cmd-a"
                        } else {
                            "ctrl-a"
                        }),
                        w,
                        cx,
                    )
                });
                right_click(
                    editor.field.read(cx).bounds().origin + gpui::point(px(5.), px(6.)),
                    w,
                    cx,
                );
                Self::FieldMenu
            }
            Self::FieldMenu => {
                let editor = desktop.editor.as_ref()?;
                if editor.field.read(cx).menu_actions() != [Key::Cut, Key::Copy, Key::Paste] {
                    return Some(false);
                }
                // Exercise the exact clipboard payloads without modifying the system clipboard.
                let valid = editor.field.update(cx, |f, cx| {
                    let copy = f.copy_selection(false, w, cx).and_then(|item| item.text());
                    if copy.as_deref() != Some("首次对话测试") || f.text != "首次对话测试"
                    {
                        return false;
                    }
                    let cut = f.copy_selection(true, w, cx).and_then(|item| item.text());
                    if copy != cut || !f.text.is_empty() || f.menu_actions() != [Key::Paste] {
                        return false;
                    }
                    f.paste("修改后的输入", w, cx);
                    true
                });
                if !valid {
                    return Some(false);
                }
                desktop.branch(editor.index, Some(editor.field.read(cx).text.clone()), cx);
                Self::DraftBranch
            }
            Self::DraftBranch => {
                return Some(
                    chat.frame.history.rows.is_empty()
                        && chat.composer.draft.read(cx).text == "修改后的输入"
                        && desktop.chats.values().any(|c| {
                            c.frame
                                .history
                                .rows
                                .last()
                                .is_some_and(|r| r.body == "流式回复")
                        }),
                );
            }
            Self::Open => {
                let next = if chat.frame.levels.mode == AgentMode::Plan {
                    AgentMode::Agent
                } else {
                    AgentMode::Plan
                };
                chat.panel = Panel::Chat;
                chat.select_mode(next);
                Self::Mode(next)
            }
            Self::Mode(mode) => {
                if chat.frame.levels.mode != mode {
                    return None;
                }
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
                } = chat.activity.item(&chat.frame, 1)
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
                    || !matches!(
                        chat.activity.item(&chat.frame, 1),
                        Item::Summary { open: true, .. }
                    )
                {
                    return Some(false);
                }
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
                Self::Question
            }
            Self::Question => {
                if chat.prompt.question.max_offset().y <= px(0.)
                    || chat.prompt.options.max_offset().y <= px(0.)
                    || chat.list.item_count() != 5
                {
                    return None;
                }
                chat.frame.notice = Some(("\n 已保存\n详情".into(), std::time::Instant::now()));
                if chat.notice() != Some("已保存") {
                    return Some(false);
                }
                chat.frame.error = Some(Arc::new("模拟错误详情\n".repeat(60).into()));
                chat.prompt
                    .answer
                    .update(cx, |field, cx| field.set("多行输入\n".repeat(12), cx));
                Self::Diagnostic
            }
            Self::Diagnostic => {
                let question = chat.prompt.question.bounds();
                let options = chat.prompt.options.bounds();
                if chat.notice().is_some()
                    || question.top() < px(0.)
                    || question.bottom() > options.top()
                    || options.bottom() + px(160.) > w.viewport_size().height
                {
                    return Some(false);
                }
                chat.dismiss_error();
                chat.frame.notice.as_mut()?.1 -= super::NOTICE_DURATION;
                if chat.notice().is_some() {
                    return Some(false);
                }
                chat.frame.error = None;
                chat.frame.notice = None;
                let request = chat.pending()?.id;
                chat.prompt
                    .answer
                    .update(cx, |field, cx| field.set("回答🦀".into(), cx));
                chat.switch_panel(Panel::Files);
                let root = chat.root.clone();
                desktop.open(root, None, cx);
                Self::Away(request)
            }
            Self::Away(request) => {
                if chat.pending().is_some() {
                    return Some(false);
                }
                let original = desktop.chats.iter().find_map(|(&id, c)| {
                    c.pending().is_some_and(|p| p.id == request).then_some(id)
                })?;
                desktop.activate(original, cx);
                Self::Returned(request)
            }
            Self::Returned(request) => {
                if chat.panel != Panel::Chat
                    || chat.pending()?.id != request
                    || chat.prompt.answer.read(cx).text != "回答🦀"
                    || !chat.prompt.answer.read(cx).focus.is_focused(w)
                {
                    return Some(false);
                }
                if !check_answer(desktop, active, request, w, cx) {
                    return Some(false);
                }
                let chat = desktop.chats.get_mut(&active)?;
                let mut frame = chat.frame.clone();
                frame.pending = None;
                frame.levels.phase = AppPhase::Running {
                    turn_id: TurnId::next(),
                };
                Arc::make_mut(&mut frame.history).rows = (0..1000)
                    .map(|i| {
                        Arc::new(Row::new(
                            if i % 2 == 0 {
                                RowKind::User
                            } else {
                                RowKind::Assistant
                            },
                            format!("消息 {i}"),
                        ))
                    })
                    .collect();
                frame.live = vec![Arc::new(Row::new(RowKind::Assistant, "第一段"))];
                chat.update(frame, cx);
                chat.list.scroll_to(gpui::ListOffset {
                    item_ix: 400,
                    offset_in_item: px(0.),
                });
                Self::Reading
            }
            Self::Reading => {
                chat.list.bounds_for_item(400)?;
                let mut frame = chat.frame.clone();
                Arc::make_mut(&mut frame.live[0])
                    .body
                    .push_str(&"继续输出\n".repeat(40));
                chat.update(frame, cx);
                Self::Updated
            }
            Self::Updated => {
                if chat.list.is_following_tail() || chat.list.logical_scroll_top().item_ix != 400 {
                    return Some(false);
                }
                chat.list.set_follow_mode(gpui::FollowMode::Tail);
                Self::Latest
            }
            Self::Latest => {
                chat.list.bounds_for_item(1000)?;
                let mut frame = chat.frame.clone();
                frame.levels.phase = AppPhase::Idle;
                frame.live.clear();
                let mut file = crate::model::FileChange {
                    path: "示例 文件.rs".into(),
                    ..Default::default()
                };
                file.append("- old\n+ new", false);
                file.append("目标内容不唯一", true);
                file.append("- new\n+ final", false);
                Arc::make_mut(&mut frame.history).files = Arc::new(vec![file]);
                chat.update(frame, cx);
                chat.files.toggle("示例 文件.rs", &chat.frame.history.files);
                chat.switch_panel(Panel::Files);
                Self::Files
            }
            Self::Files => {
                chat.files.state.bounds_for_item(2)?;
                if chat.files.state.item_count() != 4 {
                    return Some(false);
                }
                chat.switch_panel(Panel::Patch);
                chat.patch
                    .loaded(Ok(vec!["- 原内容\n+ 新内容\n".repeat(24); 120]));
                Self::Patch
            }
            Self::Patch => {
                chat.patch.list.bounds_for_item(0)?;
                if chat.patch.list.item_count() != 120 {
                    return Some(false);
                }
                use crate::model::timeline::{Kind, Run, Span};
                chat.trace = super::view::trace::TracePanel::from_runs(vec![Run {
                    id: "window-check".into(),
                    stats: oven_app::trace::TraceStats {
                        elapsed_ms: 250,
                        steps: 1,
                        ..Default::default()
                    },
                    damaged: 0,
                    tasks: Arc::new(vec![Default::default()]),
                    spans: Arc::new(vec![Span {
                        task: 0,
                        kind: Kind::Step(1),
                        start_ms: 10,
                        duration_ms: 240,
                        status: None,
                    }]),
                }]);
                chat.switch_panel(Panel::Trace);
                Self::Timeline
            }
            Self::Timeline => {
                if chat.panel != Panel::Trace {
                    return Some(false);
                }
                chat.switch_panel(Panel::Providers);
                Self::Providers
            }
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
                if chat.panel != Panel::Setup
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
                if chat.panel != Panel::Chat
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
                desktop.show_settings(cx);
                Self::Settings
            }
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
                if desktop.preferences.cursor.map(|i| super::Locale::ALL[i]) != Some(desktop.lang) {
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
                    || chat.panel != Panel::Setup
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
                if desktop.preferences.open || chat.panel != Panel::Providers {
                    return Some(false);
                }
                desktop.open_panel(Panel::Models, cx);
                Self::SettingsModels
            }
            Self::SettingsModels => {
                if chat.panel != Panel::Models || !chat.in_settings() {
                    return Some(false);
                }
                let choice = chat.frame.levels.models[0].clone();
                desktop.activate_model(&choice, cx);
                desktop.key(&key("escape"), w, cx);
                if desktop.chats[&active].panel != Panel::Models
                    || !desktop.chats[&active].in_settings()
                {
                    return Some(false);
                }
                desktop.key(&key("escape"), w, cx);
                Self::BackToProviders
            }
            Self::BackToProviders => {
                if chat.panel != Panel::Providers || !chat.in_settings() {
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
                    || chat.panel != Panel::Models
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
                if !chat.in_settings() || chat.panel != Panel::Providers {
                    return Some(false);
                }
                desktop.close_settings(cx);
                Self::SettingsClosed
            }
            Self::SettingsClosed => {
                if desktop.preferences.open || chat.in_settings() || chat.panel != Panel::Models {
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
            Self::Restored => {
                let rows = &chat.frame.history.rows;
                if !(chat.frame.levels.session.id.as_deref() == Some("upgrade-fixture")
                    && rows.len() == 2
                    && rows[0].kind == RowKind::User
                    && rows[0].body == "升级前的问题"
                    && rows[1].kind == RowKind::Assistant
                    && rows[1].body == "保留的回答")
                {
                    return Some(false);
                }
                desktop.show_settings(cx);
                desktop.show_section(Section::Memory, cx);
                Self::Notes
            }
            Self::Notes => {
                if chat.notes.busy {
                    return None;
                }
                if desktop.preferences.open
                    || chat.panel != Panel::Memory
                    || chat.notes.rows.len() != 1
                    || chat.notes.rows[0].source.as_deref() != Some("fixture")
                {
                    return Some(false);
                }
                chat.notes.select(Some(0), cx);
                desktop.refocus = true;
                Self::NotePreview
            }
            Self::NotePreview => {
                if chat.notes.editing || chat.notes.focus().is_some() {
                    return Some(false);
                }
                desktop.key(&key("enter"), w, cx);
                Self::NoteEditor
            }
            Self::NoteEditor => {
                let body = chat.notes.body.read(cx);
                if chat.panel != Panel::Memory
                    || !body.focus.is_focused(w)
                    || body.text.trim() != "保留项目知识"
                {
                    return Some(false);
                }
                desktop.navigate_back(cx);
                let notes = &desktop.chats[&active].notes;
                if notes.editing || notes.selected != Some(0) {
                    return Some(false);
                }
                desktop.key(&key("escape"), w, cx);
                let chat = &desktop.chats[&active];
                if chat.notes.selected.is_some()
                    || chat.panel != Panel::Memory
                    || !chat.in_settings()
                {
                    return Some(false);
                }
                desktop.navigate_back(cx);
                if !desktop.preferences.open || desktop.preferences.section.is_some() {
                    return Some(false);
                }
                desktop.close_settings(cx);
                desktop.handoff(active, cx);
                Self::Handoff
            }
            Self::Handoff => {
                let draft = &chat.composer.draft.read(cx).text;
                return Some(
                    chat.frame.levels.session.id.is_none()
                        && draft.contains("升级前的问题")
                        && draft.contains("保留的回答")
                        && draft.contains("upgrade-fixture")
                        && chat.frame.history.rows.is_empty()
                        && chat.frame.levels.phase.is_idle(),
                );
            }
        };
        cx.notify();
        None
    }
}

fn right_click(position: gpui::Point<gpui::Pixels>, w: &mut Window, cx: &mut Context<Desktop>) {
    w.defer(cx, move |w, cx| {
        w.dispatch_event(
            gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                position,
                button: gpui::MouseButton::Right,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
    });
}

fn key(name: &'static str) -> KeyDownEvent {
    KeyDownEvent {
        keystroke: Keystroke::parse(name).unwrap(),
        is_held: false,
        prefer_character_input: false,
    }
}

const UNDO: &str = if cfg!(target_os = "macos") {
    "cmd-z"
} else {
    "ctrl-z"
};

// Route synthetic commands to a private receiver so this check cannot contact a model.
fn check_answer(
    desktop: &mut Desktop,
    id: ChatId,
    request: UserRequestId,
    w: &mut Window,
    cx: &mut Context<Desktop>,
) -> bool {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let chat = desktop.chats.get_mut(&id).unwrap();
    let worker = std::mem::replace(&mut chat.tx, tx);
    let answer = chat.prompt.answer.clone();
    answer.update(cx, |field, cx| {
        field.replace_and_mark_text_in_range(None, "zh", Some(2..2), w, cx);
        field.replace_and_mark_text_in_range(None, "zhong", Some(5..5), w, cx);
    });
    desktop.key(&key("enter"), w, cx);
    desktop.key(&key("escape"), w, cx);
    if rx.try_recv().is_ok() || !answer.read(cx).composing() {
        return false;
    }
    let edited = answer.update(cx, |field, cx| {
        let redo = if cfg!(target_os = "macos") {
            "cmd-shift-z"
        } else {
            "ctrl-y"
        };
        if field.marked_text_range(w, cx) != Some(4..9) {
            return false;
        }
        field.replace_text_in_range(None, "中文", w, cx);
        field.key(&key(UNDO), w, cx);
        if field.text != "回答🦀" || field.composing() {
            return false;
        }
        field.replace_and_mark_text_in_range(None, "qu", None, w, cx);
        field.replace_text_in_range(None, "", w, cx);
        field.key(&key(redo), w, cx);
        field.key(&key("shift-left"), w, cx);
        field.key(&key("shift-left"), w, cx);
        // Exercise paste without touching the user's system clipboard.
        field.paste("多行\r\n回答", w, cx);
        if field.text != "回答🦀多行\n回答" {
            return false;
        }
        field.key(&key(UNDO), w, cx);
        let selection = field.selected_text_range(false, w, cx).unwrap();
        if field.text != "回答🦀中文" || !selection.reversed || selection.range != (4..6) {
            return false;
        }
        field.key(&key("right"), w, cx);
        field.key(&key("shift-enter"), w, cx);
        if field.text != "回答🦀中文\n" {
            return false;
        }
        field.replace_and_mark_text_in_range(None, "新行", None, w, cx);
        field.unmark_text(w, cx);
        if cfg!(target_os = "macos") {
            field.key(&key("cmd-backspace"), w, cx);
            if field.text != "回答🦀中文\n" {
                return false;
            }
            field.key(&key(UNDO), w, cx);
        }
        if field.text != "回答🦀中文\n新行" {
            return false;
        }
        field.key(&key(UNDO), w, cx);
        field.key(&key(UNDO), w, cx);
        field.text == "回答🦀中文"
    });
    if !edited {
        return false;
    }
    desktop.key(&key("enter"), w, cx);
    desktop.key(&key("enter"), w, cx);
    let chat = desktop.chats.get_mut(&id).unwrap();
    let Ok(Command::Respond {
        request_id,
        response: UserResponse::Answer(AnswerResponse::Answered { answer: text }),
    }) = rx.try_recv()
    else {
        return false;
    };
    if request_id != request
        || text != "回答🦀中文"
        || rx.try_recv().is_ok()
        || chat.pending().is_some()
    {
        return false;
    }
    // The same ID after an acknowledgement means the answer wasn't accepted.
    let mut frame = chat.frame.clone();
    frame.commands_processed += 1;
    chat.update(frame, cx);
    if chat.pending().is_none_or(|p| p.id != request) || answer.read(cx).text != "回答🦀中文"
    {
        return false;
    }

    // A new request must clear the previous draft. Enter alone cannot approve it.
    let approval = UserRequestId::next();
    let mut frame = chat.frame.clone();
    frame.pending = crate::model::Prompt::from_event(oven_app::AgentEvent::Tool(
        oven_app::ToolEvent::ApprovalRequested {
            request_id: approval,
            call_id: oven_app::ToolCallId::next(),
            name: "example".into(),
            view: oven_app::ToolView::named("example"),
        },
    ));
    chat.update(frame, cx);
    answer.update(cx, |field, cx| field.key(&key(UNDO), w, cx));
    if !answer.read(cx).text.is_empty() {
        return false;
    }
    desktop.key(&key("enter"), w, cx);
    if rx.try_recv().is_ok() {
        return false;
    }
    desktop.key(&key("up"), w, cx);
    desktop.key(&key("enter"), w, cx);
    let chat = desktop.chats.get_mut(&id).unwrap();
    let Ok(Command::Respond {
        request_id,
        response: UserResponse::Approval(oven_app::ApprovalDecision::Approved),
    }) = rx.try_recv()
    else {
        return false;
    };
    let mut frame = chat.frame.clone();
    frame.commands_processed += 1;
    frame.pending = None;
    chat.update(frame, cx);
    if request_id != approval || rx.try_recv().is_ok() {
        return false;
    }
    let turn = chat.frame.levels.phase.turn_id();
    chat.switch_panel(Panel::Files);
    desktop.filtering = true;
    // Esc dismisses search even after focus moved, then returns from the panel.
    desktop.key(&key("escape"), w, cx);
    if desktop.filtering || desktop.chats[&id].panel != Panel::Files {
        return false;
    }
    desktop.key(&key("escape"), w, cx);
    if desktop.chats[&id].panel != Panel::Chat || rx.try_recv().is_ok() {
        return false;
    }
    desktop.key(&key("escape"), w, cx);
    desktop.key(&key("escape"), w, cx);
    let chat = desktop.chats.get_mut(&id).unwrap();
    chat.tx = worker;
    chat.frame.commands_processed += 1;
    matches!(rx.try_recv(),Ok(Command::Cancel{turn_id}) if Some(turn_id)==turn)
        && rx.try_recv().is_err()
}

// Capture form submissions without writing any configuration or contacting a provider.
fn setup_command(chat: &mut super::Chat, cx: &mut Context<Desktop>) -> Option<String> {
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
