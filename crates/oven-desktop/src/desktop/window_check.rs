//! Native smoke check. Only the mode switch reaches the worker. Simulated
//! conversation frames exercise the real chat list without submitting a prompt.
use super::{Desktop, Item, Panel};
use crate::model::{Row, RowKind};
use gpui::{Context, px};
use oven_app::{AgentMode, AppPhase, TurnId};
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
    Patch,
    Timeline,
    Providers,
    Preset,
    Custom,
    Models,
    Settings,
}

impl WindowCheck {
    pub fn advance(&mut self, desktop: &mut Desktop, cx: &mut Context<Desktop>) -> Option<bool> {
        if desktop.navigation.loading() {
            return None;
        }
        if desktop.error.is_some() || desktop.chats.len() != 1 {
            return Some(false);
        }
        let chat = desktop.chats.values_mut().next()?;
        if chat.error().is_some() {
            return Some(false);
        }
        *self = match *self {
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
                Arc::make_mut(&mut frame.history).rows =
                    vec![Arc::new(Row::new(RowKind::User, "检查项目"))];
                let mut thought = Row::new(RowKind::Thinking(None), "检查输入\n读取文件");
                thought.running = true;
                frame.live = vec![Arc::new(thought)];
                chat.update(frame, cx);
                Self::Streaming
            }
            Self::Streaming => {
                let bounds = chat.list.bounds_for_item(1)?;
                if bounds.size.height != px(40.) {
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
                        "已读取 **README.md**。\n\n|文件|数量|\n|---|---:|\n|`README.md`|1|",
                    )),
                ]);
                chat.update(frame, cx);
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
                if chat.list.item_count() != 3 {
                    return Some(false);
                }
                chat.activity
                    .toggle(first, &chat.frame.history.rows, &chat.list);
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
                frame.levels.phase = AppPhase::Running {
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
                let mut frame = chat.frame.clone();
                frame.pending = None;
                frame.levels.phase = AppPhase::Idle;
                chat.update(frame, cx);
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
                chat.frame.levels.provider.has_api_key = true;
                chat.switch_panel(Panel::Models);
                Self::Models
            }
            Self::Models => {
                desktop.preferences.open = true;
                desktop.preferences.expanded_provider = Some("OpenAI".into());
                Self::Settings
            }
            Self::Settings => {
                return Some(desktop.preferences.open);
            }
        };
        cx.notify();
        None
    }
}
