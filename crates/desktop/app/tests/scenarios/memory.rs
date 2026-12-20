use super::*;

#[gpui::test]
fn restore_session_memory_and_handoff(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::project, restore);
}

fn restore(run: &mut Scenario) -> anyhow::Result<()> {
    run.step("Given a saved format-2 session", |desktop, _, cx| {
        let active = desktop.active?;
        let chat = desktop.chats.get_mut(&active)?;
        let root = chat.root.clone();
        desktop.open(root, Some("upgrade-fixture".into()), cx);
        Some(())
    })?;
    run.step(
        "When the old messages open in the project",
        |desktop, _, cx| {
            let active = desktop.active?;
            let chat = desktop.chats.get_mut(&active)?;
            let rows = &chat.frame.history.rows;
            assert!(
                (chat.frame.levels.session.id.as_deref() == Some("upgrade-fixture")
                    && rows.len() == 2
                    && rows[0].kind == RowKind::User
                    && rows[0].body == "升级前的问题"
                    && rows[1].kind == RowKind::Assistant
                    && rows[1].body == "保留的回答")
            );
            desktop.show_settings(cx);

            desktop.show_section(Section::Memory, cx);
            Some(())
        },
    )?;
    run.step("Then the notes list has focus", |desktop, w, cx| {
        let active = desktop.active?;
        let chat = desktop.chats.get_mut(&active)?;
        if chat.notes.busy {
            return None;
        }

        assert!(notes_loaded(desktop, active, w, cx));
        // Navigate with the list already cached, then verify the actual
        // viewport on the next frame before resetting the filters.
        desktop.key(&key("up"), w, cx);
        Some(())
    })?;
    run.step(
        "When navigating from the last note to the first",
        |desktop, w, cx| {
            let active = desktop.active?;
            let chat = desktop.chats.get_mut(&active)?;
            if chat
                .notes
                .scroll
                .0
                .borrow()
                .deferred_scroll_to_item
                .is_some()
            {
                return None;
            }
            let expected = chat.notes.rows.len();
            assert!(check_note_list(&mut chat.notes));
            desktop.key(&key("up"), w, cx);
            assert_eq!(
                desktop.chats[&active].notes.results.cursor,
                Some(expected - 1)
            );
            desktop.key(&key("down"), w, cx);
            desktop.key(&key("enter"), w, cx);
            assert_eq!(desktop.chats[&active].notes.selected, Some(0));
            Some(())
        },
    )?;
    run.step("Then the note opens in preview", |desktop, w, cx| {
        let active = desktop.active?;
        let chat = desktop.chats.get_mut(&active)?;
        assert!(!chat.notes.editing);
        assert!(chat.notes.focus().is_none());
        assert!(chat.notes.body.read(cx).text.is_empty());
        desktop.key(&key("enter"), w, cx);
        Some(())
    })?;
    run.step(
        "When editing a note and leaving Memory",
        |desktop, w, cx| {
            let active = desktop.active?;
            let chat = desktop.chats.get_mut(&active)?;
            let body = chat.notes.body.read(cx);
            assert!(desktop.preferences.open);
            assert_eq!(desktop.preferences.section, Some(Section::Memory));
            assert_eq!(chat.panel(), Panel::Chat);
            assert!(body.focus.is_focused(w));
            assert_eq!(body.text.trim(), "保留项目知识");
            chat.notes
                .body
                .update(cx, |f, cx| f.set("未保存的编辑".into(), cx));
            Some(())
        },
    )?;
    click_section(run, Section::General);
    run.step("When returning from General", |desktop, _, _| {
        let active = desktop.active?;
        let chat = desktop.chats.get_mut(&active)?;
        assert!(desktop.preferences.open);
        assert_eq!(desktop.preferences.section, Some(Section::General));
        assert_eq!(chat.panel(), Panel::Chat);
        Some(())
    })?;
    click_section(run, Section::Memory);
    run.step("Then the draft and focus survive", |desktop, w, cx| {
        let active = desktop.active?;
        let chat = desktop.chats.get_mut(&active)?;
        let body = chat.notes.body.read(cx);
        assert!(body.focus.is_focused(w));
        assert_eq!(body.text, "未保存的编辑");
        assert_eq!(desktop.memory_chat(), Some(active));
        desktop.navigate_back(cx);
        let notes = &desktop.chats[&active].notes;
        assert!(!notes.editing);
        assert_eq!(notes.selected, Some(0));
        desktop.key(&key("escape"), w, cx);
        let chat = &desktop.chats[&active];
        assert!(chat.notes.selected.is_none());
        assert_eq!(desktop.memory_chat(), Some(active));
        assert!(!chat.in_settings());
        desktop.navigate_back(cx);
        assert!(desktop.chats[&active].notes.rows.is_empty());
        assert!(desktop.preferences.open);
        assert!(desktop.preferences.section.is_none());
        desktop.close_settings(cx);
        desktop.handoff(active, cx);
        Some(())
    })?;
    run.step(
        "Then handoff creates a fresh draft with the old context",
        |desktop, _, cx| {
            let active = desktop.active?;
            let chat = desktop.chats.get_mut(&active)?;
            let draft = &chat.composer.draft.read(cx).text;
            let valid = chat.frame.levels.session.id.is_none()
                && draft.contains("升级前的问题")
                && draft.contains("保留的回答")
                && draft.contains("upgrade-fixture")
                && chat.frame.history.rows.is_empty()
                && chat.frame.levels.phase.is_idle();
            assert!(valid);
            Some(())
        },
    )?;
    Ok(())
}

fn notes_loaded(desktop: &Desktop, active: ChatId, w: &Window, cx: &Context<Desktop>) -> bool {
    let chat = &desktop.chats[&active];
    let expected = 1;
    let search = chat.notes.search.read(cx);
    desktop.preferences.open
        && desktop.preferences.section == Some(Section::Memory)
        && chat.panel() == Panel::Chat
        && !chat.in_settings()
        && search.focus.is_focused(w)
        && search.bounds().left() >= px(182.)
        && chat.notes.rows.len() == expected
        && chat.notes.rows[0].source.as_deref() == Some("fixture")
}

fn check_note_list(notes: &mut crate::desktop::memory::Notes) -> bool {
    let count = notes.rows.len();
    if count == 0 || notes.results.cursor != Some(count - 1) {
        return false;
    }
    if count > 1 {
        let scroll = notes.scroll.0.borrow();
        let handle = &scroll.base_handle;
        if handle.offset().y >= px(0.) || (handle.offset().y + handle.max_offset().y).abs() > px(1.)
        {
            return false;
        }
    }
    notes.filter(Some(false));
    let empty = notes.results.len(count) == 0;
    notes.filter(None);
    empty
}

fn click_section(run: &mut Scenario, section: Section) {
    let index = Section::available(true)
        .position(|item| item == section)
        .unwrap();
    let selector = match section {
        Section::General => "settings-section-General",
        Section::Memory => "settings-section-Memory",
        _ => unreachable!(),
    };
    run.click_setting(selector, 100., 110. + 46. * index as f32);
}
