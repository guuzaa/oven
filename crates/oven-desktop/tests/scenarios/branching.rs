use super::*;

pub(super) fn branch(run: &mut Scenario) -> anyhow::Result<()> {
    let answer = run.step("Given a completed assistant reply", |desktop, _, _| {
        let active = desktop.active?;
        let chat = desktop.chats.get_mut(&active)?;
        let position = chat
            .list
            .bounds_for_item(chat.list.item_count().checked_sub(1)?)?
            .center();
        Some(position)
    })?;
    run.app
        .simulate_mouse_down(answer, gpui::MouseButton::Right, Default::default());
    run.step("Then its menu offers Copy", |desktop, w, cx| {
        let active = desktop.active?;
        let chat = desktop.chats.get_mut(&active)?;
        let crate::desktop::menu::Subject::Message(index) = desktop.menu.as_ref()?.subject else {
            panic!("unexpected AnswerMenu state");
        };
        assert_eq!(chat.frame.history.rows.get(index)?.body, "流式回复");
        desktop.menu_key(&key("down"), w, cx);
        assert_eq!(desktop.menu.as_ref()?.selected, Some(Key::Copy));
        desktop.menu_key(&key("escape"), w, cx);
        assert!(desktop.menu.is_none());
        Some(())
    })?;
    let (original, button) = run.step("When the footer creates a branch", |desktop, _, _| {
        let active = desktop.active?;
        let chat = desktop.chats.get_mut(&active)?;
        let bounds = chat
            .list
            .bounds_for_item(chat.list.item_count().checked_sub(1)?)?;
        // Hit the first control at the bottom of the answer, below the text.
        let position = gpui::point(
            bounds.left() + px(24. + 24. + 12. + 14.),
            bounds.bottom() - px(25.),
        );
        let original = chat.frame.levels.session.id.clone()?;
        Some((original, position))
    })?;
    run.app.simulate_click(button, Default::default());
    run.step(
        "Then the new session retains the reply",
        |desktop, w, cx| {
            let active = desktop.active?;
            let chat = desktop.chats.get_mut(&active)?;
            assert!(chat.frame.levels.session.id.as_ref() != Some(&original));
            assert_eq!(chat.frame.history.rows.last()?.body, "流式回复");
            assert!(chat.frame.levels.session.id.is_some());
            let index = chat
                .frame
                .history
                .rows
                .iter()
                .position(|r| r.kind == RowKind::User)?;
            desktop.message_action(index, Key::Edit, w, cx);
            Some(())
        },
    )?;
    let selection = run.step(
        "When the user selects the original prompt",
        |desktop, w, cx| {
            let editor = desktop.editor.as_ref()?;
            assert_eq!(editor.field.read(cx).text, "首次对话测试");
            // A freshly created editor has no hit target until its first layout.
            let bounds = editor.field.read(cx).bounds();
            if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
                return None;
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
            Some(bounds.origin + gpui::point(px(5.), px(6.)))
        },
    )?;
    run.app
        .simulate_mouse_down(selection, gpui::MouseButton::Right, Default::default());
    run.step("When the edited prompt is branched", |desktop, w, cx| {
        let editor = desktop.editor.as_ref()?;
        assert_eq!(
            editor.field.read(cx).menu_actions(),
            [Key::Cut, Key::Copy, Key::Paste]
        );
        // Exercise the exact clipboard payloads without modifying the system clipboard.
        let valid = editor.field.update(cx, |f, cx| {
            let copy = f.copy_selection(false, w, cx).and_then(|item| item.text());
            if copy.as_deref() != Some("首次对话测试") || f.text != "首次对话测试" {
                return false;
            }
            let cut = f.copy_selection(true, w, cx).and_then(|item| item.text());
            if copy != cut || !f.text.is_empty() || f.menu_actions() != [Key::Paste] {
                return false;
            }
            f.paste("修改后的输入", w, cx);
            true
        });
        assert!(valid);
        desktop.branch(editor.index, Some(editor.field.read(cx).text.clone()), cx);
        Some(())
    })?;
    run.step(
        "Then the draft and original history are separate",
        |desktop, _, cx| {
            let active = desktop.active?;
            let chat = desktop.chats.get_mut(&active)?;
            assert!(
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
            Some(())
        },
    )?;
    Ok(())
}
