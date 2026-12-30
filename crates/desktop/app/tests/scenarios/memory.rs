use super::*;

#[gpui::test]
fn restore_session_memory(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::project, restore);
}

fn restore(run: &mut Scenario) -> anyhow::Result<()> {
    run.step("Given a saved format-2 session", |desktop, _, cx| {
        let active = desktop.active?;
        let session = desktop.sessions.get_mut(&active)?;
        let root = session.root.clone();
        desktop.open(root, Some("upgrade-fixture".into()), cx);
        Some(())
    })?;
    run.step(
        "When the old messages open in the project",
        |desktop, _, cx| {
            let active = desktop.active?;
            let session = desktop.sessions.get_mut(&active)?;
            let rows = &session.frame.history.blocks;
            assert!(
                (session.frame.levels.session.id.as_deref() == Some("upgrade-fixture")
                    && rows.len() == 2
                    && rows[0].kind == BlockKind::User
                    && rows[0].body == "升级前的问题"
                    && rows[1].kind == BlockKind::Assistant
                    && rows[1].body == "保留的回答")
            );
            assert_eq!(
                session.frame.levels.permissions.settings.profile,
                oven_app::PermissionProfile::Workspace
            );
            desktop.show_settings(cx);

            desktop.show_section(Section::Memory, cx);
            Some(())
        },
    )?;
    run.step("Workspace omits saved memory", |desktop, _, cx| {
        let active = desktop.active?;
        let session = desktop.sessions.get_mut(&active)?;
        // Wait for the initial permissions update before substituting the
        // legacy permission profile used only by this editor fixture.
        if session.notes.busy || !session.frame.levels.permissions.sandbox_probed {
            return None;
        }

        assert!(session.notes.rows.is_empty() && session.notes.error.is_some());
        // Exercise the old editor only after checking the real restored session.
        session.frame.levels.permissions.settings.profile = oven_app::PermissionProfile::Legacy;
        desktop.reload_notes(cx);
        Some(())
    })?;
    run.step(
        "Legacy note editor still handles old drafts",
        |desktop, w, cx| {
            let active = desktop.active?;
            if desktop.sessions[&active].notes.busy {
                return None;
            }
            assert!(notes_loaded(desktop, active, w, cx));
            desktop.sessions[&active]
                .notes
                .search
                .update(cx, |f, cx| f.set("missing".into(), cx));
            Some(())
        },
    )?;
    run.step(
        "Escape clears the search before leaving memory",
        |desktop, w, cx| {
            let active = desktop.active?;
            let n = &desktop.sessions[&active].notes;
            assert_eq!(n.results.len(n.rows.len()), 0);
            desktop.key(&key("escape"), w, cx);
            assert!(notes_loaded(desktop, active, w, cx));
            assert!(
                desktop.sessions[&active]
                    .notes
                    .search
                    .read(cx)
                    .text
                    .is_empty()
            );
            Some(())
        },
    )?;
    run.step("The full list is available again", |desktop, w, cx| {
        let active = desktop.active?;
        let n = &desktop.sessions[&active].notes;
        assert_eq!(n.results.len(n.rows.len()), 1);
        // Navigate with the list already cached, then verify the actual
        // viewport on the next frame before resetting the filters.
        desktop.key(&key("up"), w, cx);
        Some(())
    })?;
    run.step(
        "When navigating from the last note to the first",
        |desktop, w, cx| {
            let active = desktop.active?;
            let session = desktop.sessions.get_mut(&active)?;
            if session
                .notes
                .scroll
                .0
                .borrow()
                .deferred_scroll_to_item
                .is_some()
            {
                return None;
            }
            let expected = session.notes.rows.len();
            assert!(check_note_list(&mut session.notes));
            desktop.key(&key("up"), w, cx);
            assert_eq!(
                desktop.sessions[&active].notes.results.cursor,
                Some(expected - 1)
            );
            desktop.key(&key("down"), w, cx);
            desktop.key(&key("enter"), w, cx);
            assert_eq!(desktop.sessions[&active].notes.selected, Some(0));
            Some(())
        },
    )?;
    run.step("Then the note opens in preview", |desktop, w, cx| {
        let active = desktop.active?;
        let session = desktop.sessions.get_mut(&active)?;
        assert!(!session.notes.editing);
        assert!(session.notes.focus().is_none());
        assert!(session.notes.body.read(cx).text.is_empty());
        desktop.key(&key("enter"), w, cx);
        Some(())
    })?;
    run.step(
        "When editing a note and leaving Memory",
        |desktop, w, cx| {
            let active = desktop.active?;
            let session = desktop.sessions.get_mut(&active)?;
            let body = session.notes.body.read(cx);
            assert!(desktop.preferences.open);
            assert_eq!(desktop.preferences.section, Some(Section::Memory));
            assert_eq!(session.panel(), Panel::Session);
            assert!(body.focus.is_focused(w));
            assert_eq!(body.text.trim(), "保留项目知识");
            session
                .notes
                .body
                .update(cx, |f, cx| f.set("未保存的编辑".into(), cx));
            Some(())
        },
    )?;
    restore_note_draft(run)
}

fn restore_note_draft(run: &mut Scenario) -> anyhow::Result<()> {
    // A section change from the app menu can still interrupt a modal draft.
    run.step(
        "When switching sections programmatically",
        |desktop, _, cx| {
            desktop.show_section(Section::General, cx);
            Some(())
        },
    )?;
    run.step("When returning from General", |desktop, _, _| {
        let active = desktop.active?;
        let session = desktop.sessions.get_mut(&active)?;
        assert!(desktop.preferences.open);
        assert_eq!(desktop.preferences.section, Some(Section::General));
        assert_eq!(session.panel(), Panel::Session);
        Some(())
    })?;
    #[cfg(debug_assertions)]
    run.click_setting("settings-section-Memory");
    #[cfg(not(debug_assertions))]
    run.step("When selecting Memory", |desktop, _, cx| {
        let result = desktop
            .settings_results(cx)
            .into_iter()
            .find(|r| r.section == Section::Memory)?;
        desktop.select_setting(result, cx);
        Some(())
    })?;
    run.step("Then the draft and focus survive", |desktop, w, cx| {
        let active = desktop.active?;
        let session = desktop.sessions.get_mut(&active)?;
        let body = session.notes.body.read(cx);
        assert!(body.focus.is_focused(w));
        assert_eq!(body.text, "未保存的编辑");
        assert_eq!(desktop.memory_session(), Some(active));
        desktop.navigate_back(cx);
        let notes = &desktop.sessions[&active].notes;
        assert!(!notes.editing);
        assert_eq!(notes.selected, Some(0));
        desktop.key(&key("escape"), w, cx);
        let session = &desktop.sessions[&active];
        assert!(session.notes.selected.is_none());
        assert_eq!(desktop.memory_session(), Some(active));
        assert!(!session.in_settings());
        desktop.navigate_back(cx);
        assert!(desktop.sessions[&active].notes.rows.is_empty());
        assert!(desktop.preferences.open);
        assert!(desktop.preferences.section.is_none());
        desktop.close_settings(cx);
        Some(())
    })?;
    Ok(())
}

fn notes_loaded(
    desktop: &Desktop,
    active: LocalSessionId,
    w: &Window,
    cx: &Context<Desktop>,
) -> bool {
    let session = &desktop.sessions[&active];
    let expected = 1;
    let search = session.notes.search.read(cx);
    desktop.preferences.open
        && desktop.preferences.section == Some(Section::Memory)
        && session.panel() == Panel::Session
        && !session.in_settings()
        && search.focus.is_focused(w)
        && search.bounds().left() >= px(182.)
        && session.notes.rows.len() == expected
        && session.notes.rows[0].source.as_deref() == Some("fixture")
}

fn check_note_list(notes: &mut crate::desktop::preferences::memory::Notes) -> bool {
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
