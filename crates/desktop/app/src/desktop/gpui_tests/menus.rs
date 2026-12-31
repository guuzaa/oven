use super::*;
use crate::desktop::{commands, sessions::Target};
use oven_app::AgentMode;
use runtime::preferences::{Appearance, General};

#[cfg(debug_assertions)]
mod model_preview;

#[gpui::test]
fn shortcut_search_distinguishes_recorded_keys_from_partial_text(cx: &mut TestAppContext) {
    use oven_app::keybindings::Shortcut;
    let mut ui = Ui::new(cx);
    ui.step(|d, w, cx| {
        d.open_settings_section(Section::Keybindings, cx);
        d.record_shortcut(None, w, cx);
    });
    ui.cx.simulate_keystrokes("secondary-s");
    ui.step(|d, w, cx| {
        let e = d.preferences.shortcuts.as_ref().unwrap();
        assert_eq!(e.rows(d.lang, cx), vec![Shortcut::Save]);
        d.record_shortcut(None, w, cx);
    });
    ui.cx.simulate_keystrokes("b");
    ui.step(|d, _, cx| {
        let e = d.preferences.shortcuts.as_ref().unwrap();
        assert!(e.rows(d.lang, cx).is_empty());
        for query in ["workb", "b", "mod+shift+"] {
            e.search.update(cx, |f, cx| f.set(query.into(), cx));
            assert!(e.rows(Locale::En, cx).contains(&Shortcut::Workbench));
        }
        e.search.update(cx, |f, cx| f.set("Mod + S".into(), cx));
        assert_eq!(e.rows(d.lang, cx), vec![Shortcut::Save]);
    });
}

#[gpui::test]
fn header_and_sidebar_agree_on_the_pinned_session(cx: &mut TestAppContext) {
    Ui::new(cx).step(|d, _, cx| {
        let id = d.active.unwrap();
        let session = d.sessions.get_mut(&id).unwrap();
        session.frame.mark_saved("saved");
        session.frame.levels.session.title = Some("Custom title".into());
        d.sidebar.activate(&session.root);
        d.toggle_pin(&Target::Live(id), cx);
        let row = d.groups(cx)[0].sessions[0].clone();
        assert!(row.pinned);
        assert_eq!(row.title.as_str(), "Custom title");

        d.show_header_menu(Default::default());
        assert!(d.header_menu_open());
        let menu::Subject::Session(item) = &d.menu.as_ref().unwrap().subject else {
            panic!("expected a session menu");
        };
        assert!(item.target == row.target);
        assert_eq!(item.title, row.title);
        assert_eq!(item.pinned, row.pinned);
        d.show_menu(Default::default(), menu::Subject::Session(row));
        assert!(!d.header_menu_open());
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn composer_pickers_share_surface_and_selection(cx: &mut TestAppContext) {
    use crate::ui::{PANEL_RADIUS, RADIUS};
    use gpui::{Background, rgb};

    let mut ui = Ui::new(cx);
    ui.session(|c, _, _| {
        let levels = &mut c.frame.levels;
        levels.provider.has_api_key = true;
        levels
            .models
            .push(fixture::openai_model(&levels.model, true));
    });
    for appearance in [Appearance::Light, Appearance::Dark] {
        ui.set_appearance(appearance);
        for size in [crate::minimum_size(), gpui::size(px(1080.), px(760.))] {
            ui.cx.simulate_resize(size);
            ui.advance_frame(16);
            let composer = ui.bounds("composer");
            let widths = [("mode", "mode-menu"), ("model", "model-menu")].map(|(button, menu)| {
                ui.click_and_wait(button, 160);
                if menu == "mode-menu" {
                    ui.click_and_wait("permission-modes", 160);
                }
                let bounds = ui.bounds(menu);
                if menu == "mode-menu" {
                    let agent = ui.bounds("mode-option-agent");
                    let ptc = ui.bounds("mode-option-ptc");
                    assert!(agent.bottom() <= ptc.top() && ptc.bottom() <= bounds.bottom());
                    ui.assert_hidden(&["mode-option-plan", "mode-option-ask"]);
                }
                assert!(bounds.top() >= px(0.) && bounds.bottom() <= composer.top());
                assert!(bounds.left() >= composer.left() && bounds.right() <= composer.right());
                ui.step(|desktop, w, _| {
                    let t = desktop.theme;
                    let scale = w.scale_factor();
                    let area = bounds.scale(scale);
                    let quads = w.painted_quads();
                    assert!(quads.iter().any(|q| q.bounds == area
                        && q.background == Background::from(rgb(t.page))
                        && q.corner_radii.top_left == px(PANEL_RADIUS).scale(scale)));
                    assert!(quads.iter().any(|q| q.bounds.is_contained_within(&area)
                        && q.background == Background::from(rgb(t.selected))
                        && q.corner_radii.top_left == px(RADIUS).scale(scale)));
                    assert!(!quads.iter().any(|q| q.bounds.is_contained_within(&area)
                        && q.border_color == rgb(t.focus).into()));
                });
                ui.cx.simulate_keystrokes("down");
                ui.step(|desktop, w, _| {
                    let area = bounds.scale(w.scale_factor());
                    assert!(
                        w.painted_quads()
                            .iter()
                            .any(|q| q.bounds.is_contained_within(&area)
                                && q.border_color == rgb(desktop.theme.focus).into())
                    );
                });
                ui.cx.simulate_keystrokes("escape");
                bounds.size.width
            });
            if size == crate::minimum_size() {
                assert_eq!(widths[0], widths[1]);
            } else {
                assert!(widths[1] > widths[0]);
            }
        }
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn effort_menu_tracks_model_capabilities_without_editing_the_draft(cx: &mut TestAppContext) {
    use oven_llm::{EffortSupport, ReasoningEffort};
    let check_position = |ui: &mut Ui| {
        let menu = ui.bounds("effort-menu");
        let button = ui.bounds("effort");
        let composer = ui.bounds("composer");
        assert!(menu.top() >= px(0.) && menu.bottom() <= composer.top());
        assert!(menu.left() >= composer.left() && menu.right() <= composer.right());
        // Center on the trigger until the menu reaches the composer's right inset.
        let center = button
            .center()
            .x
            .min(composer.right() - px(8.) - menu.size.width / 2.);
        assert!(
            (menu.center().x - center).abs() <= px(1.),
            "{menu:?} vs {button:?}"
        );
    };
    let mut ui = Ui::new(cx);
    let mut rx = ui.capture_commands(|c, _, cx| {
        c.composer
            .draft
            .update(cx, |draft, cx| draft.set("keep me".into(), cx));
        c.frame.levels.provider.has_api_key = true;
        c.frame.levels.model = "deepseek/deepseek-v4-flash:responses".into();
        c.frame.levels.reasoning_effort = Some(ReasoningEffort::Medium);
    });
    for appearance in [Appearance::Dark, Appearance::Light] {
        ui.set_appearance(appearance);
        for size in [crate::minimum_size(), gpui::size(px(1080.), px(760.))] {
            ui.cx.simulate_resize(size);
            ui.advance_frame(0);
            let controls = ui.bounds("model-controls");
            let model = ui.bounds("model");
            let button = ui.bounds("effort");
            assert!(controls.is_contained_within(&ui.bounds("composer")));
            assert_eq!(model.union(&button), controls);
            assert_eq!(button.left() - model.right(), px(1.));
            ui.cx.simulate_click(button.center(), Default::default());
            ui.advance_frame(160);
            check_position(&mut ui);
            assert!(!ui.visible("effort-medium"));
            ui.bounds("effort-high");
            ui.session(|c, _, _| assert_eq!(c.effort_cursor, Some(3)));
            ui.cx.simulate_keystrokes("escape");
            ui.advance_frame(160);
            assert!(!ui.visible("effort-menu"));
        }
    }
    ui.click_and_wait("effort", 160);
    ui.cx.simulate_resize(crate::minimum_size());
    ui.advance_frame(0);
    ui.advance_frame(16);
    check_position(&mut ui);
    ui.cx.simulate_keystrokes("down enter");
    fixture::assert_slash(&mut rx, "model", "deepseek/deepseek-v4-flash:responses max");
    ui.session(|c, _, cx| {
        assert_eq!(c.draft(cx).text, "keep me");
        c.frame.levels.models = vec![oven_app::ModelChoice {
            supports_vision: None,
            id: "deepseek/deepseek-v4-flash".into(),
            provider: "deepseek".into(),
            effort_support: EffortSupport::Fixed,
        }];
    });
    ui.advance_frame(0);
    assert!(!ui.visible("effort"));
    assert_eq!(ui.bounds("model-controls"), ui.bounds("model"));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn composer_model_and_effort_share_a_compact_separator(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, _, cx| {
        cx.set_global(Locale::Zh);
        d.lang = Locale::Zh;
        let levels = &mut d.active_session_mut().unwrap().frame.levels;
        levels.provider.has_api_key = true;
        levels.model = "deepseek/deepseek-v4-flash".into();
        levels.reasoning_effort = Some(oven_llm::ReasoningEffort::High);
    });
    for size in [crate::minimum_size(), gpui::size(px(1080.), px(760.))] {
        ui.cx.simulate_resize(size);
        ui.advance_frame(16);
        let label = ui.bounds("model-label");
        let effort = ui.bounds("effort-label");
        let dot = ui.bounds("model-effort-separator");
        assert!(label.right() <= dot.left() && dot.right() <= effort.left());
        assert!(effort.left() - label.right() <= px(18.));
        assert_eq!(dot.center().y, ui.bounds("model").center().y);
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn composer_model_hides_vendor_until_hover(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let mut button = |id: &str| {
        ui.session(|session, _, _| {
            session.frame.levels.provider.has_api_key = true;
            session.frame.levels.model = id.into();
        });
        ui.advance_frame(0);
        ui.bounds("model")
    };
    let bare = button("deepseek-v4-flash");
    let qualified = button("deepseek/deepseek-v4-flash");
    assert_eq!(qualified.size.width, bare.size.width);
    ui.hover_for(qualified.center(), 1000);
    assert!(ui.visible("hint"));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn composer_arrows_follow_the_hovered_group_without_moving_buttons(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|c, _, _| {
        c.frame.levels.provider.has_api_key = true;
        c.frame.levels.model = "deepseek/deepseek-v4-flash".into();
    });
    ui.advance_frame(0);
    let mode = ui.bounds("mode");
    let model = ui.bounds("model");
    let effort = ui.bounds("effort");
    assert_eq!(mode.size.height, model.size.height);
    assert_eq!(mode.center().y, model.center().y);
    ui.assert_hidden(&["mode-down", "model-down", "effort-down"]);
    for (id, down, up) in [
        ("mode", "mode-down", "mode-up"),
        ("model", "model-down", "model-up"),
        ("effort", "effort-down", "effort-up"),
    ] {
        let button = ui.bounds(id);
        ui.hover_for(button.center(), 500);
        let arrow = ui.bounds(down);
        assert!(button.contains(&arrow.center()));
        assert_eq!(ui.visible("mode-down"), id == "mode");
        assert_eq!(ui.visible("model-down"), id != "mode");
        assert_eq!(ui.visible("effort-down"), id != "mode");
        assert_eq!(ui.cx.debug_bounds("mode"), Some(mode));
        assert_eq!(ui.cx.debug_bounds("model"), Some(model));
        assert_eq!(ui.cx.debug_bounds("effort"), Some(effort));
        ui.cx.simulate_click(arrow.center(), Default::default());
        ui.advance_frame(160);
        assert_eq!(ui.cx.debug_bounds(up), Some(arrow));
        assert_eq!(ui.cx.debug_bounds(id), Some(button));
        ui.cx.simulate_keystrokes("escape");
        ui.hover_for(button.center(), 160);
        assert_eq!(ui.cx.debug_bounds(down), Some(arrow));
    }
    ui.hover_for(mode.center(), 160);
    ui.assert_hidden(&["model-down", "effort-down"]);
}

#[cfg(debug_assertions)]
#[gpui::test]
fn workspace_actions_stay_visible_across_the_header(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, _, cx| {
        let session = d.sessions.get_mut(&d.active.unwrap()).unwrap();
        session.frame.mark_saved("saved");
        d.sidebar.activate(&session.root);
        cx.notify();
    });
    let folder = ui.bounds("workspace-icon");
    assert!(!ui.visible("workspace-actions"));
    ui.hover_for(folder.center(), 200);
    assert_eq!(ui.cx.debug_bounds("workspace-down"), Some(folder));
    let actions = ui.bounds("workspace-actions");
    ui.hover_for(actions.center(), 1000);
    assert_eq!(ui.cx.debug_bounds("workspace-actions"), Some(actions));
    ui.hover_for(point(px(1.), px(1.)), 60);
    assert!(ui.visible("workspace-actions"));
    ui.advance_frame(60);
    assert!(!ui.visible("workspace-actions"));
    ui.hover_for(folder.center(), 200);
    ui.cx.simulate_click(folder.center(), Default::default());
    ui.advance_frame(200);
    assert_eq!(ui.cx.debug_bounds("workspace-right"), Some(folder));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn title_arrow_tracks_hover_and_menu_without_moving_the_label(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|session, _, _| {
        session.frame.mark_saved("saved");
        session.frame.levels.session.title = Some("评审工作区改动".into());
    });
    ui.advance_frame(0);
    let label = ui.bounds("session-title-label");
    let icon = ui.bounds("session-title-down");
    assert!(icon.left() >= label.right());
    assert!(!ui.visible("session-title-up"));
    ui.hover_for(label.center(), 160);
    assert_eq!(ui.cx.debug_bounds("session-title-down"), Some(icon));
    assert_eq!(ui.cx.debug_bounds("session-title-label"), Some(label));
    ui.advance_frame(1000);
    assert!(!ui.visible("hint"));
    ui.cx.simulate_click(icon.center(), Default::default());
    ui.advance_frame(40);
    assert_eq!(ui.cx.debug_bounds("session-title-turning"), Some(icon));
    let popup = ui.bounds("session-menu");
    ui.hover_for(popup.center(), 160);
    assert_eq!(ui.cx.debug_bounds("session-title-up"), Some(icon));
    assert_eq!(ui.cx.debug_bounds("session-title-label"), Some(label));
    ui.cx.simulate_keystrokes("escape");
    ui.advance_frame(160);
    assert_eq!(ui.cx.debug_bounds("session-title-down"), Some(icon));
    assert!(!ui.visible("session-title-up"));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn title_menu_tracks_the_active_session(cx: &mut TestAppContext) {
    let mut ui = Ui::with_size(cx, crate::minimum_size());
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    let header = ui.bounds("session-header");
    let workbench = ui.bounds("toggle-workbench");
    assert!(workbench.is_contained_within(&header));
    assert_eq!(header.right(), crate::minimum_size().width);
    assert!(header.right() - workbench.right() <= px(16.));
    assert!(!ui.visible("session-title"));
    ui.update_frame(|frame| {
        Arc::make_mut(&mut frame.history).blocks = vec![Block::user("Hello")];
    });
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    let title = ui.bounds("session-title");
    assert_eq!(ui.cx.debug_bounds("toggle-workbench"), Some(workbench));
    ui.cx.simulate_click(title.center(), Default::default());
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    let popup = ui.bounds("session-menu");
    assert_eq!(popup.left(), title.left());
    assert!(popup.top() >= title.bottom());
    ui.cx.simulate_click(title.center(), Default::default());
    ui.step(|d, _, _| assert!(d.menu.is_none()));

    ui.cx.simulate_click(title.center(), Default::default());
    ui.cx.simulate_keystrokes("down enter");
    ui.step(|d, _, _| {
        assert!(d.menu.is_none());
        assert!(d.sidebar.draft_pinned(d.active.unwrap()));
    });
    ui.cx.simulate_click(title.center(), Default::default());
    ui.cx.simulate_keystrokes("down");
    ui.step(|d, _, _| assert_eq!(d.menu.as_ref().unwrap().selected, Some(Key::UnpinSession)));
    ui.cx.simulate_keystrokes("escape");
    ui.step(|d, _, _| assert!(d.menu.is_none()));

    ui.session(|c, _, _| {
        c.frame.mark_saved("saved");
        c.frame.levels.session.title = Some("Long conversation title ".repeat(20));
    });
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    let title = ui.bounds("session-title");
    let toggle = ui.bounds("toggle-workbench");
    assert!(title.right() <= toggle.left());
    ui.hover_for(title.center(), 1000);
    assert!(!ui.visible("hint"));
    assert_eq!(ui.cx.debug_bounds("session-title"), Some(title));
    assert_eq!(ui.cx.debug_bounds("toggle-workbench"), Some(toggle));
    ui.cx.simulate_click(title.center(), Default::default());
    ui.advance_frame(160);
    assert!(!ui.visible("hint"));
    ui.cx.simulate_keystrokes("down down enter");
    ui.step(|d, _, _| assert!(d.editor.is_some()));
}

#[cfg(all(windows, debug_assertions))]
#[gpui::test]
fn windows_title_controls_stay_visible_but_inactive_over_schedules(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let controls = [
        "toggle-sidebar",
        "window-menu-0",
        "window-menu-1",
        "window-menu-6",
    ]
    .map(|id| (id, ui.bounds(id)));
    for selector in ["schedules-nav", "schedule-new"] {
        ui.click(selector);
        for (id, bounds) in controls {
            assert_eq!(ui.cx.debug_bounds(id), Some(bounds));
            ui.cx.simulate_click(bounds.center(), Default::default());
            ui.step(|d, _, _| {
                assert!(d.sidebar.open);
                assert!(d.app_menu.is_none());
            });
        }
        ui.cx.simulate_keystrokes("f10");
        ui.step(|d, _, _| assert!(d.app_menu.is_none()));
    }
    ui.cx.simulate_keystrokes("escape escape");
    ui.cx
        .simulate_click(controls[2].1.center(), Default::default());
    ui.step(|d, _, _| assert!(d.schedules.is_none() && d.app_menu.is_some()));
}

#[cfg(all(windows, debug_assertions))]
#[gpui::test]
fn windows_search_and_usage_block_title_actions_until_dismissed(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    for shortcut in ["secondary-f", "secondary-shift-u"] {
        ui.cx.simulate_keystrokes(shortcut);
        for id in ["toggle-sidebar", "window-menu-1"] {
            ui.click(id);
            ui.step(|d, _, _| {
                assert!(d.sidebar.open && (d.sidebar.filtering || d.usage.is_some()));
                assert!(d.app_menu.is_none());
            });
        }
        ui.cx.simulate_keystrokes("f10");
        ui.step(|d, _, _| assert!(d.app_menu.is_none()));
        ui.cx.simulate_keystrokes("escape");
        ui.step(|d, _, _| assert!(d.title_controls_available()));
    }
}

#[cfg(all(windows, debug_assertions))]
#[gpui::test]
fn windows_settings_dialog_blocks_menus_and_intercepts_back(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, _, cx| {
        d.open_settings_section(Section::Models, cx);
        d.open_panel(Panel::Providers, cx);
    });
    ui.click("window-menu-1");
    assert!(ui.visible("settings-dialog"));
    ui.step(|d, _, _| assert!(d.app_menu.is_none()));
    ui.cx.simulate_keystrokes("f10");
    ui.step(|d, _, _| assert!(d.app_menu.is_none()));
    ui.click("settings-back");
    assert!(!ui.visible("settings-dialog"));
    ui.step(|d, _, _| assert!(d.in_settings() && d.title_controls_available()));
}

#[cfg(all(windows, debug_assertions))]
#[gpui::test]
fn windows_fractional_dpi_keeps_controls_inside_resized_window(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    for (scale, width, height) in [
        (1., 1080., 760.),
        (1.25, 901., 621.),
        (1.5, 780., 580.),
        (1.75, 823., 601.),
        (2., 780., 580.),
        (1., 1080., 760.),
    ] {
        ui.cx.simulate_scale_factor_change(scale);
        ui.cx.simulate_resize(gpui::size(px(width), px(height)));
        ui.advance_frame(16);
        let viewport = ui.step(|_, w, _| {
            assert_eq!(w.scale_factor(), scale);
            gpui::Bounds::new(Default::default(), w.viewport_size())
        });
        for name in [
            "window-close",
            "window-minimize",
            "toggle-workbench",
            "composer",
        ] {
            let bounds = ui.bounds(name);
            assert!(
                bounds.left() >= viewport.left()
                    && bounds.top() >= viewport.top()
                    && bounds.right().scale(scale).as_f32().round()
                        <= viewport.right().scale(scale).as_f32().round()
                    && bounds.bottom().scale(scale).as_f32().round()
                        <= viewport.bottom().scale(scale).as_f32().round(),
                "{name} at {scale}: {bounds:?} outside {viewport:?}"
            );
        }
        ui.click("window-menu-1");
        ui.step(|d, _, _| assert!(d.app_menu.is_some()));
        ui.cx.simulate_keystrokes("escape");
    }
}

#[cfg(all(windows, debug_assertions))]
#[gpui::test]
fn windows_caption_clears_header_controls(cx: &mut TestAppContext) {
    let mut ui = Ui::with_size(cx, crate::minimum_size());
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    ui.click("window-menu-3");
    ui.cx.simulate_keystrokes("down enter");
    ui.step(|d, _, _| {
        assert!(!d.sidebar.open);
        assert!(d.app_menu.is_none());
    });
    for toggle in ["toggle-workbench", "hide-workbench"] {
        ui.cx.update(|w, cx| w.simulate_next_frame(cx));
        let minimize = ui.bounds("window-minimize");
        let close = ui.bounds("window-close");
        assert_eq!(close.right(), crate::minimum_size().width);
        let bounds = ui.bounds(toggle);
        assert!(bounds.top() >= minimize.bottom());
        let menu = ui.bounds("window-menu-1");
        assert_eq!(menu.center().y, close.center().y);
        assert_eq!(ui.bounds("toggle-sidebar").center().y, close.center().y);
        ui.cx.simulate_click(bounds.center(), Default::default());
    }
    ui.cx.dispatch_action(commands::FullScreen);
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    assert!(!ui.visible("window-close"));
}

#[cfg(all(target_os = "macos", debug_assertions))]
#[gpui::test]
fn collapsed_sidebar_and_title_follow_fullscreen(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|session, _, _| {
        session.frame.mark_saved("saved");
    });
    ui.step(|_, _, cx| cx.set_reduce_motion(true));
    ui.cx.simulate_keystrokes("secondary-b");
    for appearance in [Appearance::Light, Appearance::Dark] {
        ui.cx.dispatch_action(commands::ThemeChoice(appearance));
        for size in [crate::minimum_size(), gpui::size(px(1080.), px(760.))] {
            ui.cx.simulate_resize(size);
            for left in [16., 88.] {
                ui.cx.dispatch_action(commands::FullScreen);
                ui.cx.update(|w, cx| w.simulate_next_frame(cx));
                let toggle = ui.bounds("toggle-sidebar");
                let title = ui.bounds("session-title");
                assert_eq!(toggle.left(), px(left));
                assert_eq!(title.left(), toggle.right() + px(4.));
            }
        }
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn settings_navigation_is_visible_before_opening_a_workspace(cx: &mut TestAppContext) {
    let (desktop, mut cx) = desktop(cx);
    cx.simulate_keystrokes("secondary-, secondary-b");
    assert!(cx.debug_bounds("settings-section-General").is_some());
    assert!(cx.debug_bounds("settings-section-Memory").is_none());
    assert!(cx.debug_bounds("settings-section-Skills").is_none());
    assert!(cx.debug_bounds("toggle-sidebar").is_none());
    let back = cx.debug_bounds("settings-back").unwrap();
    cx.simulate_click(back.center(), Default::default());
    desktop.read_with(&cx, |d, _| assert!(!d.in_settings()));
    assert!(cx.debug_bounds("settings-nav").is_some());
    let skills = cx.debug_bounds("skills-nav").unwrap();
    cx.simulate_click(skills.center(), Default::default());
    desktop.read_with(&cx, |d, _| {
        assert!(d.skills.is_some());
        assert!(!d.in_settings());
    });
    assert!(cx.debug_bounds("skills-page").is_some());
    assert!(cx.debug_bounds("settings-page").is_none());
    cx.simulate_keystrokes("escape");
    desktop.read_with(&cx, |d, _| {
        assert!(d.skills.is_none() && d.active.is_none())
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn skills_menu_works_with_a_hidden_sidebar_and_stays_out_of_settings(cx: &mut TestAppContext) {
    let mut ui = Ui::with_reduced_motion(cx, true);
    ui.cx.simulate_keystrokes("secondary-b");
    ui.cx.dispatch_action(commands::OpenSkills);
    ui.step(|d, w, cx| {
        assert!(d.skills.is_some() && !d.in_settings());
        assert!(!d.sidebar.open);
        assert!(!w.is_action_available(&commands::ToggleWorkbench, cx));
        assert!(!w.is_action_available(&commands::Attach, cx));
        assert!(!w.is_action_available(&commands::Model, cx));
    });
    assert!(ui.visible("skills-back"));
    assert!(!ui.visible("sidebar"));
    ui.cx.simulate_keystrokes("secondary-, secondary-f");
    ui.cx.simulate_input("ModelScope");
    ui.step(|d, _, cx| {
        assert!(d.skills.is_none() && d.in_settings());
        assert_eq!(d.preferences.query(cx), "ModelScope");
        assert!(d.settings_results(cx).is_empty());
    });
    ui.cx.simulate_keystrokes("secondary-a");
    ui.cx.simulate_input("Skills");
    ui.step(|d, _, cx| {
        assert_eq!(d.preferences.query(cx), "Skills");
        assert!(d.settings_results(cx).is_empty());
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn settings_navigation_ignores_the_collapsed_workspace_sidebar(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_keystrokes("secondary-b secondary-,");
    assert!(ui.visible("settings-section-General"));
    ui.cx.simulate_keystrokes("secondary-b down enter");
    ui.step(|d, w, cx| {
        assert!(!w.is_action_available(&commands::Sidebar, cx));
        assert!(!d.sidebar.open);
        assert!(!cx.global::<runtime::preferences::Layout>().sidebar_open);
        assert_eq!(d.preferences.section, Some(Section::General));
        assert_eq!(d.preferences.dropdown, None);
    });
    ui.cx.simulate_keystrokes("escape escape");
    assert!(!ui.visible("sidebar"));
    assert!(ui.visible("toggle-sidebar"));
    ui.cx.simulate_keystrokes("secondary-,");
    ui.click("settings-back");
    assert!(!ui.visible("sidebar"));
    ui.step(|d, w, cx| {
        assert!(!d.in_settings());
        assert!(w.is_action_available(&commands::Sidebar, cx));
        assert!(!cx.global::<runtime::preferences::Layout>().sidebar_open);
    });
}

#[gpui::test]
fn menus_follow_language_and_workspace_availability(cx: &mut TestAppContext) {
    let (d, mut cx) = desktop(cx);
    for lang in Locale::ALL {
        d.update(&mut cx, |d, cx| {
            d.switch_language(lang, cx);
            cx.notify()
        });
        cx.update(|w, cx| {
            w.simulate_next_frame(cx);
            let menus = cx.get_menus().unwrap();
            assert_eq!(menus.len(), 7);
            assert_eq!(menus[1].name.as_ref(), lang.get(Key::MenuFile));
            assert!(!w.is_action_available(&commands::NewSession, cx));
            assert!(!w.is_action_available(&commands::Terminal, cx));
            assert!(w.is_action_available(&commands::Usage, cx));
        });
    }
    cx.dispatch_action(commands::About);
    d.read_with(&cx, |d, _| {
        assert_eq!(d.preferences.section, Some(Section::About))
    });
}

#[gpui::test]
fn search_dialog_switches_scope_and_dismisses_outside(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (scope, outside) = if cfg!(debug_assertions) {
        let button = ui.bounds("search-button");
        ui.cx.simulate_click(button.center(), Default::default());
        let panel = ui.bounds("search-dialog");
        ui.step(|d, w, cx| {
            let field = d.sidebar.search.read(cx);
            assert!(field.focus.is_focused(w));
            assert!(field.bounds().size.width > button.size.width);
            assert!(panel.contains(&field.bounds().center()));
        });
        let sessions = ui.bounds("search-scope-1");
        (sessions.center(), panel.origin - point(px(4.), px(4.)))
    } else {
        ui.cx.simulate_keystrokes("secondary-f");
        let origin = ui.step(|d, w, cx| {
            let field = d.sidebar.search.read(cx);
            assert!(field.focus.is_focused(w));
            field.bounds().origin
        });
        // The second scope sits in the footer of the 446 px search dialog.
        (origin + point(px(44.), px(410.)), point(px(8.), origin.y))
    };
    ui.cx.simulate_click(scope, Default::default());
    ui.step(|d, w, cx| {
        assert_eq!(d.sidebar.scope, Key::MenuSession);
        assert!(d.search_actions(cx).is_empty());
        assert!(d.sidebar.search.read(cx).focus.is_focused(w));
    });
    ui.cx.simulate_click(outside, Default::default());
    ui.step(|d, _, _| assert!(!d.sidebar.filtering));
    assert!(!ui.visible("search-dialog"));
    ui.cx.simulate_keystrokes("secondary-f down down");
    ui.step(|d, _, cx| {
        assert_eq!(d.search_actions(cx).len(), 2);
        assert!(matches!(
            d.sidebar.search_target,
            Some(crate::desktop::sidebar::SearchTarget::Action(Key::Open))
        ));
    });
}

#[gpui::test]
fn search_reveals_the_sidebar_without_changing_the_saved_layout(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_keystrokes("secondary-b secondary-f");
    ui.step(|d, _, cx| {
        assert!(d.sidebar.open && d.sidebar.filtering);
        assert!(!cx.global::<runtime::preferences::Layout>().sidebar_open);
    });
    for keys in ["escape", "secondary-f x escape", "secondary-f secondary-b"] {
        ui.cx.simulate_keystrokes(keys);
        ui.step(|d, _, cx| {
            assert!(!d.sidebar.open && !d.sidebar.filtering, "{keys}");
            assert!(!cx.global::<runtime::preferences::Layout>().sidebar_open);
        });
    }
}

#[gpui::test]
fn native_actions_share_shortcuts_and_respect_overlays(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|_, w, cx| {
        assert!(w.is_action_available(&commands::NewSession, cx));
        assert!(!w.is_action_available(&commands::Stop, cx));
        assert!(!w.is_action_available(&commands::Rename, cx));
    });
    ui.cx.simulate_keystrokes("secondary-b");
    ui.step(|d, _, _| assert!(!d.sidebar.open));
    ui.cx.dispatch_action(commands::Pin);
    ui.step(|d, _, _| assert!(d.sidebar.draft_pinned(d.active.unwrap())));
    ui.cx
        .dispatch_action(commands::ThemeChoice(Appearance::Dark));
    ui.step(|_, _, cx| assert_eq!(cx.global::<General>().appearance, Appearance::Dark));
    ui.cx.simulate_keystrokes("secondary-l");
    ui.session(|c, _, _| assert!(c.model_menu));
    ui.cx.simulate_keystrokes("escape secondary-shift-u");
    ui.step(|d, w, cx| {
        assert!(d.usage.is_some());
        assert!(!w.is_action_available(&commands::NewSession, cx));
    });
    ui.cx.simulate_keystrokes("escape");
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    ui.session(|c, _, _| c.tx = tx);
    ui.cx.dispatch_action(commands::Mode(AgentMode::Ptc));
    assert!(matches!(
        rx.try_recv(),
        Ok(Command::SetMode {
            mode: AgentMode::Ptc
        })
    ));
}

#[gpui::test]
fn read_only_session_keeps_drafts_and_retries_on_return(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    ui.session(|c, _, _| {
        c.frame.levels.session.id = Some("shared".into());
        c.frame.levels.session.read_only = true;
        c.retry_writer = Some(Default::default());
        c.tx = tx;
    });
    ui.step(|d, _, cx| d.activate(d.active.unwrap(), cx));
    ui.cx.simulate_input("keep my draft");
    ui.step(|d, w, cx| {
        let session = &d.sessions[&d.active.unwrap()];
        assert!(!session.can_submit_message(cx));
        assert!(!d.can_branch(session));
        assert!(!w.is_action_available(&commands::Model, cx));
        assert!(w.is_action_available(&commands::Attach, cx));
        assert!(w.is_action_available(&commands::NewSession, cx));
    });
    #[cfg(debug_assertions)]
    {
        let notice = ui.bounds("read-only-session");
        let composer = ui.bounds("composer");
        assert!(notice.size.height > px(0.) && notice.bottom() <= composer.top());
        ui.click("send");
    }
    ui.cx.simulate_keystrokes("enter secondary-l");
    ui.session(|c, _, cx| {
        assert_eq!(c.draft(cx).text, "keep my draft");
        assert!(!c.model_menu);
        assert!(!c.command(Command::Rewind));
    });
    ui.step(|d, _, cx| {
        let id = d.active.unwrap();
        let signal = d.sessions[&id].retry_writer.clone().unwrap();
        let mut notified = std::pin::pin!(signal.notified());
        assert!(!notified.as_mut().enable());
        fixture::add_session(d, cx);
        d.select_session(Target::Live(id), cx);
        assert!(notified.as_mut().enable());
        assert_eq!(d.sessions[&id].draft(cx).text, "keep my draft");
    });
    ui.session(|c, _, _| c.frame.levels.session.read_only = false);
    ui.session(|c, _, cx| {
        assert_eq!(c.draft(cx).text, "keep my draft");
        assert!(c.can_submit_message(cx));
    });
    #[cfg(debug_assertions)]
    assert!(!ui.visible("read-only-session"));
    assert!(rx.try_recv().is_err());
}

#[gpui::test]
fn edit_menu_uses_focused_field_and_rename_keeps_history(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (sender, mut requests) = tokio::sync::mpsc::unbounded_channel();
    ui.session(|c, _, _| {
        c.frame.mark_saved("saved");
        c.rename = Some(sender);
    });
    ui.step(|_, _, _| {});
    ui.cx.dispatch_action(commands::Rename);
    ui.step(|d, _, _| assert!(d.editor.is_some()));
    ui.cx.simulate_input("my title");
    ui.step(|d, _, cx| assert_eq!(d.editor.as_ref().unwrap().field.read(cx).text, "my title"));
    ui.cx.dispatch_action(commands::SelectAll);
    ui.step(|_, _, _| {});
    ui.cx.dispatch_action(commands::CopyText);
    crate::ui::assert_clipboard(&ui.cx, "my title");
    ui.step(|d, _, _| assert!(d.copy_feedback.is_none()));
    // Cut must still act on the selection after copying from an editable field.
    ui.cx.dispatch_action(commands::Cut);
    ui.step(|d, _, cx| assert!(d.editor.as_ref().unwrap().field.read(cx).text.is_empty()));
    ui.cx.dispatch_action(commands::Undo);
    ui.cx.simulate_keystrokes("enter");
    let request = requests.try_recv().unwrap();
    assert_eq!(request.id, "saved");
    assert_eq!(request.title.as_deref(), Some("my title"));
    request.result.send(Ok(())).unwrap();
    ui.step(|d, _, _| {
        assert!(d.editor.is_none());
        let session = &d.sessions[&d.active.unwrap()];
        assert_ne!(session.default_title(d.lang), "my title");
    });
}

#[gpui::test]
fn window_menu_navigates_back_and_dispatches_to_the_focused_session(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    for lang in Locale::ALL {
        for appearance in [Appearance::Light, Appearance::Dark] {
            ui.step(|d, _, cx| {
                d.lang = lang;
                cx.set_global(lang);
                cx.set_global(General {
                    appearance,
                    ..Default::default()
                });
            });
            for size in [crate::minimum_size(), gpui::size(px(1080.), px(760.))] {
                ui.cx.simulate_resize(size);
                #[cfg(windows)]
                ui.cx.simulate_keystrokes("f10");
                #[cfg(not(windows))]
                ui.step(|d, _, cx| d.toggle_app_menu(cx));
                ui.cx.simulate_keystrokes("up right");
                #[cfg(debug_assertions)]
                assert!(ui.visible("app-menu-1-0"));
                ui.cx.simulate_keystrokes("escape escape");
                ui.step(|d, _, _| assert!(d.app_menu.is_none()));
            }
        }
    }
    ui.step(|d, _, cx| d.toggle_app_menu(cx));
    ui.cx.simulate_keystrokes("down right");
    #[cfg(debug_assertions)]
    assert!(ui.visible("app-menu-1-0"));
    ui.cx
        .simulate_keystrokes("left down down down enter down enter");
    ui.step(|d, _, _| {
        assert!(d.app_menu.is_none());
        assert!(!d.sidebar.open);
    });
}

#[cfg(windows)]
#[gpui::test]
fn windows_shortcuts_only_show_bound_keys(cx: &mut TestAppContext) {
    Ui::new(cx).step(|_, w, cx| {
        use commands::app_menu::shortcut;
        assert_eq!(shortcut(&commands::NewSession, w, cx), "Ctrl+N");
        assert_eq!(shortcut(&commands::Reveal, w, cx), "Ctrl+Shift+R");
        assert_eq!(shortcut(&commands::FullScreen, w, cx), "F11");
        assert_eq!(shortcut(&commands::Terminal, w, cx), "");
    });
}

#[cfg(all(windows, debug_assertions))]
#[gpui::test]
fn windows_settings_keeps_menus_above_back_button(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, _, cx| d.show_settings(cx));
    let back = ui.bounds("settings-back");
    assert!(back.top() >= ui.bounds("window-menu-0").bottom());
    for menu in [
        "window-menu-0",
        "window-menu-1",
        "window-menu-2",
        "window-menu-3",
        "window-menu-4",
        "window-menu-5",
        "window-menu-6",
    ] {
        assert!(ui.visible(menu));
    }
    ui.click("window-menu-3");
    assert!(ui.visible("app-menu-1-0"));
    ui.cx.simulate_keystrokes("escape");
    assert!(ui.visible("settings-page"));
}

#[cfg(all(windows, debug_assertions))]
#[gpui::test]
fn windows_menu_opens_beside_hovered_row(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.click("window-menu-3");
    let appearance = ui.bounds("app-menu-1-5");
    ui.hover(appearance.center());
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    assert_eq!(ui.cx.debug_bounds("app-menu-1-5"), Some(appearance));
    let child = ui.bounds("app-menu-2-0");
    assert!(child.left() >= appearance.right());
    assert_eq!(child.top(), appearance.top());
    ui.hover(child.center());
    ui.click("app-menu-2-1");
    ui.step(|d, _, cx| {
        assert!(d.app_menu.is_none());
        assert_eq!(cx.global::<General>().appearance, Appearance::Light);
    });
}

#[gpui::test]
fn recent_workspaces_with_the_same_name_are_distinguishable(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, _, cx| {
        d.sidebar
            .merge_recent(vec!["one/oven".into(), "two/oven".into()]);
        cx.notify();
    });
    ui.step(|_, _, cx| {
        use gpui::OwnedMenuItem;
        let menus = cx.get_menus().unwrap();
        let OwnedMenuItem::Submenu(recent) = &menus[1].items[2] else {
            panic!()
        };
        let names: Vec<_> = recent
            .items
            .iter()
            .filter_map(|item| match item {
                OwnedMenuItem::Action { name, .. } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(names, ["fixture", "one/oven", "two/oven"]);
    });
}

#[gpui::test]
fn dismissing_search_preserves_the_workspace_tree_scroll_position(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|s, _, _| {
        s.sidebar
            .merge_recent((0..40).map(|i| format!("workspace-{i}").into()).collect())
    });
    ui.step(|s, _, _| s.sidebar.tree_scroll.set_offset(point(px(0.), px(-200.))));
    let before = ui.step(|s, _, _| s.sidebar.tree_scroll.offset());
    assert!(before.y < px(0.));
    ui.cx.simulate_keystrokes("secondary-f p r o escape");
    ui.step(|s, _, _| assert_eq!(s.sidebar.tree_scroll.offset(), before));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn marquee_only_animates_while_clipped_and_hovered(cx: &mut TestAppContext) {
    use gpui::{Render, WindowAppearance, div, prelude::*, size};
    struct Label;
    impl Render for Label {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .w_full()
                .truncate()
                .h(px(26.))
                .debug_selector(|| "label".into())
                .child(
                    crate::ui::Theme::new(WindowAppearance::Light)
                        .marquee("工作区 📦 /workspace/long-file-name.rs"),
                )
        }
    }
    let window = cx.open_window(size(px(80.), px(80.)), |_, _| Label);
    let mut ui = VisualTestContext::from_window(window.into(), cx);
    let advance = |ui: &mut VisualTestContext, ms| {
        ui.executor()
            .advance_clock(std::time::Duration::from_millis(ms));
        ui.update(|w, cx| w.simulate_next_frame(cx))
    };
    let label = ui.debug_bounds("label").unwrap();
    let outside = point(px(40.), px(70.));
    ui.simulate_mouse_move(outside, None, Default::default());
    advance(&mut ui, 0);
    ui.simulate_mouse_move(label.center(), None, Default::default());
    assert_eq!(advance(&mut ui, 450), 0);
    ui.simulate_mouse_move(outside, None, Default::default());
    assert_eq!(advance(&mut ui, 200), 0);
    ui.simulate_mouse_move(label.center(), None, Default::default());
    assert_eq!(advance(&mut ui, 490), 0);
    assert!(advance(&mut ui, 200) > 0);
    assert_eq!(ui.debug_bounds("label"), Some(label));
    assert!(ui.debug_bounds("hint").is_none());
    ui.simulate_mouse_move(outside, None, Default::default());
    assert!(advance(&mut ui, 75) > 0);
    advance(&mut ui, 80);
    assert_eq!(advance(&mut ui, 20), 0);
    ui.simulate_mouse_move(label.center(), None, Default::default());
    assert!(advance(&mut ui, 800) > 0);
    // The distance depends on font metrics. Find the first idle frame at the tail.
    assert!((0..160).any(|_| advance(&mut ui, 100) == 0));
    assert_eq!(advance(&mut ui, 1100), 0);
    assert!(advance(&mut ui, 310) > 0);
    advance(&mut ui, 320);
    assert_eq!(advance(&mut ui, 2000), 0);
    assert!(advance(&mut ui, 640) > 0);
    ui.simulate_resize(size(px(900.), px(80.)));
    ui.simulate_mouse_move(label.center(), None, Default::default());
    advance(&mut ui, 0);
    assert_eq!(advance(&mut ui, 800), 0);
    assert!(ui.debug_bounds("hint").is_none());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn marquee_reverts_to_full_title_hint_with_reduced_motion(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|session, _, cx| {
        cx.set_reduce_motion(true);
        session.frame.mark_saved("saved");
        session.frame.levels.session.title = Some("工作区 📦 Long conversation title ".repeat(20));
    });
    ui.advance_frame(0);
    let label = ui.bounds("session-title-label");
    ui.hover_for(label.center(), 1000);
    assert!(ui.visible("hint"));
    ui.hover_for(point(px(0.), px(0.)), 160);
    assert!(!ui.visible("hint"));
}

#[gpui::test]
fn search_owns_keys_and_hides_background_session_actions(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, _, _| d.show_header_menu(Default::default()));
    ui.cx.dispatch_action(commands::Find);
    ui.step(|d, w, cx| {
        assert!(d.menu.is_none(), "old menu still captures arrows");
        assert!(d.sidebar.search.read(cx).focus.is_focused(w));
        assert!(w.is_action_available(&commands::NewSession, cx));
        assert!(!w.is_action_available(&commands::Attach, cx));
        assert!(!w.is_action_available(&commands::Pin, cx));
        assert!(!w.is_action_available(&commands::ToggleWorkbench, cx));
    });
    ui.cx.simulate_keystrokes("secondary-l down");
    ui.step(|d, w, cx| {
        assert!(!d.active_session().unwrap().picker_open());
        assert!(d.sidebar.search.read(cx).focus.is_focused(w));
        assert!(matches!(
            d.sidebar.search_target,
            Some(crate::desktop::sidebar::SearchTarget::Action(Key::New))
        ));
    });
    ui.cx.simulate_keystrokes("escape");
    ui.step(|d, w, cx| {
        assert!(!d.sidebar.filtering);
        assert!(
            d.active_session()
                .unwrap()
                .composer_field()
                .read(cx)
                .focus
                .is_focused(w)
        );
    });
}

#[gpui::test]
fn search_escape_wins_even_when_workbench_gains_focus(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, w, cx| {
        d.toggle_dock(w, cx);
        d.show_search(w, cx);
        d.active_session().unwrap().dock.focus.focus(w, cx);
    });
    ui.cx.simulate_keystrokes("escape");
    ui.step(|d, _, _| {
        assert!(!d.sidebar.filtering);
        assert!(d.active_session().unwrap().dock.open);
    });
}

#[gpui::test]
fn search_does_not_send_a_hidden_draft_after_focus_loss(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    ui.step(|d, w, cx| {
        let session = d.active_session_mut().unwrap();
        session.tx = tx;
        session.frame.levels.provider.has_api_key = true;
        session.set_draft("keep this draft", cx);
        d.show_search(w, cx);
        d.focus.focus(w, cx);
    });
    ui.cx.simulate_keystrokes("enter");
    assert!(rx.try_recv().is_err());
    ui.session(|c, _, cx| assert_eq!(c.draft(cx).text, "keep this draft"));
}
