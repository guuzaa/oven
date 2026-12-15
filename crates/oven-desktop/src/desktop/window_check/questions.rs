use super::*;
impl WindowCheck {
    pub(super) fn questions(
        &mut self,
        desktop: &mut Desktop,
        w: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> Option<bool> {
        let active = desktop.active?;
        let chat = desktop.chats.get_mut(&active)?;
        *self = match *self {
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
                chat.frame.notice.as_mut()?.1 -= crate::desktop::NOTICE_DURATION;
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
                if chat.panel() != Panel::Chat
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
            _ => unreachable!("unexpected window check step {self:?}"),
        };
        cx.notify();
        None
    }
}
