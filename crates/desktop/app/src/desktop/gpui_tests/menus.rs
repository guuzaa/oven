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
        d.show_settings(cx);
        d.show_section(Section::Keybindings, cx);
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
        session.frame.levels.session.id = Some("saved".into());
        session.frame.levels.session.persisted = true;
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
        levels.models.push(oven_app::ModelChoice {
            id: levels.model.clone(),
            provider: "openai".into(),
            supports_vision: Some(true),
            effort_support: Default::default(),
        });
    });
    for appearance in [Appearance::Light, Appearance::Dark] {
        ui.cx.update(|_, cx| {
            cx.set_global(General {
                appearance,
                ..Default::default()
            })
        });
        for size in [crate::minimum_size(), gpui::size(px(1080.), px(760.))] {
            ui.cx.simulate_resize(size);
            ui.advance_frame(16);
            let composer = ui.cx.debug_bounds("composer").unwrap();
            let widths = [("mode", "mode-menu"), ("model", "model-menu")].map(|(button, menu)| {
                let button = ui.cx.debug_bounds(button).unwrap();
                ui.cx.simulate_click(button.center(), Default::default());
                ui.advance_frame(160);
                if menu == "mode-menu" {
                    let modes = ui.cx.debug_bounds("permission-modes").unwrap();
                    ui.cx.simulate_click(modes.center(), Default::default());
                    ui.advance_frame(160);
                }
                let bounds = ui.cx.debug_bounds(menu).unwrap();
                if menu == "mode-menu" {
                    let agent = ui.cx.debug_bounds("mode-option-agent").unwrap();
                    let ptc = ui.cx.debug_bounds("mode-option-ptc").unwrap();
                    assert!(agent.bottom() <= ptc.top() && ptc.bottom() <= bounds.bottom());
                    assert!(ui.cx.debug_bounds("mode-option-plan").is_none());
                    assert!(ui.cx.debug_bounds("mode-option-ask").is_none());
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
        let menu = ui.cx.debug_bounds("effort-menu").unwrap();
        let button = ui.cx.debug_bounds("effort").unwrap();
        let composer = ui.cx.debug_bounds("composer").unwrap();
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
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    ui.session(|c, _, cx| {
        c.tx = tx;
        c.composer
            .draft
            .update(cx, |draft, cx| draft.set("keep me".into(), cx));
        c.frame.levels.provider.has_api_key = true;
        c.frame.levels.model = "deepseek/deepseek-v4-flash:responses".into();
        c.frame.levels.reasoning_effort = Some(ReasoningEffort::Medium);
    });
    for appearance in [Appearance::Dark, Appearance::Light] {
        ui.cx.update(|_, cx| {
            cx.set_global(General {
                appearance,
                ..Default::default()
            })
        });
        for size in [crate::minimum_size(), gpui::size(px(1080.), px(760.))] {
            ui.cx.simulate_resize(size);
            ui.advance_frame(0);
            let controls = ui.cx.debug_bounds("model-controls").unwrap();
            let model = ui.cx.debug_bounds("model").unwrap();
            let button = ui.cx.debug_bounds("effort").unwrap();
            assert!(controls.is_contained_within(&ui.cx.debug_bounds("composer").unwrap()));
            assert_eq!(model.union(&button), controls);
            assert_eq!(button.left() - model.right(), px(1.));
            ui.cx.simulate_click(button.center(), Default::default());
            ui.advance_frame(160);
            check_position(&mut ui);
            assert!(ui.cx.debug_bounds("effort-medium").is_none());
            ui.cx.debug_bounds("effort-high").unwrap();
            ui.session(|c, _, _| assert_eq!(c.effort_cursor, Some(3)));
            ui.cx.simulate_keystrokes("escape");
            ui.advance_frame(160);
            assert!(ui.cx.debug_bounds("effort-menu").is_none());
        }
    }
    let button = ui.cx.debug_bounds("effort").unwrap();
    ui.cx.simulate_click(button.center(), Default::default());
    ui.advance_frame(160);
    ui.cx.simulate_resize(crate::minimum_size());
    ui.advance_frame(0);
    ui.advance_frame(16);
    check_position(&mut ui);
    ui.cx.simulate_keystrokes("down enter");
    assert!(
        matches!(rx.try_recv(), Ok(Command::Submit {input: oven_app::Input::Slash {name, args}}) if name == "model" && args == "deepseek/deepseek-v4-flash:responses max")
    );
    ui.session(|c, _, cx| {
        assert_eq!(c.composer.draft.read(cx).text, "keep me");
        c.frame.levels.models = vec![oven_app::ModelChoice {
            supports_vision: None,
            id: "deepseek/deepseek-v4-flash".into(),
            provider: "deepseek".into(),
            effort_support: EffortSupport::Fixed,
        }];
    });
    ui.advance_frame(0);
    assert!(ui.cx.debug_bounds("effort").is_none());
    assert_eq!(
        ui.cx.debug_bounds("model-controls").unwrap(),
        ui.cx.debug_bounds("model").unwrap()
    );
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
        let label = ui.cx.debug_bounds("model-label").unwrap();
        let effort = ui.cx.debug_bounds("effort-label").unwrap();
        let dot = ui.cx.debug_bounds("model-effort-separator").unwrap();
        assert!(label.right() <= dot.left() && dot.right() <= effort.left());
        assert!(effort.left() - label.right() <= px(18.));
        assert_eq!(
            dot.center().y,
            ui.cx.debug_bounds("model").unwrap().center().y
        );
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
        ui.cx.debug_bounds("model").unwrap()
    };
    let bare = button("deepseek-v4-flash");
    let qualified = button("deepseek/deepseek-v4-flash");
    assert_eq!(qualified.size.width, bare.size.width);
    ui.cx
        .simulate_mouse_move(qualified.center(), None, Default::default());
    ui.advance_frame(1000);
    assert!(ui.cx.debug_bounds("hint").is_some());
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
    let mode = ui.cx.debug_bounds("mode").unwrap();
    let model = ui.cx.debug_bounds("model").unwrap();
    let effort = ui.cx.debug_bounds("effort").unwrap();
    assert_eq!(mode.size.height, model.size.height);
    assert_eq!(mode.center().y, model.center().y);
    assert!(ui.cx.debug_bounds("mode-down").is_none());
    assert!(ui.cx.debug_bounds("model-down").is_none());
    assert!(ui.cx.debug_bounds("effort-down").is_none());
    for (id, down, up) in [
        ("mode", "mode-down", "mode-up"),
        ("model", "model-down", "model-up"),
        ("effort", "effort-down", "effort-up"),
    ] {
        let button = ui.cx.debug_bounds(id).unwrap();
        ui.cx
            .simulate_mouse_move(button.center(), None, Default::default());
        ui.advance_frame(500);
        let arrow = ui.cx.debug_bounds(down).unwrap();
        assert!(button.contains(&arrow.center()));
        assert_eq!(ui.cx.debug_bounds("mode-down").is_some(), id == "mode");
        assert_eq!(ui.cx.debug_bounds("model-down").is_some(), id != "mode");
        assert_eq!(ui.cx.debug_bounds("effort-down").is_some(), id != "mode");
        assert_eq!(ui.cx.debug_bounds("mode"), Some(mode));
        assert_eq!(ui.cx.debug_bounds("model"), Some(model));
        assert_eq!(ui.cx.debug_bounds("effort"), Some(effort));
        ui.cx.simulate_click(arrow.center(), Default::default());
        ui.advance_frame(160);
        assert_eq!(ui.cx.debug_bounds(up), Some(arrow));
        assert_eq!(ui.cx.debug_bounds(id), Some(button));
        ui.cx.simulate_keystrokes("escape");
        ui.cx
            .simulate_mouse_move(button.center(), None, Default::default());
        ui.advance_frame(160);
        assert_eq!(ui.cx.debug_bounds(down), Some(arrow));
    }
    ui.cx
        .simulate_mouse_move(mode.center(), None, Default::default());
    ui.advance_frame(160);
    assert!(ui.cx.debug_bounds("model-down").is_none());
    assert!(ui.cx.debug_bounds("effort-down").is_none());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn workspace_actions_stay_visible_across_the_header(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, _, cx| {
        let session = d.sessions.get_mut(&d.active.unwrap()).unwrap();
        session.frame.levels.session.id = Some("saved".into());
        session.frame.levels.session.persisted = true;
        d.sidebar.activate(&session.root);
        cx.notify();
    });
    let folder = ui.cx.debug_bounds("workspace-icon").unwrap();
    assert!(ui.cx.debug_bounds("workspace-actions").is_none());
    ui.cx
        .simulate_mouse_move(folder.center(), None, Default::default());
    ui.advance_frame(200);
    assert_eq!(ui.cx.debug_bounds("workspace-down"), Some(folder));
    let actions = ui.cx.debug_bounds("workspace-actions").unwrap();
    ui.cx
        .simulate_mouse_move(actions.center(), None, Default::default());
    ui.advance_frame(1000);
    assert_eq!(ui.cx.debug_bounds("workspace-actions"), Some(actions));
    ui.cx
        .simulate_mouse_move(point(px(1.), px(1.)), None, Default::default());
    ui.advance_frame(60);
    assert!(ui.cx.debug_bounds("workspace-actions").is_some());
    ui.advance_frame(60);
    assert!(ui.cx.debug_bounds("workspace-actions").is_none());
    ui.cx
        .simulate_mouse_move(folder.center(), None, Default::default());
    ui.advance_frame(200);
    ui.cx.simulate_click(folder.center(), Default::default());
    ui.advance_frame(200);
    assert_eq!(ui.cx.debug_bounds("workspace-right"), Some(folder));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn title_arrow_tracks_hover_and_menu_without_moving_the_label(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|session, _, _| {
        session.frame.levels.session.id = Some("saved".into());
        session.frame.levels.session.persisted = true;
        session.frame.levels.session.title = Some("评审工作区改动".into());
    });
    ui.advance_frame(0);
    let label = ui.cx.debug_bounds("session-title-label").unwrap();
    let icon = ui.cx.debug_bounds("session-title-down").unwrap();
    assert!(icon.left() >= label.right());
    assert!(ui.cx.debug_bounds("session-title-up").is_none());
    ui.cx
        .simulate_mouse_move(label.center(), None, Default::default());
    ui.advance_frame(160);
    assert_eq!(ui.cx.debug_bounds("session-title-down"), Some(icon));
    assert_eq!(ui.cx.debug_bounds("session-title-label"), Some(label));
    ui.advance_frame(1000);
    assert!(ui.cx.debug_bounds("hint").is_none());
    ui.cx.simulate_click(icon.center(), Default::default());
    ui.advance_frame(40);
    assert_eq!(ui.cx.debug_bounds("session-title-turning"), Some(icon));
    let popup = ui.cx.debug_bounds("session-menu").unwrap();
    ui.cx
        .simulate_mouse_move(popup.center(), None, Default::default());
    ui.advance_frame(160);
    assert_eq!(ui.cx.debug_bounds("session-title-up"), Some(icon));
    assert_eq!(ui.cx.debug_bounds("session-title-label"), Some(label));
    ui.cx.simulate_keystrokes("escape");
    ui.advance_frame(160);
    assert_eq!(ui.cx.debug_bounds("session-title-down"), Some(icon));
    assert!(ui.cx.debug_bounds("session-title-up").is_none());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn title_menu_tracks_the_active_session(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(crate::minimum_size());
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    let header = ui.cx.debug_bounds("session-header").unwrap();
    let workbench = ui.cx.debug_bounds("toggle-workbench").unwrap();
    assert!(workbench.is_contained_within(&header));
    assert_eq!(header.right(), crate::minimum_size().width);
    assert!(header.right() - workbench.right() <= px(16.));
    assert!(ui.cx.debug_bounds("session-title").is_none());
    ui.session(|session, _, cx| {
        let mut frame = session.frame.clone();
        Arc::make_mut(&mut frame.history).blocks =
            vec![Arc::new(Block::new(BlockKind::User, "Hello"))];
        session.update(frame, cx);
    });
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    let title = ui.cx.debug_bounds("session-title").unwrap();
    assert_eq!(ui.cx.debug_bounds("toggle-workbench"), Some(workbench));
    ui.cx.simulate_click(title.center(), Default::default());
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    let popup = ui.cx.debug_bounds("session-menu").unwrap();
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
        c.frame.levels.session.id = Some("saved".into());
        c.frame.levels.session.persisted = true;
        c.frame.levels.session.title = Some("Long conversation title ".repeat(20));
    });
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    let title = ui.cx.debug_bounds("session-title").unwrap();
    let toggle = ui.cx.debug_bounds("toggle-workbench").unwrap();
    assert!(title.right() <= toggle.left());
    ui.cx
        .simulate_mouse_move(title.center(), None, Default::default());
    ui.advance_frame(1000);
    assert!(ui.cx.debug_bounds("hint").is_none());
    assert_eq!(ui.cx.debug_bounds("session-title"), Some(title));
    assert_eq!(ui.cx.debug_bounds("toggle-workbench"), Some(toggle));
    ui.cx.simulate_click(title.center(), Default::default());
    ui.advance_frame(160);
    assert!(ui.cx.debug_bounds("hint").is_none());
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
    .map(|id| (id, ui.cx.debug_bounds(id).unwrap()));
    for selector in ["schedules-nav", "schedule-new"] {
        let button = ui.cx.debug_bounds(selector).unwrap();
        ui.cx.simulate_click(button.center(), Default::default());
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
            let button = ui.cx.debug_bounds(id).unwrap();
            ui.cx.simulate_click(button.center(), Default::default());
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
        d.show_settings(cx);
        d.show_section(Section::Models, cx);
        d.open_panel(Panel::Providers, cx);
    });
    let button = ui.cx.debug_bounds("window-menu-1").unwrap();
    ui.cx.simulate_click(button.center(), Default::default());
    assert!(ui.cx.debug_bounds("settings-dialog").is_some());
    ui.step(|d, _, _| assert!(d.app_menu.is_none()));
    ui.cx.simulate_keystrokes("f10");
    ui.step(|d, _, _| assert!(d.app_menu.is_none()));
    let back = ui.cx.debug_bounds("settings-back").unwrap();
    ui.cx.simulate_click(back.center(), Default::default());
    assert!(ui.cx.debug_bounds("settings-dialog").is_none());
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
            let bounds = ui.cx.debug_bounds(name).unwrap();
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
        let menu = ui.cx.debug_bounds("window-menu-1").unwrap();
        ui.cx.simulate_click(menu.center(), Default::default());
        ui.step(|d, _, _| assert!(d.app_menu.is_some()));
        ui.cx.simulate_keystrokes("escape");
    }
}

#[cfg(all(windows, debug_assertions))]
#[gpui::test]
fn windows_caption_clears_header_controls(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(crate::minimum_size());
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    let view = ui.cx.debug_bounds("window-menu-3").unwrap();
    ui.cx.simulate_click(view.center(), Default::default());
    ui.cx.simulate_keystrokes("down enter");
    ui.step(|d, _, _| {
        assert!(!d.sidebar.open);
        assert!(d.app_menu.is_none());
    });
    for toggle in ["toggle-workbench", "hide-workbench"] {
        ui.cx.update(|w, cx| w.simulate_next_frame(cx));
        let minimize = ui.cx.debug_bounds("window-minimize").unwrap();
        let close = ui.cx.debug_bounds("window-close").unwrap();
        assert_eq!(close.right(), crate::minimum_size().width);
        let bounds = ui.cx.debug_bounds(toggle).unwrap();
        assert!(bounds.top() >= minimize.bottom());
        let menu = ui.cx.debug_bounds("window-menu-1").unwrap();
        assert_eq!(menu.center().y, close.center().y);
        assert_eq!(
            ui.cx.debug_bounds("toggle-sidebar").unwrap().center().y,
            close.center().y
        );
        ui.cx.simulate_click(bounds.center(), Default::default());
    }
    ui.cx.dispatch_action(commands::FullScreen);
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    assert!(ui.cx.debug_bounds("window-close").is_none());
}

#[cfg(all(target_os = "macos", debug_assertions))]
#[gpui::test]
fn collapsed_sidebar_and_title_follow_fullscreen(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|session, _, _| {
        session.frame.levels.session.id = Some("saved".into());
        session.frame.levels.session.persisted = true;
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
                let toggle = ui.cx.debug_bounds("toggle-sidebar").unwrap();
                let title = ui.cx.debug_bounds("session-title").unwrap();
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
    let mut ui = Ui::new(cx);
    ui.step(|_, _, cx| cx.set_reduce_motion(true));
    ui.cx.simulate_keystrokes("secondary-b");
    ui.cx.dispatch_action(commands::OpenSkills);
    ui.step(|d, w, cx| {
        assert!(d.skills.is_some() && !d.in_settings());
        assert!(!d.sidebar.open);
        assert!(!w.is_action_available(&commands::ToggleWorkbench, cx));
        assert!(!w.is_action_available(&commands::Attach, cx));
        assert!(!w.is_action_available(&commands::Model, cx));
    });
    assert!(ui.cx.debug_bounds("skills-back").is_some());
    assert!(ui.cx.debug_bounds("sidebar").is_none());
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
    assert!(ui.cx.debug_bounds("settings-section-General").is_some());
    ui.cx.simulate_keystrokes("secondary-b down enter");
    ui.step(|d, w, cx| {
        assert!(!w.is_action_available(&commands::Sidebar, cx));
        assert!(!d.sidebar.open);
        assert!(!cx.global::<runtime::preferences::Layout>().sidebar_open);
        assert_eq!(d.preferences.section, Some(Section::General));
        assert_eq!(d.preferences.dropdown, None);
    });
    ui.cx.simulate_keystrokes("escape escape");
    assert!(ui.cx.debug_bounds("sidebar").is_none());
    assert!(ui.cx.debug_bounds("toggle-sidebar").is_some());
    ui.cx.simulate_keystrokes("secondary-,");
    let back = ui.cx.debug_bounds("settings-back").unwrap();
    ui.cx.simulate_click(back.center(), Default::default());
    assert!(ui.cx.debug_bounds("sidebar").is_none());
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
        let button = ui.cx.debug_bounds("search-button").unwrap();
        ui.cx.simulate_click(button.center(), Default::default());
        let panel = ui.cx.debug_bounds("search-dialog").unwrap();
        ui.step(|d, w, cx| {
            let field = d.sidebar.search.read(cx);
            assert!(field.focus.is_focused(w));
            assert!(field.bounds().size.width > button.size.width);
            assert!(panel.contains(&field.bounds().center()));
        });
        let sessions = ui.cx.debug_bounds("search-scope-1").unwrap();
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
    assert!(ui.cx.debug_bounds("search-dialog").is_none());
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
        let notice = ui.cx.debug_bounds("read-only-session").unwrap();
        let composer = ui.cx.debug_bounds("composer").unwrap();
        assert!(notice.size.height > px(0.) && notice.bottom() <= composer.top());
        let send = ui.cx.debug_bounds("send").unwrap();
        ui.cx.simulate_click(send.center(), Default::default());
    }
    ui.cx.simulate_keystrokes("enter secondary-l");
    ui.session(|c, _, cx| {
        assert_eq!(c.composer.draft.read(cx).text, "keep my draft");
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
        assert_eq!(
            d.sessions[&id].composer.draft.read(cx).text,
            "keep my draft"
        );
    });
    ui.session(|c, _, _| c.frame.levels.session.read_only = false);
    ui.session(|c, _, cx| {
        assert_eq!(c.composer.draft.read(cx).text, "keep my draft");
        assert!(c.can_submit_message(cx));
    });
    #[cfg(debug_assertions)]
    assert!(ui.cx.debug_bounds("read-only-session").is_none());
    assert!(rx.try_recv().is_err());
}

#[gpui::test]
fn edit_menu_uses_focused_field_and_rename_keeps_history(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (sender, mut requests) = tokio::sync::mpsc::unbounded_channel();
    ui.session(|c, _, _| {
        c.frame.levels.session.id = Some("saved".into());
        c.frame.levels.session.persisted = true;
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
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().as_deref(),
        Some("my title")
    );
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
                assert!(ui.cx.debug_bounds("app-menu-1-0").is_some());
                ui.cx.simulate_keystrokes("escape escape");
                ui.step(|d, _, _| assert!(d.app_menu.is_none()));
            }
        }
    }
    ui.step(|d, _, cx| d.toggle_app_menu(cx));
    ui.cx.simulate_keystrokes("down right");
    #[cfg(debug_assertions)]
    assert!(ui.cx.debug_bounds("app-menu-1-0").is_some());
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
    let back = ui.cx.debug_bounds("settings-back").unwrap();
    assert!(back.top() >= ui.cx.debug_bounds("window-menu-0").unwrap().bottom());
    for menu in [
        "window-menu-0",
        "window-menu-1",
        "window-menu-2",
        "window-menu-3",
        "window-menu-4",
        "window-menu-5",
        "window-menu-6",
    ] {
        assert!(ui.cx.debug_bounds(menu).is_some());
    }
    let view = ui.cx.debug_bounds("window-menu-3").unwrap();
    ui.cx.simulate_click(view.center(), Default::default());
    assert!(ui.cx.debug_bounds("app-menu-1-0").is_some());
    ui.cx.simulate_keystrokes("escape");
    assert!(ui.cx.debug_bounds("settings-page").is_some());
}

#[cfg(all(windows, debug_assertions))]
#[gpui::test]
fn windows_menu_opens_beside_hovered_row(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let view = ui.cx.debug_bounds("window-menu-3").unwrap();
    ui.cx.simulate_click(view.center(), Default::default());
    let appearance = ui.cx.debug_bounds("app-menu-1-5").unwrap();
    ui.cx
        .simulate_mouse_move(appearance.center(), None, Default::default());
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    assert_eq!(ui.cx.debug_bounds("app-menu-1-5"), Some(appearance));
    let child = ui.cx.debug_bounds("app-menu-2-0").unwrap();
    assert!(child.left() >= appearance.right());
    assert_eq!(child.top(), appearance.top());
    ui.cx
        .simulate_mouse_move(child.center(), None, Default::default());
    let light = ui.cx.debug_bounds("app-menu-2-1").unwrap();
    ui.cx.simulate_click(light.center(), Default::default());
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
        session.frame.levels.session.id = Some("saved".into());
        session.frame.levels.session.persisted = true;
        session.frame.levels.session.title = Some("工作区 📦 Long conversation title ".repeat(20));
    });
    ui.advance_frame(0);
    let label = ui.cx.debug_bounds("session-title-label").unwrap();
    ui.cx
        .simulate_mouse_move(label.center(), None, Default::default());
    ui.advance_frame(1000);
    assert!(ui.cx.debug_bounds("hint").is_some());
    ui.cx
        .simulate_mouse_move(point(px(0.), px(0.)), None, Default::default());
    ui.advance_frame(160);
    assert!(ui.cx.debug_bounds("hint").is_none());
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
        session
            .composer
            .draft
            .update(cx, |f, cx| f.set("keep this draft".into(), cx));
        d.show_search(w, cx);
        d.focus.focus(w, cx);
    });
    ui.cx.simulate_keystrokes("enter");
    assert!(rx.try_recv().is_err());
    ui.session(|c, _, cx| assert_eq!(c.composer.draft.read(cx).text, "keep this draft"));
}
