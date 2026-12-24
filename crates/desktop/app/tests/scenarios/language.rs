use super::*;
use crate::desktop::{Dropdown, Locale, sessions::Target};

const DRAFT: &str = "帮我核对「保存」的翻译：Save、保存、저장。";

#[gpui::test]
fn switch_interface_languages_without_translating_user_content(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::restart, |run| {
        if restarted() {
            reopen(run)
        } else {
            switch(run)
        }
    });
}

fn check_sidebar(d: &Desktop, cx: &Context<Desktop>, locale: Locale, title: &str) {
    assert_eq!(d.lang, locale);
    assert_eq!(*cx.global::<Locale>(), locale);
    let active = d.active.unwrap();
    let item = d
        .groups(cx)
        .iter()
        .flat_map(|group| &group.sessions)
        .find(|item| matches!(item.target, Target::Live(id) if id == active));
    if d.sessions[&active].saved_id().is_none() {
        assert!(item.is_none());
        assert_eq!(d.lang.get(Key::New), title);
    } else {
        assert_eq!(item.unwrap().title.as_str(), title);
    }
}

fn switch(run: &mut Scenario) -> anyhow::Result<()> {
    fixture_home(".settings-test")?;
    let active = run.step(
        "Given an unsent translation question in the Chinese UI",
        |d, _, cx| {
            let id = d.active?;
            check_sidebar(d, cx, Locale::Zh, "新建会话");
            d.sessions[&id]
                .composer
                .draft
                .update(cx, |field, cx| field.set(DRAFT.into(), cx));
            Some(id)
        },
    )?;
    for (action, locale, title) in [
        (
            "When switching to English for the guide",
            Locale::En,
            "New session",
        ),
        ("When switching to Japanese", Locale::Ja, "新しいセッション"),
        ("When switching to Korean", Locale::Ko, "새 세션"),
    ] {
        // Open Settings → General → Language through the focused window.
        run.app
            .simulate_keystrokes("secondary-, down enter down down down enter");
        run.step(action, |d, _, _| {
            assert_eq!(d.preferences.dropdown, Some(Dropdown::Language));
            assert_eq!(Locale::ALL[d.preferences.cursor?], d.lang);
            Some(())
        })?;
        run.app.simulate_keystrokes("down enter escape escape");
        run.step(
            "Then the sidebar changes immediately and the same draft is ready to edit",
            |d, _, cx| {
                assert!(!d.preferences.open);
                assert_eq!(d.active, Some(active));
                check_sidebar(d, cx, locale, title);
                assert_eq!(d.sessions[&active].composer.draft.read(cx).text, DRAFT);
                Some(())
            },
        )?;
    }
    run.step(
        "When previewing another language but pressing Escape",
        |d, w, cx| {
            d.show_settings(cx);
            d.show_section(Section::General, cx);
            d.open_dropdown(Dropdown::Language, cx);
            d.key(&key("up"), w, cx);
            assert_eq!(Locale::ALL[d.preferences.cursor?], Locale::Ja);
            d.key(&key("escape"), w, cx);
            assert!(d.preferences.dropdown.is_none());
            d.close_settings(cx);
            Some(())
        },
    )?;
    run.step("Then Korean remains selected", |d, _, cx| {
        check_sidebar(d, cx, Locale::Ko, "새 세션");
        assert_eq!(d.sessions[&active].composer.draft.read(cx).text, DRAFT);
        Some(())
    })
}

fn reopen(run: &mut Scenario) -> anyhow::Result<()> {
    run.step(
        "When reopening Oven and returning to a Chinese session",
        |d, _, cx| {
            check_sidebar(d, cx, Locale::Ko, "새 세션");
            let root = d.sessions[&d.active?].root.clone();
            d.open(root, Some("upgrade-fixture".into()), cx);
            Some(())
        },
    )?;
    run.step(
        "Then the UI stays Korean while the original title and messages stay Chinese",
        |d, _, cx| {
            check_sidebar(d, cx, Locale::Ko, "升级前的问题");
            let rows = &d.sessions[&d.active?].frame.history.blocks;
            assert_eq!(rows[0].body, "升级前的问题");
            assert_eq!(rows[1].body, "保留的回答");
            Some(())
        },
    )
}
