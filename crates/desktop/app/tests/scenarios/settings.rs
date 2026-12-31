use super::*;

use crate::desktop::Dropdown;
#[cfg(debug_assertions)]
use crate::desktop::skills::SkillControl;

#[cfg(debug_assertions)]
fn drag_divider(app: &mut VisualTestContext, handle: &'static str, delta: f32) {
    app.update(|w, cx| w.simulate_next_frame(cx));
    let start = app.debug_bounds(handle).expect(handle).center();
    let end = start + gpui::point(px(delta), px(0.));
    let button = gpui::MouseButton::Left;
    app.simulate_mouse_down(start, button, Default::default());
    app.simulate_mouse_move(end, button, Default::default());
    app.simulate_mouse_up(end, button, Default::default());
}

#[cfg(debug_assertions)]
fn double_click_divider(app: &mut VisualTestContext, handle: &'static str) {
    let bounds = app.debug_bounds(handle).expect(handle);
    let position = bounds.center();
    app.simulate_click(position, Default::default());
    assert_eq!(app.debug_bounds(handle), Some(bounds));
    app.simulate_event(gpui::MouseDownEvent {
        position,
        button: gpui::MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    app.simulate_mouse_up(position, gpui::MouseButton::Left, Default::default());
    assert!(app.debug_bounds(handle).is_some());
}

#[cfg(debug_assertions)]
fn session_width(app: &mut VisualTestContext) -> gpui::Pixels {
    let left = app.debug_bounds("session-left").unwrap().left();
    let right = app.debug_bounds("session-right").unwrap().right();
    right - left
}

// These tests inject local history. Wait for the initial server snapshot
// update so a late sandbox result cannot replace that fixture mid-drag.
#[cfg(debug_assertions)]
fn layout_conversation(d: &mut Desktop, cx: &mut Context<Desktop>) -> Option<()> {
    let session = d.sessions.get_mut(&d.active?)?;
    if !session.frame.levels.permissions.sandbox_probed {
        return None;
    }
    stability::conversation(session, "Review", cx);
    Some(())
}

#[cfg(debug_assertions)]
#[gpui::test]
fn double_click_restores_each_panel_default_across_restart(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::restart, |run| {
        run.step("Open workspace", |d, _, cx| {
            cx.set_reduce_motion(true);
            layout_conversation(d, cx)
        })?;
        let app = &mut run.app;
        app.simulate_resize(gpui::size(px(1800.), px(900.)));
        if !restarted() {
            let toggle = app.debug_bounds("toggle-workbench").unwrap();
            app.simulate_click(toggle.center(), Default::default());
            drag_divider(app, "resize-sidebar", 60.);
            drag_divider(app, "resize-workbench", -72.);
            for (handle, delta) in [("session-left", 50.), ("session-right", -50.)] {
                drag_divider(app, handle, delta);
                assert_eq!(session_width(app), px(crate::ui::CONTENT - 100.));
                double_click_divider(app, handle);
                assert_eq!(session_width(app), px(crate::ui::CONTENT));
            }
            for (handle, panel, width) in [
                ("resize-sidebar", "sidebar", 320.),
                ("resize-workbench", "workbench", 472.),
            ] {
                assert_eq!(app.debug_bounds(panel).unwrap().size.width, px(width));
                double_click_divider(app, handle);
            }
        }
        assert_eq!(app.debug_bounds("sidebar").unwrap().size.width, px(260.));
        assert_eq!(app.debug_bounds("workbench").unwrap().size.width, px(400.));
        assert_eq!(session_width(app), px(crate::ui::CONTENT));
        app.simulate_resize(gpui::size(px(1100.), px(760.)));
        assert_eq!(app.debug_bounds("sidebar").unwrap().size.width, px(231.));
        Ok(())
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn panel_layout_survives_restart_and_window_resize(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::restart, |run| {
        run.step("Initial panel state", |d, _, cx| {
            cx.set_reduce_motion(true);
            let dock = &d.sessions[&d.active?].dock;
            assert_eq!(d.sidebar.open, !restarted());
            assert_eq!(dock.open, restarted());
            assert!(!dock.maximized && dock.tabs.is_empty());
            layout_conversation(d, cx)
        })?;
        run.app.simulate_resize(gpui::size(px(1800.), px(900.)));
        if !restarted() {
            run.app.update(|w, cx| w.simulate_next_frame(cx));
            let toggle = run.app.debug_bounds("toggle-workbench").unwrap();
            run.app.simulate_click(toggle.center(), Default::default());
            for (handle, delta) in [
                ("resize-sidebar", 60.),
                ("resize-workbench", -72.),
                ("session-right", -50.),
            ] {
                drag_divider(&mut run.app, handle, delta);
            }
            let toggle = run.app.debug_bounds("toggle-sidebar").unwrap();
            run.app.simulate_click(toggle.center(), Default::default());
        }
        run.step("Preferred widths on a wide window", |d, _, cx| {
            let layout = cx.global::<crate::runtime::preferences::Layout>();
            assert_eq!(layout.sidebar_width, Some(320.));
            assert_eq!(layout.workbench_width, 472.);
            assert_eq!(layout.session_width, crate::ui::CONTENT - 100.);
            assert_eq!(d.sessions[&d.active?].dock.width, px(472.));
            Some(())
        })?;
        assert!(run.app.debug_bounds("sidebar").is_none());
        assert_eq!(
            run.app.debug_bounds("workbench").unwrap().size.width,
            px(472.)
        );
        assert_eq!(session_width(&mut run.app), px(crate::ui::CONTENT - 100.));
        if !restarted() {
            let max = run.app.debug_bounds("workbench-max").unwrap().center();
            run.app.simulate_click(max, Default::default());
            run.step("Maximize only for this chat", |d, _, _| {
                assert!(d.sessions[&d.active?].dock.maximized);
                Some(())
            })?;
        }
        Ok(())
    });
}

#[gpui::test]
fn default_mode_applies_to_new_sessions_after_restart(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::restart, |run| {
        if restarted() {
            after_restart(run)
        } else {
            default_mode(run)
        }
    });
}

#[gpui::test]
fn settings_and_extensions(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::project, preferences);
}

#[cfg(debug_assertions)]
#[gpui::test]
fn sidebar_skills_opens_the_local_catalog_and_restores_the_draft(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::project, |run| {
        let session = run.step("Open the conversation", |d, _, _| d.active)?;
        run.app.simulate_input("未发送的草稿");
        run.click_setting("skills-nav");
        run.step(
            "Load local skills without opening the marketplace",
            |d, _, _| {
                assert!(!d.in_settings());
                assert!(d.preferences.extension.is_none());
                let skills = d.skills.as_ref()?;
                if skills.busy {
                    return None;
                }
                assert!(skills.status.is_none() && skills.market.is_none());
                assert!(!d.showing_workspace());
                Some(())
            },
        )?;
        for selector in [
            "skills-page",
            "skills-nav",
            "workspaces-title",
            "skill-market",
        ] {
            assert!(run.app.debug_bounds(selector).is_some(), "{selector}");
        }
        for selector in [
            "settings-page",
            "settings-search",
            "settings-header",
            "composer",
        ] {
            assert!(run.app.debug_bounds(selector).is_none(), "{selector}");
        }
        let market_bounds = run.app.debug_bounds("skill-market");
        run.app.simulate_keystrokes("tab");
        run.step("Focus the marketplace button", |d, _, _| {
            let skills = d.skills.as_ref()?;
            assert_eq!(skills.cursor, Some(SkillControl::Market));
            assert!(skills.market.is_none());
            Some(())
        })?;
        assert_eq!(run.app.debug_bounds("skill-market"), market_bounds);
        run.app.simulate_keystrokes("tab enter");
        run.step("Start creating a skill", |d, w, cx| {
            let form = d.skills.as_ref()?.form.as_ref()?;
            assert!(form[0].read(cx).focus.is_focused(w));
            Some(())
        })?;
        run.click_setting("skill-save");
        run.step("An incomplete skill stays editable", |d, w, cx| {
            let page = d.skills.as_ref()?;
            if page.busy {
                return None;
            }
            assert_eq!(page.status, Some(Key::BadSkill));
            assert!(page.form.as_ref()?[0].read(cx).focus.is_focused(w));
            Some(())
        })?;
        run.app.simulate_input("local-review");
        run.app.simulate_keystrokes("tab");
        run.app.simulate_input("本地审查");
        run.app.simulate_keystrokes("tab");
        run.app.simulate_input("先运行测试。");
        run.app.simulate_keystrokes("secondary-s");
        let home = fixture_home(".settings-test")?;
        let file = home.join(".oven/skills/local-review/SKILL.md");
        run.step("The saved skill appears on the same page", |d, _, _| {
            let page = d.skills.as_ref()?;
            if page.busy {
                return None;
            }
            assert!(page.form.is_none() && !d.in_settings());
            assert_eq!(page.rows, [("local-review".to_owned(), file.clone())]);
            Some(())
        })?;
        assert!(std::fs::read_to_string(&file)?.contains("先运行测试。"));
        assert!(run.app.debug_bounds("skill-row-0").is_some());
        run.click_setting("skills-back");
        run.step("Return to the same draft", |d, w, cx| {
            assert_eq!(d.active, Some(session));
            let draft = d.sessions[&session].composer.draft.read(cx);
            assert_eq!(draft.text, "未发送的草稿");
            assert!(draft.focus.is_focused(w));
            Some(())
        })
    });
}

fn check_config_draft(desktop: &mut Desktop, cx: &mut Context<Desktop>) -> bool {
    let Some(form) = &desktop.preferences.config else {
        return false;
    };
    let field = form.fields[0].clone();
    let original = field.read(cx).text.clone();
    field.update(cx, |f, cx| f.set("42".into(), cx));
    desktop.show_section(Section::General, cx);
    desktop.show_section(Section::Config, cx);
    let kept = !desktop.preferences.busy
        && desktop
            .preferences
            .config
            .as_ref()
            .is_some_and(|form| form.fields[0] == field && field.read(cx).text == "42");
    field.update(cx, |f, cx| f.set(original, cx));
    kept
}

fn preferences(run: &mut Scenario) -> anyhow::Result<()> {
    fixture_home(".settings-test")?;
    run.step("Given a project with default settings", |desktop, _, cx| {
        desktop.show_settings(cx);
        Some(())
    })?;
    run.step("When opening General", |desktop, w, cx| {
        assert!(desktop.preferences.open);
        assert!(desktop.preferences.section.is_none());
        assert!(desktop.preferences.config.is_none());
        assert!(!desktop.preferences.busy);
        desktop.key(&key("down"), w, cx);
        desktop.key(&key("enter"), w, cx);
        Some(())
    })?;
    run.step("When opening the default mode picker", |desktop, w, cx| {
        assert_eq!(desktop.preferences.section, Some(Section::General));
        desktop.key(&key("down"), w, cx);
        desktop.key(&key("enter"), w, cx);
        Some(())
    })?;
    run.step("When choosing Agent", |desktop, _, _| {
        assert_eq!(desktop.preferences.dropdown, Some(Dropdown::Mode));
        Some(())
    })?;
    #[cfg(debug_assertions)]
    {
        let agent = run
            .app
            .debug_bounds("settings-choice-1")
            .expect("Agent mode");
        if oven_app::PTC_SUPPORTED {
            let ptc = run.app.debug_bounds("settings-choice-2").expect("PTC mode");
            assert!(agent.bottom() <= ptc.top());
            assert!(run.app.debug_bounds("settings-choice-3").is_none());
        }
        run.app.simulate_click(agent.center(), Default::default());
    }
    #[cfg(not(debug_assertions))]
    run.app.simulate_keystrokes("down enter");
    run.step(
        "Then the default changes and can be reset",
        |desktop, w, cx| {
            assert!(desktop.preferences.dropdown.is_none());
            assert_eq!(
                cx.global::<crate::runtime::preferences::General>().mode,
                Some(AgentMode::Agent)
            );
            desktop.key(&key("enter"), w, cx);
            desktop.key(&key("up"), w, cx);
            desktop.key(&key("enter"), w, cx);
            assert_eq!(
                cx.global::<crate::runtime::preferences::General>().mode,
                None
            );
            desktop.key(&key("down"), w, cx);
            desktop.key(&key("down"), w, cx);
            desktop.key(&key("enter"), w, cx);
            Some(())
        },
    )?;
    run.step("When navigating language choices", |desktop, w, cx| {
        assert_eq!(desktop.preferences.dropdown, Some(Dropdown::Language));
        desktop.key(&key("down"), w, cx);
        desktop.key(&key("up"), w, cx);
        assert!(
            desktop
                .preferences
                .cursor
                .map(|i| crate::desktop::Locale::ALL[i])
                == Some(desktop.lang)
        );
        desktop.key(&key("enter"), w, cx);
        assert!(desktop.preferences.dropdown.is_none());
        desktop.key(&key("escape"), w, cx);
        desktop.key(&key("down"), w, cx);
        desktop.key(&key("down"), w, cx);
        desktop.key(&key("down"), w, cx);
        desktop.key(&key("enter"), w, cx);
        Some(())
    })?;
    run.step(
        "Then config edits survive section changes",
        |desktop, _, cx| {
            if desktop.preferences.busy {
                return None;
            }
            assert_eq!(desktop.preferences.section, Some(Section::Config));
            assert!(check_config_draft(desktop, cx));
            Some(())
        },
    )?;
    run.step("Edit the auto-compaction threshold", |desktop, w, cx| {
        desktop.key(&key("shift-tab"), w, cx);
        let field = desktop.preferences.config.as_ref()?.fields[3].clone();
        assert!(field.read(cx).focus.is_focused(w));
        assert_eq!(field.read(cx).text, "80");
        field.update(cx, |f, cx| f.set("101".into(), cx));
        desktop.key(&key("enter"), w, cx);
        assert_eq!(desktop.preferences.status, Some(Key::BadCompactThreshold));
        field.update(cx, |f, cx| f.set("90".into(), cx));
        desktop.key(&key("enter"), w, cx);
        Some(())
    })?;
    run.step(
        "Then the threshold is saved to the user config",
        |desktop, w, cx| {
            if desktop.preferences.busy {
                return None;
            }
            assert_eq!(desktop.preferences.status, Some(Key::ConfigSaved));
            assert_eq!(crate::runtime::settings::load().unwrap().inputs()[3], "90");
            desktop.key(&key("escape"), w, cx);
            for _ in 0..2 {
                desktop.key(&key("tab"), w, cx);
            }
            desktop.key(&key("enter"), w, cx);
            Some(())
        },
    )?;
    run.step("When navigating past Plugins", |desktop, w, cx| {
        assert_eq!(desktop.preferences.section, Some(Section::Plugins));
        desktop.key(&key("escape"), w, cx);
        desktop.key(&key("down"), w, cx);
        desktop.key(&key("enter"), w, cx);
        Some(())
    })?;
    if cfg!(any(target_os = "macos", windows)) {
        run.step("Then Browser follows Plugins", |desktop, w, cx| {
            assert_eq!(desktop.preferences.section, Some(Section::Browser));
            desktop.key(&key("escape"), w, cx);
            desktop.key(&key("down"), w, cx);
            desktop.key(&key("enter"), w, cx);
            Some(())
        })?;
    }
    extensions(run)
}

fn extensions(run: &mut Scenario) -> anyhow::Result<()> {
    run.step("Given a loaded MCP catalog", |desktop, _, cx| {
        assert_eq!(desktop.preferences.section, Some(Section::Mcp));
        let ext = desktop.preferences.extension.as_ref()?;
        if ext.busy {
            return None;
        }
        assert!(ext.status.is_none());
        desktop.edit_server(None, cx);
        Some(())
    })?;
    run.step(
        "When switching from local to remote MCP",
        |desktop, w, cx| {
            let ext = desktop.preferences.extension.as_ref()?;
            assert!(!ext.server.as_ref()?.remote);
            assert!(ext.fields[0].read(cx).focus.is_focused(w));
            desktop.key(&key("tab"), w, cx);
            assert!(
                desktop.preferences.extension.as_ref()?.fields[1]
                    .read(cx)
                    .focus
                    .is_focused(w)
            );
            Some(())
        },
    )?;
    #[cfg(debug_assertions)]
    let local_height = {
        run.app.simulate_resize(gpui::size(px(1280.), px(1000.)));
        run.app.update(|w, cx| w.simulate_next_frame(cx));
        run.app.debug_bounds("settings-dialog").unwrap().size.height
    };
    #[cfg(debug_assertions)]
    run.click_setting("mcp-remote");
    #[cfg(not(debug_assertions))]
    {
        // The remote half of the transport switch sits above the server name.
        let name = run.step("Locate the MCP transport switch", |desktop, _, cx| {
            Some(
                desktop.preferences.extension.as_ref()?.fields[0]
                    .read(cx)
                    .bounds(),
            )
        })?;
        let remote = gpui::point(name.left() + name.size.width * 0.75, name.top() - px(63.));
        run.app.simulate_click(remote, Default::default());
    }
    #[cfg(debug_assertions)]
    {
        run.app.update(|w, cx| w.simulate_next_frame(cx));
        let remote = run.app.debug_bounds("settings-dialog").unwrap();
        assert!(remote.size.width < px(640.), "remote {:?}", remote.size);
        assert!(
            run.app
                .debug_bounds("mcp-remote")
                .unwrap()
                .is_contained_within(&remote)
        );
        assert!(
            remote.size.height < local_height && local_height < px(850.),
            "remote {:?}, local {:?}",
            remote.size.height,
            local_height
        );
        run.app.simulate_resize(crate::minimum_size());
    }
    run.step("Then Tab focuses the URL field", |desktop, w, cx| {
        let ext = desktop.preferences.extension.as_ref()?;
        assert!(ext.server.as_ref()?.remote);
        desktop.key(&key("tab"), w, cx);
        assert!(
            desktop.preferences.extension.as_ref()?.fields[3]
                .read(cx)
                .focus
                .is_focused(w)
        );
        Some(())
    })?;
    run.step("Then an unnamed server is rejected", |desktop, w, cx| {
        desktop.save_extension(cx);
        assert_eq!(
            desktop.preferences.extension.as_ref()?.status,
            Some(Key::McpBadName)
        );
        desktop.key(&key("escape"), w, cx);
        desktop.edit_extension(true, cx);
        Some(())
    })?;
    run.step("Then the editor receives focus", |desktop, w, cx| {
        let ext = desktop.preferences.extension.as_ref()?;
        assert!(ext.editing);
        assert!(ext.fields[0].read(cx).focus.is_focused(w));
        desktop.key(&key("escape"), w, cx);
        desktop.key(&key("escape"), w, cx);
        desktop.close_settings(cx);
        Some(())
    })
}

fn preferred_mode() -> AgentMode {
    if oven_app::PTC_SUPPORTED {
        AgentMode::Ptc
    } else {
        AgentMode::Agent
    }
}

fn default_mode(run: &mut Scenario) -> anyhow::Result<()> {
    fixture_home(".settings-test")?;
    run.step(
        "Given a user who wants to set a default mode",
        |d, _, cx| {
            assert_eq!(
                cx.global::<crate::runtime::preferences::General>().mode,
                None
            );
            d.show_settings(cx);
            d.show_section(Section::General, cx);
            d.open_dropdown(Dropdown::Mode, cx);
            Some(())
        },
    )?;
    run.step(
        "When they select a default mode and close settings",
        |d, w, cx| {
            if oven_app::PTC_SUPPORTED {
                d.key(&key("down"), w, cx);
            }
            d.key(&key("down"), w, cx);
            d.key(&key("enter"), w, cx);
            assert!(d.preferences.dropdown.is_none());
            d.close_settings(cx);
            Some(())
        },
    )?;
    run.step("Then the selected mode is saved", |_, _, cx| {
        assert_eq!(
            cx.global::<crate::runtime::preferences::General>().mode,
            Some(preferred_mode())
        );
        Some(())
    })
}

fn after_restart(run: &mut Scenario) -> anyhow::Result<()> {
    run.step(
        "Then a fresh chat starts in the selected mode after restarting Oven",
        |d, _, cx| {
            let session = &d.sessions[&d.active?];
            if !session.idle() {
                return None;
            }
            assert_eq!(
                cx.global::<crate::runtime::preferences::General>().mode,
                Some(preferred_mode())
            );
            assert!(session.show_empty_session());
            assert_eq!(session.frame.levels.mode, preferred_mode());
            Some(())
        },
    )
}

#[cfg(debug_assertions)]
#[gpui::test]
fn shortcut_editor_saves_and_reloads_without_triggering_recorded_actions(cx: &mut TestAppContext) {
    use crate::desktop::commands::{self, bindings};
    use oven_app::keybindings::{self, Client, Keymap, Shortcut};
    isolated(cx, module_path!(), common::restart, |run| {
        let path = keybindings::path().unwrap();
        run.step("Open the shortcuts page", |d, _, cx| {
            commands::install(cx);
            d.show_settings(cx);
            d.show_section(Section::Keybindings, cx);
            Some(())
        })?;
        if !restarted() {
            assert!(!path.exists());
            run.click_setting("bind-app.settings-0");
            run.app.simulate_keystrokes("secondary-w");
            run.step("Recording close must keep the window open", |d, _, _| {
                let e = d.preferences.shortcuts.as_ref().unwrap();
                assert_eq!(e.change.as_ref().unwrap().conflict, Some(Shortcut::Close));
                Some(())
            })?;
            run.app.simulate_keystrokes("escape");
            assert!(!path.exists());
            run.click_setting("bind-app.settings-0");
            run.app.simulate_keystrokes("f6");
            run.click_setting("save-key");
            run.step("The new binding is applied after saving", |d, _, cx| {
                let e = d.preferences.shortcuts.as_ref().unwrap();
                if e.busy {
                    return None;
                }
                assert_eq!(e.status, Some(Key::ShortcutSaved));
                assert_eq!(bindings::current(cx).primary(Shortcut::Settings), "F6");
                Some(())
            })?;
        }
        assert_eq!(
            Keymap::load(Client::Desktop)
                .unwrap()
                .primary(Shortcut::Settings),
            "F6"
        );
        run.step("Close settings", |d, _, cx| {
            d.close_settings(cx);
            Some(())
        })?;
        run.app.simulate_keystrokes("secondary-,");
        run.step("Original shortcut is no longer bound", |d, _, _| {
            assert!(!d.preferences.open);
            Some(())
        })?;
        run.app.simulate_keystrokes("f6");
        run.step("New shortcut works", |d, _, _| {
            assert!(d.preferences.open);
            Some(())
        })?;
        Ok(())
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn shortcut_search_restores_focus_after_recording(cx: &mut TestAppContext) {
    isolated(cx, module_path!(), common::project, |run| {
        run.step("Open shortcuts", |d, _, cx| {
            d.show_settings(cx);
            d.show_section(Section::Keybindings, cx);
            Some(())
        })?;
        run.app.update(|w, cx| w.simulate_next_frame(cx));
        run.app.simulate_input("work");
        run.app.simulate_keystrokes("shift-tab");
        let mut selected = None;
        run.step("Reverse navigation selects the last match", |d, _, cx| {
            let e = d.preferences.shortcuts.as_ref()?;
            assert_eq!(e.search.read(cx).text, "work");
            selected = e.selected;
            assert!(selected.is_some());
            assert_eq!(selected, e.rows(d.lang, cx).last().copied());
            Some(())
        })?;
        for keys in ["enter", "enter f6"] {
            run.app.simulate_keystrokes(keys);
            run.step("Dialog owns keyboard input", |d, w, cx| {
                let e = d.preferences.shortcuts.as_ref()?;
                assert!(e.dialog_open());
                assert!(!e.search.read(cx).focus.is_focused(w));
                Some(())
            })?;
            run.app.simulate_keystrokes("escape");
            run.app.update(|w, cx| w.simulate_next_frame(cx));
            run.step("Return to the same result and search field", |d, w, cx| {
                let e = d.preferences.shortcuts.as_ref()?;
                assert!(!e.dialog_open());
                assert!(e.search.read(cx).focus.is_focused(w));
                assert_eq!(e.selected, selected);
                Some(())
            })?;
        }
        run.app.simulate_input("b");
        run.step("Continue typing without clicking", |d, _, cx| {
            assert_eq!(
                d.preferences.shortcuts.as_ref()?.search.read(cx).text,
                "workb"
            );
            Some(())
        })?;
        run.app.simulate_keystrokes("escape");
        run.step("Clear filter before leaving shortcuts", |d, w, cx| {
            let field = d.preferences.shortcuts.as_ref()?.search.read(cx);
            assert_eq!(d.preferences.section, Some(Section::Keybindings));
            assert!(field.focus.is_focused(w) && field.text.is_empty());
            Some(())
        })
    })
}

#[cfg(debug_assertions)]
#[gpui::test]
fn add_shortcut_dialog_can_cancel_retry_and_save_an_alternate_key(cx: &mut TestAppContext) {
    use oven_app::keybindings::{self, Client, Keymap, Shortcut};
    isolated(cx, module_path!(), common::project, |run| {
        let path = keybindings::path().unwrap();
        run.step("Open shortcut settings", |d, _, cx| {
            d.show_settings(cx);
            d.show_section(Section::Keybindings, cx);
            Some(())
        })?;
        run.app.update(|w, cx| w.simulate_next_frame(cx));
        let add = run.app.debug_bounds("add-app.settings").unwrap();
        run.click_setting("add-app.settings");
        run.app.update(|w, cx| w.simulate_next_frame(cx));
        let dialog = run.app.debug_bounds("settings-dialog").unwrap();
        assert!(dialog.contains(&run.app.debug_bounds("cancel-key").unwrap().center()));
        let body = run.app.debug_bounds("shortcut-dialog-body").unwrap();
        assert!(dialog.contains(&body.center()) && body.size.height > px(60.));
        assert_eq!(run.app.debug_bounds("add-app.settings"), Some(add));
        run.app.simulate_keystrokes("a");
        run.step("Invalid keys keep recording in the dialog", |d, _, _| {
            let editor = d.preferences.shortcuts.as_ref()?;
            assert!(editor.capture.is_some());
            assert_eq!(editor.status, Some(Key::ShortcutInvalid));
            Some(())
        })?;
        run.click_setting("settings-close");
        run.step("Close only the shortcut dialog", |d, _, _| {
            assert_eq!(d.preferences.section, Some(Section::Keybindings));
            assert!(!d.preferences.shortcuts.as_ref()?.dialog_open());
            Some(())
        })?;
        run.click_setting("add-app.settings");
        run.app.simulate_keystrokes("f6");
        run.click_setting("record-again");
        run.app.simulate_keystrokes("f7");
        run.app.update(|w, cx| w.simulate_next_frame(cx));
        let dialog = run.app.debug_bounds("settings-dialog").unwrap();
        assert!(dialog.contains(&run.app.debug_bounds("save-key").unwrap().center()));
        let body = run.app.debug_bounds("shortcut-dialog-body").unwrap();
        assert!(dialog.contains(&body.center()) && body.size.height > px(60.));
        assert!(!path.exists());
        run.click_setting("save-key");
        run.step("Saving closes the dialog", |d, _, _| {
            let editor = d.preferences.shortcuts.as_ref()?;
            (!editor.dialog_open()).then_some(())
        })?;
        let saved = Keymap::load(Client::Desktop).unwrap();
        let original = Keymap::defaults(Client::Desktop);
        assert_eq!(
            saved.primary(Shortcut::Settings),
            original.primary(Shortcut::Settings)
        );
        let keys = saved.keys(Shortcut::Settings);
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[1].label(), "F7");
        Ok(())
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn editing_tui_shortcuts_preserves_desktop_overrides(cx: &mut TestAppContext) {
    use oven_app::keybindings::{self, Client, Keymap, Shortcut};
    isolated(cx, module_path!(), common::project, |run| {
        let path = keybindings::path().unwrap();
        std::fs::write(&path, "# keep this\n[desktop]\n\"view.usage\"=[]\n")?;
        run.step("Open shortcut settings", |d, _, cx| {
            d.show_settings(cx);
            d.show_section(Section::Keybindings, cx);
            Some(())
        })?;
        run.click_setting("shortcuts-tui");
        run.click_setting("bind-mode.next-0");
        run.app.simulate_keystrokes("f7");
        run.click_setting("save-key");
        for (button, expected) in [
            (None, "F7"),
            (Some("undo-keys"), "Shift+Tab"),
            (Some("undo-keys"), "F7"),
            (Some("reset-keys"), "Shift+Tab"),
        ] {
            if let Some(button) = button {
                run.click_setting(button);
                if button == "reset-keys" {
                    run.click_setting("save-key");
                }
            }
            run.step("Only TUI mode changes", |d, _, cx| {
                let editor = d.preferences.shortcuts.as_ref()?;
                if editor.busy {
                    return None;
                }
                assert_eq!(editor.status, Some(Key::ShortcutSaved));
                assert_eq!(editor.map.primary(Shortcut::Mode), expected);
                assert!(
                    crate::desktop::commands::bindings::current(cx)
                        .keys(Shortcut::Usage)
                        .is_empty()
                );
                Some(())
            })?;
            assert_eq!(
                Keymap::load(Client::Tui).unwrap().primary(Shortcut::Mode),
                expected
            );
        }
        let text = std::fs::read_to_string(path)?;
        assert!(
            text.contains("# keep this")
                && text.contains("view.usage")
                && !text.contains("mode.next")
        );
        Ok(())
    });
}

#[gpui::test]
fn storage_cleanup_confirms_then_refreshes_the_report(cx: &mut TestAppContext) {
    use std::fs;
    isolated(cx, module_path!(), common::project, |run| {
        run.app.simulate_accessibility_activation();
        let home = fixture_home(".settings-test")?.join(".oven");
        let logs = home.join("logs");
        fs::create_dir_all(&logs)?;
        let backup = logs.join("oven.log.1");
        let lang = run.step("Open disk usage", |d, _, cx| {
            d.show_settings(cx);
            d.show_section(Section::Storage, cx);
            Some(d.lang)
        })?;
        run.step("Check the initial scan", |d, w, _| {
            let state = &d.preferences.storage;
            state.report.as_ref()?;
            assert!(w.is_a11y_active());
            assert!(!state.enabled(1));
            Some(())
        })?;
        fs::write(&backup, b"old")?;
        run.step("Refresh the chart", |d, w, cx| {
            d.activate_storage(0, w, cx);
            Some(())
        })?;
        run.step("Preview cleanup", |d, w, cx| {
            let state = &d.preferences.storage;
            if state.pending.is_some() {
                return None;
            }
            assert!(state.enabled(1));
            d.key(&key("tab"), w, cx);
            d.key(&key("tab"), w, cx);
            d.key(&key("enter"), w, cx);
            Some(())
        })?;
        run.app.simulate_prompt_answer(lang.get(Key::CancelDelete));
        run.step("Cancel keeps the backup", |d, w, cx| {
            assert!(backup.exists());
            assert!(d.preferences.storage.enabled(1));
            d.key(&key("enter"), w, cx);
            Some(())
        })?;
        run.app
            .simulate_prompt_answer(lang.get(Key::StorageCleanup));
        run.step("Recount after removing the backup", |d, _, cx| {
            let state = &d.preferences.storage;
            let removed = state.report.as_ref()?.removed?;
            assert_eq!(removed, 3);
            assert!(!backup.exists());
            assert!(!state.enabled(1));
            assert_eq!(d.preferences.cursor, Some(0));
            d.close_settings(cx);
            Some(())
        })?;
        run.step("Reopen with reduced motion", |d, _, cx| {
            cx.set_reduce_motion(true);
            d.show_settings(cx);
            d.show_section(Section::Storage, cx);
            Some(())
        })?;
        run.step("Check the refreshed report", |d, w, _| {
            let state = &d.preferences.storage;
            if state.pending.is_some() {
                return None;
            }
            assert!(w.is_a11y_active());
            assert_eq!(state.report.as_ref()?.removed, None);
            assert!(!state.enabled(1));
            Some(())
        })?;
        Ok(())
    });
}
