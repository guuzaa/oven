use super::*;

pub(super) fn branch(run: &mut Scenario) -> anyhow::Result<()> {
    fork_while_streaming(run)?;
    edit_prompt(run)
}

fn fork_while_streaming(run: &mut Scenario) -> anyhow::Result<()> {
    let original = run.step("Given a completed assistant reply", |desktop, _, cx| {
        let active = desktop.active?;
        let session = desktop.sessions.get_mut(&active)?;
        session
            .composer
            .draft
            .update(cx, |f, cx| f.set("继续".into(), cx));
        session.send(cx);
        Some(active)
    })?;
    run.step("While the next reply is streaming", |desktop, _, cx| {
        let session = desktop.sessions.get_mut(&original)?;
        if session.frame.live.last()?.body != "后续" {
            return None;
        }
        assert!(!session.idle());
        assert_eq!(
            session.frame.live.last()?.model.as_deref(),
            Some("fixture/second")
        );
        session
            .composer
            .draft
            .update(cx, |f, cx| f.set("补充要求".into(), cx));
        Some(())
    })?;
    #[cfg(debug_assertions)]
    {
        assert!(run.app.debug_bounds("cancel").is_none());
        let send = run.app.debug_bounds("send").unwrap();
        run.app.simulate_click(send.center(), Default::default());
    }
    #[cfg(not(debug_assertions))]
    run.app.simulate_keystrokes("enter");
    let answer = run.step("When the driver accepts a follow-up", |desktop, _, _| {
        let session = &desktop.sessions[&original];
        let input = session.frame.queued_inputs.first()?;
        assert!(input.deferred);
        assert_eq!(input.label, "补充要求");
        Some(session.list.bounds_for_item(1)?.center())
    })?;
    #[cfg(debug_assertions)]
    {
        run.app
            .simulate_mouse_move(answer, None, Default::default());
        assert!(
            run.app.debug_bounds("branch-1").is_some(),
            "previous reply lost its fork button"
        );
        assert!(run.app.debug_bounds("branch-3").is_none());
        assert!(run.app.debug_bounds("edit-2").is_none());
    }
    run.app
        .simulate_mouse_down(answer, gpui::MouseButton::Right, Default::default());
    run.step("Then its menu offers Copy and Fork", |desktop, w, cx| {
        let active = desktop.active?;
        let session = desktop.sessions.get_mut(&active)?;
        let crate::desktop::menu::Subject::Message(index) = desktop.menu.as_ref()?.subject else {
            panic!("unexpected AnswerMenu state");
        };
        assert_eq!(session.frame.history.blocks.get(index)?.body, "流式回复");
        desktop.menu_key(&key("down"), w, cx);
        assert_eq!(desktop.menu.as_ref()?.selected, Some(Key::Copy));
        desktop.menu_key(&key("down"), w, cx);
        assert_eq!(desktop.menu.as_ref()?.selected, Some(Key::Fork));
        desktop.menu_key(&key("escape"), w, cx);
        assert!(desktop.menu.is_none());
        Some(())
    })?;
    #[cfg(debug_assertions)]
    {
        run.app
            .simulate_mouse_move(answer, None, Default::default());
        let branch = run
            .app
            .debug_bounds("branch-1")
            .expect("first answer branch");
        run.app.simulate_click(branch.center(), Default::default());
    }
    #[cfg(not(debug_assertions))]
    run.step("Branch the first answer", |d, _, cx| {
        d.branch(1, cx);
        Some(())
    })?;
    run.step("Then the new session retains the reply", |desktop, _, _| {
        let active = desktop.active?;
        assert_ne!(active, original);
        let source = &desktop.sessions[&original];
        assert_eq!(source.frame.live.last()?.body, "后续");
        let session = &desktop.sessions[&active];
        assert_ne!(
            session.frame.levels.session.id,
            source.frame.levels.session.id
        );
        assert_eq!(session.title(desktop.lang), "首次对话测试(1)");
        assert_eq!(session.frame.history.blocks.len(), 2);
        assert_eq!(session.frame.history.blocks.last()?.body, "流式回复");
        assert_eq!(
            session.frame.history.blocks.last()?.model.as_deref(),
            Some("fixture/second")
        );
        assert!(session.frame.levels.session.id.is_some());
        Some(())
    })?;
    std::fs::write(
        fixture_home(".first-chat-test")?.join(common::BRANCH_OPENED),
        "",
    )?;
    run.step(
        "Then the source finishes in the background",
        |desktop, _, _| {
            let source = &desktop.sessions[&original];
            if !source.idle() || source.frame.history.blocks.len() < 6 {
                return None;
            }
            assert_eq!(source.frame.history.blocks[3].body, "后续生成完成");
            assert_eq!(source.frame.history.blocks[4].body, "补充要求");
            assert_eq!(source.frame.history.blocks[5].body, "追发已收到");
            assert_eq!(
                desktop.sessions[&desktop.active?]
                    .frame
                    .history
                    .blocks
                    .len(),
                2
            );
            Some(())
        },
    )
}

fn edit_prompt(run: &mut Scenario) -> anyhow::Result<()> {
    run.step(
        "Given a separate draft with an attachment",
        |desktop, w, cx| {
            let session = desktop.sessions.get_mut(&desktop.active?)?;
            session
                .composer
                .draft
                .update(cx, |f, cx| f.set("未发送的草稿".into(), cx));
            session.composer.draft.update(cx, |f, cx| {
                f.insert_item(
                    crate::ui::input::inline::Item::Image(
                        oven_app::images::from_rgba(1, 1, vec![255; 4]).unwrap(),
                    ),
                    cx,
                )
            });
            desktop.message_action(0, Key::Edit, w, cx);
            Some(())
        },
    )?;
    run.step("When the inline edit is blank", |desktop, w, cx| {
        assert!(desktop.editor.is_none());
        let session = &desktop.sessions[&desktop.active?];
        let input = session.composer.input();
        assert!(input.read(cx).focus.is_focused(w));
        assert_eq!(input.read(cx).text, "首次对话测试");
        input.update(cx, |f, cx| f.set("  ".into(), cx));
        assert!(!desktop.can_confirm_edit(session, cx));
        Some(())
    })?;
    #[cfg(debug_assertions)]
    {
        let card = run.app.debug_bounds("composer").unwrap();
        for action in ["confirm-message-edit", "back-message-edit"] {
            let button = run.app.debug_bounds(action).unwrap();
            assert!(card.contains(&button.center()));
            assert!(run.app.debug_bounds("send").is_none());
            run.app.simulate_click(button.center(), Default::default());
        }
    }
    #[cfg(not(debug_assertions))]
    run.app.simulate_keystrokes("escape");
    let original = run.step("When the original prompt is edited", |desktop, w, cx| {
        let session = &desktop.sessions[&desktop.active?];
        assert!(session.composer.edit.is_none());
        assert_eq!(
            session.composer.input().read(cx).text,
            "未发送的草稿\u{fffc}"
        );
        assert_eq!(session.composer.draft.read(cx).images().count(), 1);
        assert_eq!(session.frame.history.blocks.first()?.kind, BlockKind::User);
        let original = (
            desktop.active?,
            session.saved_id()?.to_owned(),
            desktop.sessions.len(),
        );
        desktop.message_action(0, Key::Edit, w, cx);
        Some(original)
    })?;
    let selection = run.step(
        "When the user selects the original prompt",
        |desktop, w, cx| {
            let editor = desktop.sessions[&desktop.active?].composer.edit.as_ref()?;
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
    run.step("When the edited prompt is resent", |desktop, w, cx| {
        let editor = desktop.sessions[&desktop.active?].composer.edit.as_ref()?;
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
        Some(())
    })?;
    #[cfg(debug_assertions)]
    {
        let button = run.app.debug_bounds("confirm-message-edit").unwrap();
        run.app.simulate_click(button.center(), Default::default());
    }
    #[cfg(not(debug_assertions))]
    run.app.simulate_keystrokes("enter");
    run.step(
        "Then the same session contains the replacement and its reply",
        |desktop, _, cx| {
            let active = desktop.active?;
            let session = &desktop.sessions[&active];
            assert!(session.composer.edit.is_none());
            assert_eq!(session.composer.last, "修改后的输入");
            assert_eq!(
                session.composer.input().read(cx).text,
                "未发送的草稿\u{fffc}"
            );
            assert_eq!(session.composer.draft.read(cx).images().count(), 1);
            if !session.idle() || session.frame.history.blocks.first()?.body != "修改后的输入"
            {
                return None;
            }
            assert_eq!(
                (
                    active,
                    session.saved_id()?.to_owned(),
                    desktop.sessions.len()
                ),
                original
            );
            assert_eq!(session.frame.history.blocks.len(), 2);
            assert_eq!(session.frame.history.blocks[1].kind, BlockKind::Assistant);
            Some(())
        },
    )?;
    Ok(())
}
