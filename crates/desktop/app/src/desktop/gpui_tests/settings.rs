use super::{Dropdown, Section, TestAppContext, desktop};
#[cfg(debug_assertions)]
use super::{Key, Locale};
use crate::desktop::preferences::{GeneralControl, Setting};
use crate::runtime::preferences::General;
#[cfg(debug_assertions)]
use gpui::{px, size};

#[gpui::test]
fn search_settings_selects_a_row_and_escape_cancels_search(cx: &mut TestAppContext) {
    let (view, mut window) = desktop(cx);
    window.simulate_keystrokes("secondary-, secondary-f");
    window.simulate_input("FONT SIZE");
    view.read_with(&window, |d, cx| {
        assert_eq!(d.preferences.query(cx), "FONT SIZE");
        assert_eq!(d.settings_results(cx).len(), 1);
    });
    window.simulate_keystrokes("enter");
    view.read_with(&window, |d, cx| {
        assert_eq!(d.preferences.section, Some(Section::General));
        assert!(d.preferences.query(cx).is_empty());
        assert_eq!(
            GeneralControl::ALL[d.preferences.cursor.unwrap()].setting(),
            Setting::Size
        );
    });
    window.simulate_keystrokes("secondary-f");
    window.simulate_input("no-such-setting");
    window.simulate_keystrokes("enter escape");
    view.read_with(&window, |d, cx| {
        assert_eq!(d.preferences.section, Some(Section::General));
        assert!(d.preferences.query(cx).is_empty());
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn settings_navigation_and_form_stay_accessible_across_redraws(cx: &mut TestAppContext) {
    use serde_json::Value;
    let (view, mut window) = desktop(cx);
    window.simulate_accessibility_activation();
    window.simulate_keystrokes("secondary-,");
    for _ in 0..3 {
        view.update(&mut window, |_, cx| cx.notify());
        let tree: Value = window.update(|w, cx| {
            w.simulate_next_frame(cx);
            serde_json::from_str(&w.debug_a11y_tree_json().unwrap()).unwrap()
        });
        let labels = tree["nodes"]
            .as_object()
            .unwrap()
            .values()
            .filter_map(|node| node["aria"]["label"].as_str())
            .collect::<Vec<_>>();
        for key in [
            Key::BackToApp,
            Key::Shortcuts,
            Key::About,
            Key::RestoreWindow,
        ] {
            assert!(labels.contains(&Locale::En.get(key)), "{key:?} {labels:?}");
        }
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn settings_search_finds_current_pages_and_groups_in_all_languages(cx: &mut TestAppContext) {
    let (view, mut window) = desktop(cx);
    window.simulate_keystrokes("secondary-,");
    for lang in Locale::ALL {
        view.update(&mut window, |d, cx| {
            d.lang = lang;
            cx.set_global(lang);
            cx.notify();
        });
        window.update(|w, cx| w.simulate_next_frame(cx));
        for (key, expected) in [
            (Key::ModelsAndProviders, &[Section::Models][..]),
            (Key::ExecutionPermissions, &[Section::Config]),
            (Key::DiskUsage, &[Section::Storage]),
            (Key::About, &[Section::About]),
            (
                Key::Integrations,
                &[
                    Section::Plugins,
                    #[cfg(any(target_os = "macos", windows))]
                    Section::Browser,
                    Section::Mcp,
                ],
            ),
        ] {
            let search = window.debug_bounds("settings-search").unwrap();
            window.simulate_click(
                search.origin + gpui::point(px(15.), px(16.)),
                Default::default(),
            );
            window.update(|w, cx| {
                w.simulate_next_frame(cx);
                assert!(
                    view.read(cx)
                        .preferences
                        .search
                        .as_ref()
                        .unwrap()
                        .read(cx)
                        .focus
                        .is_focused(w)
                );
            });
            window.simulate_input(lang.get(key));
            view.read_with(&window, |d, cx| {
                assert_eq!(d.preferences.query(cx), lang.get(key));
                assert!(
                    d.settings_results(cx)
                        .iter()
                        .map(|r| r.section)
                        .eq(expected.iter().copied()),
                    "{lang:?} {key:?}"
                );
            });
            let clear = window.debug_bounds("clear-settings-search").unwrap();
            assert!(clear.is_contained_within(&search));
            window.simulate_click(clear.center(), Default::default());
            assert_eq!(window.debug_bounds("settings-search"), Some(search));
            assert!(
                window
                    .debug_bounds("settings-group-SettingsAgent")
                    .is_some()
            );
        }
    }
}

#[gpui::test]
fn font_search_maps_filtered_results_and_cancels_without_changes(cx: &mut TestAppContext) {
    let (view, mut window) = desktop(cx);
    window.simulate_keystrokes("secondary-,");
    view.update(&mut window, |d, cx| {
        d.open_dropdown(Dropdown::Font, cx);
        d.preferences.fonts = vec![
            "Arial".into(),
            "Noto Sans".into(),
            "Noto Serif".into(),
            "思源宋体".into(),
        ];
    });
    window.update(|w, cx| w.simulate_next_frame(cx));
    window.simulate_input("nOtO");
    view.read_with(&window, |d, cx| assert_eq!(d.font_options(cx), vec![2, 3]));
    window.simulate_keystrokes("down enter");
    view.read_with(&window, |d, cx| {
        assert_eq!(
            cx.global::<General>().font_family.as_deref(),
            Some("Noto Serif")
        );
        assert!(d.preferences.dropdown.is_none());
    });
    window.simulate_keystrokes("enter");
    window.simulate_input("unknown-font-name-000");
    window.simulate_keystrokes("enter");
    view.read_with(&window, |d, _| {
        assert_eq!(d.preferences.dropdown, Some(Dropdown::Font))
    });
    window.simulate_keystrokes("escape");
    view.read_with(&window, |d, cx| {
        assert_eq!(
            cx.global::<General>().font_family.as_deref(),
            Some("Noto Serif")
        );
        assert!(d.preferences.font_search.is_none());
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn modified_row_resets_only_that_preference(cx: &mut TestAppContext) {
    let (view, mut window) = desktop(cx);
    window.update(|_, cx| {
        cx.set_global(General {
            font_size: 19,
            expand_steps: true,
            ..General::default()
        })
    });
    window.simulate_keystrokes("secondary-,");
    let reset = window.debug_bounds("reset-FontSize").unwrap();
    window.simulate_click(reset.center(), Default::default());
    view.read_with(&window, |_, cx| {
        let g = cx.global::<General>();
        assert_eq!(g.font_size, General::default().font_size);
        assert!(g.expand_steps);
    });
    assert!(window.debug_bounds("reset-FontSize").is_none());
    assert!(window.debug_bounds("reset-Steps").is_some());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn settings_center_and_bound_the_form_in_all_languages(cx: &mut TestAppContext) {
    let (view, mut window) = desktop(cx);
    window.simulate_keystrokes("secondary-,");
    let minimum = crate::minimum_size();
    window.simulate_resize(minimum);
    let header_bottom = window.debug_bounds("settings-header").unwrap().bottom();
    for viewport in [
        minimum,
        // Exercise the Windows minimum body height (580 - 36 - 46) on other hosts too.
        #[cfg(not(windows))]
        size(minimum.width, header_bottom + px(498.)),
        size(minimum.width, px(680.)),
        size(minimum.width, header_bottom + px(648.)),
        size(px(1080.), px(760.)),
        size(px(1200.), px(760.)),
        size(px(1600.), px(960.)),
        size(px(1920.), px(1080.)),
        size(px(2560.), px(580.)),
        minimum,
    ] {
        window.simulate_resize(viewport);
        for lang in Locale::ALL {
            view.update(&mut window, |d, cx| {
                d.lang = lang;
                cx.set_global(lang);
                cx.notify()
            });
            window.update(|w, cx| w.simulate_next_frame(cx));
            let body = window.debug_bounds("settings-body").unwrap();
            let header = window.debug_bounds("settings-header").unwrap();
            let nav = window.debug_bounds("sidebar").unwrap();
            let back = window.debug_bounds("settings-back").unwrap();
            let search = window.debug_bounds("settings-search").unwrap();
            assert_eq!(nav.left(), px(0.));
            assert_eq!(nav.intersect(&back), back, "{lang:?} {nav:?}");
            assert!(back.bottom() < search.top());
            assert_eq!(back.left(), search.left());
            let mcp = window.debug_bounds("settings-section-Mcp").unwrap();
            let storage = window.debug_bounds("settings-section-Storage").unwrap();
            let about = window.debug_bounds("settings-section-About").unwrap();
            let extra_gap = (storage.top() - mcp.bottom()) - (about.top() - storage.bottom());
            assert_eq!(
                extra_gap,
                if viewport.height < px(680.) {
                    px(8.)
                } else {
                    px(12.)
                }
            );
            assert!((px(208.)..=px(260.)).contains(&nav.size.width));
            let available = viewport.width - nav.size.width - px(48.);
            assert!((body.size.width - available.min(px(840.))).abs() <= px(1.));
            if cfg!(target_os = "macos") {
                assert!(back.top() >= px(36.));
            }
            assert!((body.center().x - (viewport.width + nav.right()) / 2.).abs() <= px(1.));
            assert_eq!(header.left(), body.left());
            assert_eq!(header.right(), body.right());
            let mut bottom = body.top();
            for (group, controls) in [
                (
                    "settings-card-StartupGroup",
                    &["settings-dropdown-Mode", "restore-switch"][..],
                ),
                (
                    "settings-card-InterfaceGroup",
                    &[
                        "settings-dropdown-Language",
                        "appearance-control",
                        "settings-dropdown-Font",
                        "settings-dropdown-Preset",
                    ][..],
                ),
                (
                    "settings-card-MessageGroup",
                    &[
                        "size-control",
                        "settings-dropdown-Steps",
                        "settings-dropdown-Replies",
                    ][..],
                ),
            ] {
                let card = window.debug_bounds(group).unwrap();
                assert!(
                    card.intersect(&body) == card && card.top() > bottom,
                    "{lang:?} {group} {card:?} {body:?}"
                );
                assert!((card.center().x - body.center().x).abs() <= px(1.));
                bottom = card.bottom();
                for &label in controls {
                    let control = window.debug_bounds(label).unwrap();
                    assert!(
                        control.is_contained_within(&card)
                            && control.right() == card.right() - px(17.),
                        "{lang:?} {label} {control:?} {card:?}"
                    );
                }
            }
            view.read_with(&window, |d, _| {
                assert_eq!(
                    d.preferences.general_scroll.max_offset().y,
                    px(0.),
                    "{lang:?} {body:?}"
                );
            });
        }
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn find_and_reset_config_keeps_other_drafts(cx: &mut TestAppContext) {
    use crate::desktop::preferences::ConfigForm;
    use crate::runtime::settings::Values;
    let (view, mut window) = desktop(cx);
    window.simulate_keystrokes("secondary-,");
    view.update(&mut window, |d, cx| {
        let form = ConfigForm::new(Values::defaults(), cx);
        for (field, value) in form.fields.iter().zip(&form.defaults) {
            field.update(cx, |f, cx| f.set(value.clone(), cx));
        }
        form.fields[0].update(cx, |f, cx| f.set("123".into(), cx));
        form.fields[3].update(cx, |f, cx| f.set("90".into(), cx));
        d.preferences.config = Some(form);
        cx.notify();
    });
    window.simulate_keystrokes("secondary-f");
    window.simulate_input("compaction");
    window.simulate_keystrokes("enter");
    window.update(|w, cx| {
        let d = view.read(cx);
        assert_eq!(d.preferences.section, Some(Section::Config));
        assert!(
            d.preferences.config.as_ref().unwrap().fields[3]
                .read(cx)
                .focus
                .is_focused(w)
        );
    });
    let unit = window.debug_bounds("threshold-unit").unwrap();
    let input = window.debug_bounds("config-field-3").unwrap();
    assert!(unit.is_contained_within(&input));
    let reset = window.debug_bounds("reset-CompactThreshold").unwrap();
    window.simulate_click(reset.center(), Default::default());
    view.read_with(&window, |d, cx| {
        let form = d.preferences.config.as_ref().unwrap();
        assert_eq!(form.fields[3].read(cx).text, "80");
        assert_eq!(form.fields[0].read(cx).text, "123");
        assert!(form.dirty(cx) && !d.preferences.busy);
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn title_model_search_reveals_the_field_and_keyboard_controls(cx: &mut TestAppContext) {
    use crate::desktop::preferences::ConfigForm;
    use crate::runtime::settings::{TITLE_FIELD, Values};
    let (view, mut window) = desktop(cx);
    window.simulate_resize(crate::minimum_size());
    window.simulate_keystrokes("secondary-,");
    view.update(&mut window, |d, cx| {
        let form = ConfigForm::new(Values::defaults(), cx);
        for (field, value) in form.fields.iter().zip(&form.defaults) {
            field.update(cx, |f, cx| f.set(value.clone(), cx));
        }
        d.preferences.config = Some(form);
        cx.notify();
    });
    window.simulate_keystrokes("secondary-f");
    window.simulate_input("Session title model");
    window.simulate_keystrokes("enter");
    window.update(|w, cx| w.simulate_next_frame(cx));
    let field = window.debug_bounds("title-model-input").unwrap();
    window.update(|w, cx| {
        let prefs = &view.read(cx).preferences;
        let form = prefs.config.as_ref().unwrap();
        assert!(field.is_contained_within(&prefs.config_focus.scroll.bounds()));
        assert!(form.fields[TITLE_FIELD].read(cx).focus.is_focused(w));
        assert_eq!(form.fields[TITLE_FIELD].read(cx).text, "native");
    });
    window.simulate_keystrokes("tab");
    window.update(|w, cx| {
        assert_eq!(
            view.read(cx).preferences.config_focus.focused_button(w),
            Some("title-native")
        )
    });
    window.simulate_keystrokes("tab");
    window.update(|w, cx| {
        assert_eq!(
            view.read(cx).preferences.config_focus.focused_button(w),
            Some("title-off")
        )
    });
    // GPUI activates buttons on release. simulate_keystrokes only presses keys.
    let release = |key: &str, w: &mut gpui::Window, cx: &mut gpui::App| {
        use gpui::{InputEvent, KeyUpEvent, Keystroke};
        let keystroke = Keystroke::parse_with_os(key, cx.platform_info().os).unwrap();
        w.dispatch_event(KeyUpEvent { keystroke }.to_platform_input(), cx);
    };
    window.simulate_keystrokes("space");
    window.update(|w, cx| release("space", w, cx));
    view.read_with(&window, |d, cx| {
        let form = d.preferences.config.as_ref().unwrap();
        assert_eq!(form.fields[TITLE_FIELD].read(cx).text, "off");
        assert!(form.dirty(cx));
    });
    window.simulate_keystrokes("shift-tab enter");
    window.update(|w, cx| release("enter", w, cx));
    view.read_with(&window, |d, cx| {
        let form = d.preferences.config.as_ref().unwrap();
        assert_eq!(form.fields[TITLE_FIELD].read(cx).text, "native");
        assert!(!form.dirty(cx));
    });
}

#[cfg(all(debug_assertions, any(target_os = "macos", windows)))]
#[gpui::test]
fn browser_reset_preserves_other_permissions(cx: &mut TestAppContext) {
    let (view, mut window) = desktop(cx);
    window.simulate_keystrokes("secondary-,");
    view.update(&mut window, |d, cx| {
        d.show_section(Section::Browser, cx);
        d.toggle_browser_option(1, cx);
        d.toggle_browser_option(2, cx);
        d.toggle_browser_option(0, cx);
    });
    window.update(|w, cx| w.simulate_next_frame(cx));
    assert!(window.debug_bounds("reset-BrowserFiles").is_none());
    for label in ["reset-BrowserUse", "reset-BrowserFiles"] {
        let reset = window.debug_bounds(label).unwrap();
        window.simulate_click(reset.center(), Default::default());
    }
    view.read_with(&window, |_, cx| {
        let g = cx.global::<General>();
        assert!(g.browser_use && g.browser_files && !g.browser_screenshots);
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn font_search_survives_menu_scrolling_and_selects_chinese_result(cx: &mut TestAppContext) {
    let (view, mut window) = desktop(cx);
    window.simulate_keystrokes("secondary-,");
    let trigger = window.debug_bounds("settings-dropdown-Font").unwrap();
    window.simulate_click(trigger.center(), Default::default());
    view.update(&mut window, |d, cx| {
        d.preferences.fonts = (0..100)
            .map(|i| format!("Font {i}"))
            .chain(["思源宋体".into()])
            .collect();
        cx.notify();
    });
    window.update(|w, cx| w.simulate_next_frame(cx));
    let search = window.debug_bounds("font-search").unwrap();
    window.simulate_keystrokes("up");
    assert_eq!(window.debug_bounds("font-search").unwrap(), search);
    window.simulate_input("思源");
    assert_eq!(window.debug_bounds("font-search").unwrap(), search);
    let choice = window.debug_bounds("settings-choice-0").unwrap();
    window.simulate_click(choice.center(), Default::default());
    view.read_with(&window, |_, cx| {
        assert_eq!(
            cx.global::<General>().font_family.as_deref(),
            Some("思源宋体")
        )
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn appearance_segments_keep_their_positions_when_switching_themes(cx: &mut TestAppContext) {
    use crate::runtime::preferences::Appearance;
    let (view, mut window) = desktop(cx);
    window.simulate_keystrokes("secondary-,");
    let bounds = window.debug_bounds("appearance-control").unwrap();
    for (label, appearance) in [
        ("appearance-Dark", Appearance::Dark),
        ("appearance-Light", Appearance::Light),
        ("appearance-System", Appearance::System),
    ] {
        let button = window.debug_bounds(label).unwrap();
        assert!(button.is_contained_within(&bounds));
        window.simulate_click(button.center(), Default::default());
        view.read_with(&window, |_, cx| {
            assert_eq!(cx.global::<General>().appearance, appearance)
        });
        assert_eq!(window.debug_bounds("appearance-control").unwrap(), bounds);
    }
}

#[test]
fn general_keyboard_order_follows_visible_settings() {
    let mut items = GeneralControl::ALL.map(GeneralControl::setting).to_vec();
    items.dedup();
    assert!(items.into_iter().eq(Setting::general_items()));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn storage_chart_and_cleanup_fit_in_all_languages(cx: &mut TestAppContext) {
    use crate::runtime::{preferences::Appearance, storage::Report};
    let (view, mut window) = desktop(cx);
    window.simulate_accessibility_activation();
    window.simulate_keystrokes("secondary-, secondary-f");
    window.simulate_input("disk usage");
    window.simulate_keystrokes("enter");
    view.update(&mut window, |d, cx| {
        assert_eq!(d.preferences.section, Some(Section::Storage));
        let state = &mut d.preferences.storage;
        state.pending = None;
        state.report = Some(Box::new(Report {
            sizes: [600, 300, 10, 10, 10, 10, 10, 40, 10],
            ..Report::default()
        }));
        cx.notify();
    });
    for viewport in [
        crate::minimum_size(),
        size(px(1080.), px(760.)),
        size(px(1920.), px(1080.)),
    ] {
        window.simulate_resize(viewport);
        for appearance in [Appearance::Light, Appearance::Dark] {
            for lang in Locale::ALL {
                view.update(&mut window, |d, cx| {
                    d.lang = lang;
                    cx.set_global(lang);
                    cx.set_global(General {
                        appearance,
                        ..General::default()
                    });
                    cx.notify();
                });
                window.update(|w, cx| {
                    w.simulate_next_frame(cx);
                    assert!(w.is_a11y_active());
                });
                let body = window.debug_bounds("settings-body").unwrap();
                for selector in [
                    "storage-chart",
                    "storage-reload",
                    "storage-clean-CacheAndLogs",
                    "storage-clean-Runs",
                ] {
                    let control = window.debug_bounds(selector).expect(selector);
                    assert!(
                        control.is_contained_within(&body),
                        "{lang:?} {selector} {control:?} {body:?}"
                    );
                }
                let mut width = |id| window.debug_bounds(id).unwrap().size.width;
                let sessions = width("storage-bar-Sessions");
                assert!(sessions > px(0.));
                assert!((sessions - width("storage-bar-Traces") * 2.).abs() <= px(2.));
                assert!(width("storage-bar-Cli") > width("storage-bar-Config"));
            }
        }
    }
    window.simulate_keystrokes("tab tab");
    view.read_with(&window, |d, _| assert_eq!(d.preferences.cursor, Some(0)));
}

#[gpui::test]
fn storage_accessibility_tracks_categories_across_reordering(cx: &mut TestAppContext) {
    use super::Key;
    use crate::runtime::storage::{Category, Report};
    use serde_json::Value;
    use std::collections::BTreeMap;

    let (view, mut window) = desktop(cx);
    window.simulate_keystrokes("secondary-,");
    view.update(&mut window, |d, cx| d.show_section(Section::Storage, cx));
    window.simulate_accessibility_activation();
    let mut previous = None;
    for (sessions, cli, expected) in [
        (0, 0, "0 B · 0%"),
        (600, 400, "600 B · 60.0%"),
        (400, 600, "400 B · 40.0%"),
    ] {
        view.update(&mut window, |d, cx| {
            let state = &mut d.preferences.storage;
            state.pending = None;
            let mut report = Report::default();
            report.sizes[Category::Sessions as usize] = sessions;
            report.sizes[Category::Cli as usize] = cli;
            state.report = Some(Box::new(report));
            cx.notify();
        });
        let tree: Value = window.update(|w, cx| {
            w.simulate_next_frame(cx);
            serde_json::from_str(&w.debug_a11y_tree_json().unwrap()).unwrap()
        });
        let meters = tree["nodes"]
            .as_object()
            .unwrap()
            .values()
            .filter(|node| node["aria"]["role"] == "Meter")
            .map(|node| {
                (
                    node["aria"]["label"].as_str().unwrap().to_owned(),
                    node["accesskit_id"].as_str().unwrap().to_owned(),
                )
            })
            .collect::<BTreeMap<_, _>>();
        assert_eq!(meters.len(), Category::ALL.len());
        for key in [Key::StorageConfig, Key::StorageCli] {
            assert!(meters.contains_key(super::Locale::En.get(key)));
        }
        let label = super::Locale::En.get(Key::StorageSessions);
        assert!(
            tree["nodes"].as_object().unwrap().values().any(|node| {
                node["aria"]["label"] == label && node["aria"]["value"] == expected
            })
        );
        if let Some(before) = previous {
            assert_eq!(meters, before);
        }
        previous = Some(meters);
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn permission_defaults_are_editable_separately_from_session_grants(cx: &mut TestAppContext) {
    use crate::desktop::preferences::ConfigForm;
    use crate::runtime::settings::Values;
    let (view, mut window) = desktop(cx);
    window.simulate_resize(size(px(1100.), px(1200.)));
    window.simulate_keystrokes("secondary-,");
    view.update(&mut window, |d, cx| {
        let form = ConfigForm::new(Values::defaults(), cx);
        for (field, value) in form.fields.iter().zip(&form.defaults) {
            field.update(cx, |f, cx| f.set(value.clone(), cx));
        }
        d.preferences.config = Some(form);
        d.show_section(Section::Config, cx);
    });
    for id in [
        "default-read-only",
        "default-never",
        "default-sandbox",
        "default-host-once",
        "default-full-access",
    ] {
        let pos = window
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"))
            .center();
        window.simulate_click(pos, Default::default());
    }
    view.read_with(&window, |d, cx| {
        let form = d.preferences.config.as_ref().unwrap();
        let p = form.permissions;
        assert!(form.dirty(cx));
        assert_eq!(p.profile, Some(oven_app::config::StartupProfile::ReadOnly));
        assert_eq!(p.sandbox, Some(oven_app::config::SandboxPolicy::On));
        assert_eq!(p.approval, Some(oven_app::ApprovalMode::Never));
        assert_eq!(p.allow_host_exception, Some(true));
        assert_eq!(p.allow_full_access, Some(true));
    });
    for (id, expected) in [
        ("default-host-off", Some(false)),
        ("default-host-limited", None),
    ] {
        let pos = window.debug_bounds(id).unwrap().center();
        window.simulate_click(pos, Default::default());
        view.read_with(&window, |d, _| {
            let form = d.preferences.config.as_ref().unwrap();
            assert_eq!(form.permissions.allow_host_exception, expected);
        });
    }
}
