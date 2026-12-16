use super::*;
impl WindowCheck {
    pub(super) fn check_layout(
        &mut self,
        desktop: &mut Desktop,
        w: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> Option<bool> {
        let chat = desktop.chats.get(&desktop.active?)?;
        *self = match *self {
            Self::OutlineJump => {
                let item = chat.list.logical_scroll_top().item_ix;
                if item == 400 || !item.is_multiple_of(2) {
                    return Some(false);
                }
                let bounds = chat.list.viewport_bounds();
                let position = gpui::point(bounds.left() + px(5.), bounds.center().y);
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
                });
                Self::DragStart(position, bounds.size.width)
            }
            Self::DragStart(mut position, width) => {
                position.x += px(12.);
                w.defer(cx, move |w, cx| {
                    w.dispatch_event(
                        gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                            position,
                            pressed_button: Some(gpui::MouseButton::Left),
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
                Self::DragEnd(width)
            }
            Self::DragEnd(width) => {
                let bounds = chat.list.viewport_bounds();
                if bounds.size.width != width - px(24.) || bounds.right() > w.viewport_size().width
                {
                    return Some(false);
                }
                chat.list.set_follow_mode(gpui::FollowMode::Tail);
                Self::Latest
            }
            _ => unreachable!(),
        };
        cx.notify();
        None
    }
    pub(super) fn reading(
        &mut self,
        desktop: &mut Desktop,
        w: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> Option<bool> {
        let active = desktop.active?;
        let chat = desktop.chats.get_mut(&active)?;
        *self = match *self {
            Self::Reading => {
                chat.list.bounds_for_item(400)?;
                let mut frame = chat.frame.clone();
                let extra = if desktop.render_check.is_some() {
                    "\n\n继续输出 **测试** `let n = 1;`".repeat(500)
                } else {
                    "继续输出\n".repeat(40)
                };
                Arc::make_mut(&mut frame.live[0]).body.push_str(&extra);
                chat.update(frame, cx);
                Self::Updated
            }
            Self::Updated => {
                if chat.list.is_following_tail() || chat.list.logical_scroll_top().item_ix != 400 {
                    return Some(false);
                }
                let rail = desktop.chat_layout.scroll.0.borrow().base_handle.bounds();
                if rail.size.height < px(60.) || rail.right() > chat.list.viewport_bounds().left() {
                    return Some(false);
                }
                left_click(rail.center() - gpui::point(px(0.), px(24.)), w, cx);
                Self::OutlineJump
            }
            Self::Latest => {
                chat.list.bounds_for_item(1000)?;
                if desktop
                    .render_check
                    .as_mut()
                    .is_some_and(|check| check.sample("chat", cx))
                {
                    return None;
                }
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
                chat.trace = crate::desktop::trace::TracePanel::from_runs(vec![Run {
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
            Self::Timeline if w.viewport_size().width == px(780.) && desktop.sidebar.open => {
                // At the minimum width the toolbar uses three compact icon buttons.
                left_click(gpui::point(px(658.), px(28.)), w, cx);
                Self::ChatTab
            }
            Self::ChatTab => {
                if chat.panel() != Panel::Chat {
                    return Some(false);
                }
                left_click(gpui::point(px(701.), px(28.)), w, cx);
                Self::FilesTab
            }
            Self::FilesTab => {
                if chat.panel() != Panel::Files {
                    return Some(false);
                }
                left_click(gpui::point(px(744.), px(28.)), w, cx);
                Self::TraceTab
            }
            Self::Timeline | Self::TraceTab => {
                if chat.panel() != Panel::Trace {
                    return Some(false);
                }
                chat.switch_panel(Panel::Providers);
                Self::Providers
            }
            _ => unreachable!("unexpected window check step {self:?}"),
        };
        cx.notify();
        None
    }
}
