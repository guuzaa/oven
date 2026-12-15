use super::*;
impl WindowCheck {
    pub(super) fn branching(
        &mut self,
        desktop: &mut Desktop,
        w: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> Option<bool> {
        let active = desktop.active?;
        let chat = desktop.chats.get_mut(&active)?;
        *self = match *self {
            Self::Ready => {
                let position = chat
                    .list
                    .bounds_for_item(chat.list.item_count().checked_sub(1)?)?
                    .center();
                right_click(position, w, cx);
                Self::AnswerMenu
            }
            Self::AnswerMenu => {
                let crate::desktop::menu::Subject::Message(index) = desktop.menu.as_ref()?.subject
                else {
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
            _ => unreachable!("unexpected window check step {self:?}"),
        };
        cx.notify();
        None
    }
}
