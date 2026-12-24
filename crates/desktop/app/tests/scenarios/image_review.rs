use super::*;

#[gpui::test]
fn review_a_fix_after_discussing_an_image(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::image_review, review);
}

fn add_model(run: &mut Scenario) -> anyhow::Result<()> {
    let home = fixture_home(".first-chat-test")?;
    let project = home.join("首次 对话").canonicalize()?;
    let url = format!(
        "http://127.0.0.1:{}/v1",
        std::env::var("OVEN_TEST_PORT")?.parse::<u16>()?
    );
    run.step(
        "Given a new user who wants to ask about a screenshot",
        |d, _, cx| {
            assert_eq!(d.sessions[&d.active?].root.canonicalize().unwrap(), project);
            assert!(d.sessions[&d.active?].frame.levels.provider.needs_setup());
            d.show_settings(cx);
            d.show_section(Section::Models, cx);
            d.open_panel(Panel::Providers, cx);
            assert_eq!(d.sessions[&d.active?].panel(), Panel::Providers);
            Some(())
        },
    )?;
    run.step(
        "When they add their first model through custom provider setup",
        |d, w, cx| {
            d.key(&key("up"), w, cx);
            d.key(&key("enter"), w, cx);
            let session = d.sessions.get_mut(&d.active?)?;
            assert_eq!(session.panel(), Panel::Setup);
            for (field, value) in [
                (&session.setup.provider, "fixture"),
                (&session.setup.endpoint, url.as_str()),
                (&session.setup.model, "first"),
                (&session.setup.key, "corrected"),
            ] {
                field.update(cx, |f, cx| f.set(value.to_owned(), cx));
            }
            session.send(cx);
            Some(())
        },
    )?;
    run.step("Then saving returns to model settings", |d, _, _| {
        let session = &d.sessions[&d.active?];
        if !session.idle() {
            return None;
        }
        assert!(d.preferences.open);
        assert_eq!(d.preferences.section, Some(Section::Models));
        assert_eq!(session.panel(), Panel::Session);
        assert_eq!(session.frame.levels.model, "fixture/first");
        assert!(
            session
                .frame
                .levels
                .models
                .iter()
                .any(|m| m.id == "fixture/first")
        );
        Some(())
    })?;
    run.app.simulate_keystrokes("escape escape");
    Ok(())
}

fn review(run: &mut Scenario) -> anyhow::Result<()> {
    add_model(run)?;
    run.step(
        "When they paste a screenshot alongside a question",
        |d, _, cx| {
            let id = d.active?;
            d.sessions[&id].composer.draft.update(cx, |f, cx| {
                f.set("保存按钮上的字几乎看不见，是什么原因？".into(), cx)
            });
            Some(())
        },
    )?;
    run.app
        .write_to_clipboard(gpui::ClipboardItem::new_image(&gpui::Image::from_bytes(
            gpui::ImageFormat::Png,
            include_bytes!("button.png").to_vec(),
        )));
    run.app.simulate_keystrokes("secondary-v");
    let image = run.step(
        "When they send the question after the preview appears",
        |d, _, cx| {
            let session = &d.sessions[&d.active?];
            if session.composer.draft.read(cx).importing() {
                return None;
            }
            assert_eq!(session.composer.draft.read(cx).images().count(), 1);
            let image = session
                .composer
                .draft
                .read(cx)
                .images()
                .next()
                .unwrap()
                .clone();
            assert!(session.can_submit_message(cx));
            d.session_action(d.active?, cx, crate::desktop::Session::send);
            Some(image)
        },
    )?;
    let saved_id = run.step(
        "Then the reply and screenshot stay together and the composer clears",
        |d, _, cx| {
            let session = &d.sessions[&d.active?];
            if !session.idle() {
                return None;
            }
            assert!(session.error().is_none());
            assert!(session.composer.draft.read(cx).images().next().is_none());
            assert!(session.composer.draft.read(cx).text.is_empty());
            let rows = &session.frame.history.blocks;
            assert_eq!(rows[0].images.as_slice(), std::slice::from_ref(&image));
            assert_eq!(rows.last()?.body, "按钮文字对比度太低");
            session.frame.levels.session.id.clone()
        },
    )?;
    run.step(
        "When they ask how to fix the contrast without changing the background",
        |d, _, cx| {
            let id = d.active?;
            d.sessions[&id].composer.draft.update(cx, |f, cx| {
                f.set("背景色要保留，文字换成什么颜色？".into(), cx)
            });
            d.session_action(id, cx, crate::desktop::Session::send);
            Some(())
        },
    )?;
    let stylesheet = run.step(
        "Then the same chat suggests a darker foreground",
        |d, _, _| {
            let session = &d.sessions[&d.active?];
            if !session.idle() || session.frame.history.blocks.len() < 4 {
                return None;
            }
            assert_eq!(session.frame.levels.session.id.as_ref(), Some(&saved_id));
            assert_eq!(
                session.frame.history.blocks.last()?.body,
                "把文字颜色改成 #222222"
            );
            Some(session.root.join("button.css"))
        },
    )?;

    // The developer saves the suggested edit in their external editor.
    let before = std::fs::read_to_string(&stylesheet)?;
    assert!(before.contains("color: #dedede"));
    std::fs::write(
        &stylesheet,
        before.replace("color: #dedede", "color: #222222"),
    )?;
    review_fix(run, &saved_id)
}

fn review_fix(run: &mut Scenario, saved_id: &str) -> anyhow::Result<()> {
    let follow_up = "/review 我改了 button.css，帮我检查保存按钮的颜色和测试覆盖";
    run.step(
        "Given a draft asking the review plugin to check the fix",
        |d, _, cx| {
            let session = d.sessions.get_mut(&d.active?)?;
            session
                .composer
                .draft
                .update(cx, |f, cx| f.set(follow_up.into(), cx));
            session.open_model_menu(cx);
            session.model.update(cx, |f, cx| f.set("second".into(), cx));
            d.refocus = true;
            Some(())
        },
    )?;
    run.step(
        "When they switch to another model before sending",
        |d, w, cx| {
            if !d.sessions[&d.active?].model.read(cx).focus.is_focused(w) {
                return None;
            }
            d.key(&key("enter"), w, cx);
            Some(())
        },
    )?;
    run.step(
        "Then the draft can be sent unchanged to the second model",
        |d, _, cx| {
            let session = &d.sessions[&d.active?];
            if !session.idle() {
                return None;
            }
            assert_eq!(session.frame.levels.model, "fixture/second");
            assert_eq!(session.composer.draft.read(cx).text, follow_up);
            assert!(session.can_submit_message(cx));
            d.session_action(d.active?, cx, crate::desktop::Session::send);
            Some(())
        },
    )?;
    run.step(
        "Then the review follows the original answer in the same chat",
        |d, _, _| {
            let session = &d.sessions[&d.active?];
            if !session.idle() {
                return None;
            }
            assert_eq!(session.error(), None);
            let rows = &session.frame.history.blocks;
            let messages = rows
                .iter()
                .filter(|r| matches!(r.kind, BlockKind::User | BlockKind::Assistant))
                .collect::<Vec<_>>();
            if messages.len() < 6 {
                return None;
            }
            assert_eq!(session.frame.levels.session.id.as_deref(), Some(saved_id));
            assert_eq!(
                messages.iter().map(|r| r.body.as_str()).collect::<Vec<_>>(),
                [
                    "保存按钮上的字几乎看不见，是什么原因？",
                    "按钮文字对比度太低",
                    "背景色要保留，文字换成什么颜色？",
                    "把文字颜色改成 #222222",
                    "我改了 button.css，帮我检查保存按钮的颜色和测试覆盖",
                    "button.css 已使用 #222222，建议补充按钮对比度回归测试"
                ]
            );
            assert!(messages[2..].iter().all(|r| r.images.is_empty()));
            assert_eq!(
                messages
                    .iter()
                    .map(|r| r.model.as_deref())
                    .collect::<Vec<_>>(),
                [
                    None,
                    Some("fixture/first"),
                    None,
                    Some("fixture/first"),
                    None,
                    Some("fixture/second")
                ]
            );
            Some(())
        },
    )
}
