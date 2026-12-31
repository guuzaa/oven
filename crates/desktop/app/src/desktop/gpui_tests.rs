#[cfg(debug_assertions)]
mod activity_details;
#[cfg(debug_assertions)]
mod agent_workbench;
mod cache;
#[cfg(debug_assertions)]
mod composer_commands;
mod draft_recovery;
mod events;
pub(super) mod fixture;
#[cfg(debug_assertions)]
mod inline;
#[cfg(debug_assertions)]
mod long_transcript;
mod menus;
#[cfg(debug_assertions)]
mod model_interactions;
#[cfg(debug_assertions)]
mod notice_races;
#[cfg(debug_assertions)]
mod outline_preview;
#[cfg(debug_assertions)]
mod permission_recovery;
mod providers;
mod questions;
mod reading;
#[cfg(debug_assertions)]
mod scrollbar;
#[cfg(debug_assertions)]
mod sending;
mod session_view;
mod sessions;
mod settings;
#[cfg(debug_assertions)]
mod side_chat;
#[cfg(debug_assertions)]
mod task_routes;
#[cfg(debug_assertions)]
mod visual_results;
mod workbench;

use crate::model::{Block, BlockKind};
use events::{UNDO, key};
use fixture::Ui;

use oven_app::{AnswerResponse, AppPhase, Command, TurnId, UserRequestId, UserResponse};

use super::{
    Desktop, Dropdown, Item, Key, LocalSessionId, Locale, Panel, Section, Session, Workers, menu,
    runtime,
};
use gpui::{
    Context, Entity, EntityInputHandler, KeyDownEvent, Keystroke, TestAppContext,
    VisualTestContext, Window, point, px,
};
use std::sync::Arc;
use tokio::sync::oneshot;

fn ready<T>(value: T) -> oneshot::Receiver<T> {
    let (tx, rx) = oneshot::channel();
    assert!(tx.send(value).is_ok());
    rx
}

fn desktop(cx: &mut TestAppContext) -> (Entity<Desktop>, VisualTestContext) {
    cx.update(|cx| {
        cx.set_app_identity(crate::launch::APP_ID, "Oven");
        super::commands::install(cx)
    });
    cx.set_global(Locale::En);
    cx.set_global(runtime::preferences::General::default());
    cx.set_global(runtime::preferences::Layout::default());
    // Supply empty startup results without reading the user's workspaces or preferences.
    let startup = runtime::Startup {
        opening: ready(None),
        recent: ready(vec![]),
        history: ready(Ok(Default::default())),
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let workers = Arc::new(Workers::new(rt));
    let window = cx.open_window(crate::minimum_size(), |w, cx| {
        Desktop::new(workers, startup, Default::default(), w, cx)
    });
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    (window.root(&mut cx).unwrap(), cx)
}

#[gpui::test]
fn window_options_use_the_saved_size_before_opening(cx: &mut TestAppContext) {
    use crate::launch::{minimum_size, window_options};
    use gpui::size;

    cx.update(|cx| {
        let initial = |check, restored| {
            window_options(check, restored, None, false, cx)
                .window_bounds
                .unwrap()
                .get_bounds()
                .size
        };
        assert_eq!(initial(false, None), size(px(1080.), px(760.)));
        for check in [false, true] {
            let options = window_options(check, Some(minimum_size()), None, true, cx);
            assert_eq!(
                matches!(
                    options.window_bounds,
                    Some(gpui::WindowBounds::Maximized(_))
                ),
                cfg!(windows) && !check
            );
        }
        for saved in [size(px(900.), px(620.)), size(px(1400.), px(920.))] {
            assert_eq!(initial(false, Some(saved)), saved);
            assert_eq!(initial(true, Some(saved)), minimum_size());
        }
        assert_eq!(
            initial(false, Some(size(px(300.), px(200.)))),
            minimum_size()
        );
        let screen = cx.primary_display().unwrap().visible_bounds().size;
        assert_eq!(initial(false, Some(screen + screen)), screen);
    });
}

#[gpui::test]
fn window_restore_tracks_connected_display_and_falls_back_after_disconnect(
    cx: &mut TestAppContext,
) {
    use crate::launch::window_options;
    let secondary = gpui::DisplayId::new(2);
    cx.simulate_display_added(secondary, None);
    let saved = cx.update(|cx| {
        let display = cx.find_display(secondary).unwrap();
        let id = display.uuid().unwrap();
        let options = window_options(false, None, Some(id), false, cx);
        assert_eq!(options.display_id, Some(secondary));
        assert_eq!(
            options.window_bounds.unwrap().get_bounds().center(),
            display.visible_bounds().center()
        );
        assert_eq!(
            window_options(true, None, Some(id), false, cx).display_id,
            None
        );
        id
    });
    cx.simulate_display_removed(secondary);
    cx.update(|cx| {
        let work = cx.primary_display().unwrap().visible_bounds();
        let options = window_options(false, Some(work.size + work.size), Some(saved), false, cx);
        assert_eq!(options.display_id, None);
        assert_eq!(options.window_bounds.unwrap().get_bounds(), work);
    });
}

#[gpui::test]
fn workspace_menu_wraps_and_escape_dismisses(cx: &mut TestAppContext) {
    let (desktop, mut cx) = desktop(cx);
    // Given a workspace context menu with no selection.
    desktop.update(&mut cx, |d, cx| {
        d.show_menu(
            point(px(24.), px(80.)),
            menu::Subject::Workspace("project".into()),
        );
        cx.notify();
    });

    // When navigating backwards, then forwards.
    cx.simulate_keystrokes("up");
    desktop.read_with(&cx, |d, _| {
        assert_eq!(
            d.menu.as_ref().unwrap().selected,
            Some(Key::DeleteWorkspace)
        )
    });
    cx.simulate_keystrokes("tab");
    desktop.read_with(&cx, |d, _| {
        assert_eq!(d.menu.as_ref().unwrap().selected, Some(Key::New))
    });

    // Then Escape dismisses the menu.
    cx.simulate_keystrokes("escape");
    desktop.read_with(&cx, |d, _| assert!(d.menu.is_none()));
}

#[gpui::test]
fn about_links_work_before_opening_a_project(cx: &mut TestAppContext) {
    let (desktop, mut cx) = desktop(cx);
    cx.simulate_keystrokes("secondary-, up enter");
    desktop.read_with(&cx, |d, _| {
        assert_eq!(d.preferences.section, Some(Section::About))
    });
    cx.simulate_keystrokes("tab enter");
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://oven.paulden.site")
    );
    cx.simulate_keystrokes("tab enter");
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://github.com/guuzaa/oven")
    );
    desktop.update(&mut cx, |d, cx| {
        d.preferences.update = runtime::update::Update::Unsupported;
        cx.notify();
    });
    cx.simulate_keystrokes("tab tab enter");
    desktop.read_with(&cx, |d, _| {
        assert!(matches!(
            d.preferences.update,
            runtime::update::Update::Checking
        ))
    });
    cx.simulate_keystrokes("escape enter");
    desktop.read_with(&cx, |d, _| {
        assert_eq!(d.preferences.section, Some(Section::About))
    });
}

fn downloaded_update(root: &std::path::Path) -> runtime::update::Ready {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(runtime::update::tests::sample(&root.join("updates"), "abc"))
        .unwrap()
}

#[gpui::test]
fn about_download_can_be_deferred_without_opening_browser(cx: &mut TestAppContext) {
    use runtime::update::Update;
    let dir = tempfile::tempdir().unwrap();
    let ready = downloaded_update(dir.path());
    let (desktop, mut cx) = desktop(cx);
    cx.simulate_keystrokes("secondary-, up enter");
    desktop.update(&mut cx, |d, cx| {
        d.preferences.update = Update::Ready(ready);
        cx.notify();
    });
    for _ in 0..2 {
        cx.simulate_keystrokes("up enter");
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Cancel");
        cx.simulate_keystrokes("escape enter");
        desktop.read_with(&cx, |d, _| {
            assert!(matches!(d.preferences.update, Update::Ready(_)))
        });
        assert!(cx.opened_url().is_none());
    }
}

#[gpui::test]
fn about_auto_updates_check_immediately_and_stop_when_disabled(cx: &mut TestAppContext) {
    use runtime::{preferences::General, update::Update};
    use std::time::Duration;
    let (desktop, mut cx) = desktop(cx);
    cx.simulate_keystrokes("secondary-, up enter up up enter");
    desktop.update(&mut cx, |d, cx| {
        assert!(cx.global::<General>().auto_download_updates);
        assert!(matches!(d.preferences.update, Update::Checking));
        d.preferences.update = Update::Failed;
    });
    cx.executor().advance_clock(Duration::from_hours(6));
    cx.run_until_parked();
    desktop.read_with(&cx, |d, _| {
        assert!(matches!(d.preferences.update, Update::Checking))
    });
    cx.simulate_keystrokes("enter");
    desktop.update(&mut cx, |d, cx| {
        assert!(!cx.global::<General>().auto_download_updates);
        d.preferences.update = Update::Current;
    });
    cx.executor().advance_clock(Duration::from_hours(6));
    cx.run_until_parked();
    desktop.read_with(&cx, |d, _| {
        assert!(matches!(d.preferences.update, Update::Current))
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn about_auto_download_shows_sidebar_install_only_when_ready(cx: &mut TestAppContext) {
    use runtime::{
        preferences::{Appearance, General},
        update::{Update, tests::package},
    };
    let dir = tempfile::tempdir().unwrap();
    let (desktop, mut cx) = desktop(cx);
    cx.simulate_keystrokes("secondary-, up enter");
    desktop.update(&mut cx, |d, _| {
        d.preferences.update = Update::Available(package())
    });
    let toggle = cx.debug_bounds("auto-download-updates").unwrap();
    cx.simulate_click(toggle.center(), Default::default());
    desktop.read_with(&cx, |d, cx| {
        assert!(cx.global::<General>().auto_download_updates);
        assert!(matches!(d.preferences.update, Update::Downloading(0)));
    });
    cx.simulate_keystrokes("escape escape");
    assert!(cx.debug_bounds("usage-nav").is_some());
    assert!(cx.debug_bounds("install-update").is_none());
    let indicator = cx.debug_bounds("download-update").unwrap();
    cx.simulate_click(indicator.center(), Default::default());
    assert!(!cx.has_pending_prompt());
    cx.simulate_accessibility_activation();
    for percent in [42, 99, 100] {
        desktop.update(&mut cx, |d, cx| {
            d.preferences.update = Update::Downloading(percent);
            cx.notify();
        });
        let tree: serde_json::Value = cx.update(|w, cx| {
            w.simulate_next_frame(cx);
            serde_json::from_str(&w.debug_a11y_tree_json().unwrap()).unwrap()
        });
        assert!(tree["nodes"].as_object().unwrap().values().any(|node| {
            let aria = &node["aria"];
            aria["role"] == "ProgressIndicator"
                && aria["label"] == Locale::En.get(Key::DownloadingUpdate)
                && aria["numeric_value"] == f64::from(percent)
        }));
        assert_eq!(cx.debug_bounds("download-update"), Some(indicator));
        assert!(cx.debug_bounds("install-update").is_none());
    }
    desktop.update(&mut cx, |d, cx| {
        d.preferences.update = Update::Ready(downloaded_update(dir.path()));
        cx.notify();
    });
    cx.update(|w, cx| w.simulate_next_frame(cx));
    assert!(cx.debug_bounds("download-update").is_none());
    assert_eq!(cx.debug_bounds("install-update"), Some(indicator));
    assert!(!cx.has_pending_prompt());
    for appearance in [Appearance::Light, Appearance::Dark] {
        desktop.update(&mut cx, |d, cx| {
            let mut g = cx.global::<General>().clone();
            g.appearance = appearance;
            d.apply_general(g, cx);
        });
        for size in [crate::minimum_size(), gpui::size(px(1080.), px(760.))] {
            cx.simulate_resize(size);
            cx.update(|w, cx| w.simulate_next_frame(cx));
            let sidebar = cx.debug_bounds("sidebar").unwrap();
            let usage = cx.debug_bounds("usage-nav").unwrap();
            let install = cx.debug_bounds("install-update").unwrap();
            let dot = cx.debug_bounds("update-dot").unwrap();
            assert_eq!(dot.size, gpui::size(px(6.), px(6.)));
            assert!(dot.is_contained_within(&install));
            assert!(dot.left() > install.center().x && dot.bottom() < install.center().y);
            assert!(install.is_contained_within(&sidebar));
            assert!(usage.right() < install.left());
            assert_eq!(usage.center().y, install.center().y);
            cx.simulate_click(dot.center(), Default::default());
            assert!(cx.has_pending_prompt());
            cx.simulate_prompt_answer("Cancel");
        }
        if appearance == Appearance::Light {
            desktop.update(&mut cx, fixture::add_session);
        }
    }
    desktop.update(&mut cx, |d, cx| {
        d.preferences.update = Update::InstallFailed;
        cx.notify();
    });
    cx.update(|w, cx| w.simulate_next_frame(cx));
    assert!(cx.debug_bounds("install-update").is_none());
}

#[gpui::test]
fn about_update_menu_starts_check_without_project(cx: &mut TestAppContext) {
    let (desktop, mut cx) = desktop(cx);
    cx.dispatch_action(super::commands::CheckUpdates);
    desktop.read_with(&cx, |d, _| {
        assert_eq!(d.preferences.section, Some(Section::About));
        assert!(matches!(
            d.preferences.update,
            runtime::update::Update::Checking
        ));
    });
}

// GPUI records the bounds needed for layout and click tests only in debug builds.
#[cfg(debug_assertions)]
#[gpui::test]
fn about_links_fit_and_accept_clicks(cx: &mut TestAppContext) {
    use crate::runtime::preferences::{Appearance, General};
    let (desktop, mut cx) = desktop(cx);
    cx.simulate_keystrokes("secondary-, up enter");
    for appearance in [Appearance::Light, Appearance::Dark] {
        cx.update(|_, cx| {
            cx.set_global(General {
                appearance,
                ..Default::default()
            })
        });
        for size in [crate::minimum_size(), gpui::size(px(1080.), px(760.))] {
            cx.simulate_resize(size);
            cx.update(|w, cx| w.simulate_next_frame(cx));
            let site = cx.debug_bounds("about-link-0").unwrap();
            let repo = cx.debug_bounds("about-link-1").unwrap();
            let toggle = cx.debug_bounds("auto-download-updates").unwrap();
            let update = cx.debug_bounds("about-update").unwrap();
            assert!(repo.bottom() <= toggle.top() && toggle.bottom() <= update.top());
            assert!(update.bottom() <= size.height);
            assert!(site.bottom() <= repo.top() && repo.bottom() <= size.height);
            for state in [
                runtime::update::Update::Checking,
                runtime::update::Update::Downloading(65),
                runtime::update::Update::Installing,
                runtime::update::Update::Idle,
            ] {
                let downloading = matches!(state, runtime::update::Update::Downloading(_));
                desktop.update(&mut cx, |d, cx| {
                    d.preferences.update = state;
                    cx.notify();
                });
                cx.update(|w, cx| {
                    w.simulate_next_frame(cx);
                    let scale = w.scale_factor();
                    let center = point(update.right() - px(24.), update.center().y);
                    let ring = w.painted_quads().iter().any(|quad| {
                        quad.bounds.center() == center.scale(scale)
                            && quad.bounds.size == gpui::size(px(16.), px(16.)).scale(scale)
                            && quad.border_widths.top == px(2.).scale(scale)
                            && quad.corner_radii.top_left == px(8.).scale(scale)
                    });
                    assert_eq!(ring, downloading);
                });
                assert_eq!(cx.debug_bounds("about-update"), Some(update));
            }
        }
    }
    let repo = cx.debug_bounds("about-link-1").unwrap();
    cx.simulate_click(repo.center(), Default::default());
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://github.com/guuzaa/oven")
    );
    desktop.update(&mut cx, |d, cx| {
        d.preferences.update =
            runtime::update::Update::Available(runtime::update::tests::package());
        cx.notify();
    });
    cx.update(|w, cx| w.simulate_next_frame(cx));
    let update = cx.debug_bounds("about-update").unwrap();
    cx.simulate_click(update.center(), Default::default());
    cx.simulate_click(update.center(), Default::default());
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://github.com/guuzaa/oven")
    );
    desktop.read_with(&cx, |d, _| {
        assert!(matches!(
            d.preferences.update,
            runtime::update::Update::Downloading(0)
        ))
    });
}

#[gpui::test]
fn settings_escape_returns_one_level_at_a_time(cx: &mut TestAppContext) {
    let (desktop, mut cx) = desktop(cx);
    // Given the mode dropdown in General settings.
    cx.simulate_keystrokes("secondary-,");
    cx.simulate_keystrokes("down enter down enter");
    desktop.read_with(&cx, |d, _| {
        assert_eq!(d.preferences.dropdown, Some(Dropdown::Mode))
    });

    // When the user moves to another mode and cancels.
    cx.simulate_keystrokes("down escape");

    // Then the default is unchanged and each Escape returns one level.
    desktop.read_with(&cx, |d, cx| {
        assert_eq!(d.preferences.dropdown, None);
        assert_eq!(d.preferences.section, Some(Section::General));
        assert_eq!(d.preferences.cursor, Some(0));
        assert_eq!(cx.global::<runtime::preferences::General>().mode, None);
    });
    cx.simulate_keystrokes("escape");
    desktop.read_with(&cx, |d, _| {
        assert!(d.preferences.open);
        assert_eq!(d.preferences.section, None);
        assert_eq!(d.preferences.cursor, Some(0));
    });
    cx.simulate_keystrokes("escape");
    desktop.read_with(&cx, |d, _| assert!(!d.preferences.open));
}

#[gpui::test]
fn usage_opens_outside_settings_and_preserves_the_session(cx: &mut TestAppContext) {
    use super::usage::PERIODS;
    let mut ui = Ui::new(cx);
    let active = ui.step(|d, _, _| d.active);
    ui.cx.simulate_keystrokes("secondary-shift-u");
    ui.step(|d, _, _| {
        assert!(!d.in_settings());
        assert_eq!(PERIODS[d.usage.as_ref().unwrap().period], Key::UsageWeek);
    });
    ui.cx.simulate_keystrokes("right");
    ui.step(|d, _, _| {
        let panel = d.usage.as_mut().unwrap();
        assert_eq!(PERIODS[panel.period], Key::UsageMonth);
        panel.data = Some(Err(Key::UsageFailed.into()));
    });
    ui.cx.simulate_keystrokes("r");
    ui.step(|d, _, _| assert_eq!(PERIODS[d.usage.as_ref().unwrap().period], Key::UsageMonth));
    ui.cx.simulate_keystrokes("left left");
    ui.step(|d, _, _| assert_eq!(PERIODS[d.usage.as_ref().unwrap().period], Key::NoteAll));
    ui.cx.simulate_keystrokes("escape");
    ui.step(|d, w, cx| {
        assert!(d.usage.is_none());
        assert_eq!(d.active, active);
        assert!(
            d.sessions[&active.unwrap()]
                .composer
                .draft
                .read(cx)
                .focus
                .is_focused(w)
        );
    });
    ui.cx.simulate_keystrokes("secondary-shift-u");
    ui.step(|d, _, _| assert_eq!(PERIODS[d.usage.as_ref().unwrap().period], Key::UsageWeek));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn usage_controls_accept_clicks_and_long_lists_fit(cx: &mut TestAppContext) {
    use crate::runtime::preferences::{Appearance, General};
    use oven_app::trace::{ModelUsage, UsageSummary};
    let mut ui = Ui::new(cx);
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    let nav = ui.cx.debug_bounds("usage-nav").unwrap();
    let settings = ui.cx.debug_bounds("settings-nav").unwrap();
    assert_eq!(settings.center().y, nav.center().y);
    assert!(settings.right() < nav.left());
    let sidebar = ui.cx.debug_bounds("sidebar").unwrap();
    assert!(settings.left() > sidebar.center().x);
    assert_eq!(nav.size, gpui::size(px(34.), px(34.)));
    assert_eq!(settings.size, nav.size);
    ui.cx.simulate_click(nav.center(), Default::default());
    ui.step(|d, _, _| {
        assert!(!d.in_settings());
        let panel = d.usage.as_mut().unwrap();
        assert_eq!(panel.period, 0);
        let sample = |days: u64, models: u64| UsageSummary {
            trend: (0..days)
                .map(|i| oven_app::trace::UsageInterval {
                    start_ms: (19000 + i) * 86_400_000,
                    end_ms: (19001 + i) * 86_400_000,
                    tokens: if i == days - 1 {
                        models * 1_000_001_000
                    } else {
                        0
                    },
                })
                .collect(),
            input: models * 1_000_000_000,
            cached: Some((models - 1) * 500_000_000),
            missing_cache: true,
            output: models * 1000,
            rows: (0..models)
                .map(|i| ModelUsage {
                    model: format!("provider/long-model-name-with-a-version-suffix-{i}"),
                    sent: 1_000_000_000,
                    cached: (i != 0).then_some(500_000_000),
                    missing_cache: i == 0,
                    received: 1000,
                })
                .collect(),
        };
        panel.data = Some(Ok([
            sample(7, 1),
            sample(30, 12),
            sample(30, 12),
            sample(30, 12),
        ]));
    });
    assert!(ui.cx.debug_bounds("usage-interval-6").is_some());
    assert!(ui.cx.debug_bounds("usage-interval-7").is_none());
    ui.cx.simulate_keystrokes("right");
    for appearance in [Appearance::Light, Appearance::Dark] {
        ui.cx.update(|_, cx| {
            cx.set_global(General {
                appearance,
                ..Default::default()
            })
        });
        for size in [crate::minimum_size(), gpui::size(px(1080.), px(760.))] {
            ui.cx.simulate_resize(size);
            ui.cx.update(|w, cx| w.simulate_next_frame(cx));
            let dialog = ui.cx.debug_bounds("usage-dialog").unwrap();
            let list = ui.cx.debug_bounds("usage-list").unwrap();
            let last = ui.cx.debug_bounds("usage-interval-29").unwrap();
            let date = ui.cx.debug_bounds("usage-x-29").unwrap();
            let zero = ui.cx.debug_bounds("usage-y-0").unwrap();
            let top = ui.cx.debug_bounds("usage-y-4").unwrap();
            assert!(date.top() > last.bottom() && date.bottom() < list.top());
            assert!((date.center().x - last.center().x).abs() <= px(1.));
            assert!((zero.center().y - last.bottom()).abs() <= px(1.));
            assert!((top.center().y - last.top()).abs() <= px(1.));
            let rate = ui.cx.debug_bounds("usage-hit-rate").unwrap();
            assert!(last.size.width > px(0.) && last.right() < rate.left());
            assert!(last.bottom() < list.top() && rate.bottom() < list.top());
            assert!(dialog.size.width <= size.width && dialog.size.height <= size.height);
            assert!(
                list.size.height > px(150.) && list.bottom() <= dialog.bottom(),
                "{list:?} in {dialog:?}"
            );
        }
    }
    let week = ui.cx.debug_bounds("usage-period-0").unwrap();
    ui.cx.simulate_click(week.center(), Default::default());
    ui.step(|d, _, _| {
        let panel = d.usage.as_ref().unwrap();
        assert_eq!(panel.period, 0);
        let week = &panel.data.as_ref().unwrap().as_ref().unwrap()[panel.period];
        assert_eq!(
            week.input + week.output,
            week.trend.iter().map(|i| i.tokens).sum::<u64>()
        );
    });
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    let dialog = ui.cx.debug_bounds("usage-dialog").unwrap();
    let list = ui.cx.debug_bounds("usage-list").unwrap();
    assert_eq!(list.size.height, px(54.));
    assert!(dialog.bottom() - list.bottom() <= px(16.));
    ui.cx.simulate_keystrokes("right");
    ui.step(|d, _, _| assert_eq!(d.usage.as_ref().unwrap().period, 1));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn welcome_opens_a_folder_and_cancel_keeps_it_available(cx: &mut TestAppContext) {
    let (view, mut window) = desktop(cx);
    for lang in Locale::ALL {
        view.update(&mut window, |s, cx| {
            s.lang = lang;
            cx.set_global(lang);
            cx.notify();
        });
        window.update(|w, cx| w.simulate_next_frame(cx));
        let button = window.debug_bounds("open-workspace").unwrap();
        let sidebar = window.debug_bounds("sidebar").unwrap();
        assert!(button.left() > sidebar.right() && button.right() <= crate::minimum_size().width);
        assert!(window.debug_bounds("composer").is_none());
        assert!(
            window
                .debug_bounds("usage-nav")
                .unwrap()
                .is_contained_within(&sidebar)
        );
        window.simulate_click(button.center(), Default::default());
        assert!(cx.did_prompt_for_paths());
        cx.simulate_path_prompt_response(|options| {
            assert!(options.directories && !options.files && !options.multiple);
            None
        });
        window.run_until_parked();
        view.read_with(&window, |s, _| assert!(s.active.is_none()));
    }
}

#[gpui::test]
fn interface_font_can_be_selected_and_reset(cx: &mut TestAppContext) {
    use runtime::preferences::General;
    let (view, mut window) = desktop(cx);
    window.simulate_keystrokes("secondary-, down enter tab tab tab tab tab tab tab tab enter");
    view.update(&mut window, |d, cx| {
        assert_eq!(d.preferences.dropdown, Some(Dropdown::Font));
        // Test platforms may have no installed fonts.
        d.preferences.fonts = vec!["Arial".into()];
        cx.notify();
    });
    window.simulate_keystrokes("down enter");
    view.read_with(&window, |_, cx| {
        assert_eq!(cx.global::<General>().font_family.as_deref(), Some("Arial"));
    });
    window.simulate_keystrokes("enter");
    view.update(&mut window, |d, cx| {
        d.choose_option(0, cx);
        assert_eq!(cx.global::<General>().font_family, None);
    });
}

#[gpui::test]
fn general_settings_keyboard_reaches_all_rows_and_skips_disabled_sizes(cx: &mut TestAppContext) {
    use runtime::preferences::{Appearance, General};
    let (view, mut window) = desktop(cx);
    window.simulate_keystrokes("secondary-, down enter tab tab tab tab tab enter");
    view.read_with(&window, |_, cx| {
        assert_eq!(cx.global::<General>().appearance, Appearance::Light)
    });
    window.simulate_keystrokes("tab tab enter down enter");
    view.read_with(&window, |_, cx| {
        let g = cx.global::<General>();
        assert_eq!(g.preset, oven_ui::Preset::Bay);
        assert_eq!(g.appearance, Appearance::Light);
    });
    window.simulate_keystrokes("tab tab enter");
    view.read_with(&window, |_, cx| {
        assert_eq!(
            cx.global::<General>().font_size,
            General::default().font_size - 1
        )
    });
    window.simulate_keystrokes("tab tab enter down enter tab enter down enter");
    view.read_with(&window, |_, cx| {
        let g = cx.global::<General>();
        assert!(g.expand_steps && g.all_replies);
    });
    window.simulate_keystrokes("enter");
    view.read_with(&window, |d, _| {
        assert_eq!(d.preferences.dropdown, Some(Dropdown::Replies));
        assert_eq!(d.preferences.cursor, Some(1));
    });
    window.simulate_keystrokes("up escape");
    view.read_with(&window, |_, cx| {
        let general = cx.global::<General>();
        assert!(general.all_replies && general.restore_window);
    });
    window.simulate_keystrokes("tab tab enter");
    view.read_with(&window, |_, cx| {
        assert!(!cx.global::<General>().restore_window)
    });
    window.update(|_, cx| {
        cx.set_global(General {
            font_size: *General::SIZES.start(),
            ..Default::default()
        })
    });
    window.simulate_keystrokes("tab tab tab tab tab tab tab enter");
    view.read_with(&window, |_, cx| {
        assert_eq!(
            cx.global::<General>().font_size,
            *General::SIZES.start() + 1
        )
    });
}

#[gpui::test]
fn hidden_session_uses_directory_instead_of_its_last_frame(cx: &mut TestAppContext) {
    use super::sessions::Target;
    Ui::new(cx).step(|d, _, cx| {
        let id = d.active.take().unwrap();
        let session = d.sessions.get_mut(&id).unwrap();
        let root = session.root.clone();
        session.frame.levels.session.id = Some("shared".into());
        session.frame.levels.phase = AppPhase::Running {
            turn_id: TurnId::next(),
        };
        session.visible = Some(tokio::sync::watch::channel(false).0);
        d.sidebar.activate(&root);
        let target = Target::Live(id);
        let mut s = oven_client::Summary {
            end: None,
            message_count: 0,
            root: root.clone(),
            id: "shared".into(),
            title: None,
            active: true,
            persisted: true,
            waiting: false,
        };
        assert!(d.apply_directory(vec![s.clone()], cx).is_empty());
        assert_eq!(d.sidebar.status(&target, &d.sessions), Some(Key::Running));
        s.waiting = true;
        assert!(d.apply_directory(vec![s.clone()], cx).is_empty());
        let rows = &d.sidebar.groups(&d.sessions, d.lang, cx)[0].sessions;
        assert_eq!(rows.len(), 1);
        assert!(rows[0].target == target);
        assert_eq!(d.sidebar.status(&target, &d.sessions), Some(Key::Waiting));
        assert!(d.sidebar.unread(&target, &d.sessions).is_none());
        s.active = false;
        s.waiting = false;
        assert_eq!(d.apply_directory(vec![s.clone()], cx), vec![root]);
        assert_eq!(d.sidebar.status(&target, &d.sessions), None);
        assert!(d.apply_directory(vec![s], cx).is_empty());
        d.apply_directory(vec![], cx);
        assert_eq!(d.sidebar.status(&target, &d.sessions), None);
        assert!(d.sidebar.unread(&target, &d.sessions).is_some());
        let saved = Target::Saved(d.sessions[&id].root.clone(), "shared".into());
        assert!(d.sidebar.unread(&saved, &d.sessions).is_some());
        d.select_session(target, cx);
        assert!(d.sidebar.unread(&saved, &d.sessions).is_none());
    });
}

#[gpui::test]
fn terminal_history_refreshes_while_the_terminal_stays_open(cx: &mut TestAppContext) {
    use super::sessions::Target;
    let (desktop, mut cx) = desktop(cx);
    desktop.update(&mut cx, |d, cx| {
        let mut s = oven_client::Summary {
            end: None,
            message_count: 0,
            root: "fixture".into(),
            id: "terminal".into(),
            title: None,
            active: true,
            persisted: false,
            waiting: false,
        };
        let root = s.root.clone();
        d.sidebar.activate(&root);
        let target = Target::Saved(root.clone(), s.id.clone());
        assert!(d.apply_directory(vec![s.clone()], cx).is_empty());
        assert_eq!(d.sidebar.status(&target, &d.sessions), Some(Key::Running));
        s.active = false;
        s.persisted = true;
        let mut short = s.clone();
        short.id = "short".into();
        assert_eq!(
            d.apply_directory(vec![s.clone(), short.clone()], cx),
            vec![root.clone()]
        );
        let scan = d.sidebar.begin_scan();
        let row = runtime::SavedSession {
            title: "terminal message".into(),
            custom_title: None,
            modified: std::time::SystemTime::now(),
        };
        d.sidebar
            .finish_scan(scan, [(root.clone(), [(s.id.clone(), row)].into())].into());
        d.sidebar
            .finish_startup_history(Ok([(root.clone(), Default::default())].into()))
            .unwrap();
        let rows = &d.sidebar.groups(&d.sessions, d.lang, cx)[0].sessions;
        assert_eq!(rows.len(), 1);
        assert!(rows[0].target == target);
        assert_eq!(d.sidebar.status(&target, &d.sessions), None);
        assert!(
            d.apply_directory(vec![s.clone(), short.clone()], cx)
                .is_empty()
        );
        let mut another = short.clone();
        another.id = "another-fast-turn".into();
        assert_eq!(d.apply_directory(vec![s, short, another], cx), vec![root]);
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn schedule_ime_keys_do_not_discard_the_form(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    for selector in ["schedules-nav", "schedule-new"] {
        let bounds = ui.cx.debug_bounds(selector).unwrap();
        ui.cx.simulate_click(bounds.center(), Default::default());
    }
    ui.step(|d, w, cx| {
        let name = d
            .schedules
            .as_ref()
            .unwrap()
            .form
            .as_ref()
            .unwrap()
            .name
            .clone();
        name.update(cx, |f, cx| {
            f.replace_and_mark_text_in_range(None, "ren", None, w, cx);
        });
        d.key(&key("escape"), w, cx);
        assert!(d.schedules.as_ref().unwrap().form.is_some());
        d.key(&key("tab"), w, cx);
        assert!(name.read(cx).focus.is_focused(w));
        d.key(&key("ctrl-enter"), w, cx);
        assert!(d.schedules.as_ref().unwrap().error.is_none());
        name.update(cx, |f, cx| f.replace_text_in_range(None, "任", w, cx));
        d.key(&key("escape"), w, cx);
        assert!(d.schedules.as_ref().unwrap().form.is_none());
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn schedule_frequency_switches_preserve_inputs_and_validation_focus(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    for selector in ["schedules-nav", "schedule-new", "schedule-frequency-2"] {
        let bounds = ui.cx.debug_bounds(selector).unwrap();
        ui.cx.simulate_click(bounds.center(), Default::default());
    }
    ui.step(|d, _, cx| {
        let form = d.schedules.as_ref().unwrap().form.as_ref().unwrap();
        form.time
            .update(cx, |f, cx| f.set("2000-01-01 11:07".into(), cx));
    });
    for (selector, value) in [
        ("schedule-frequency-0", "07:15"),
        ("schedule-frequency-1", "15"),
        ("schedule-frequency-2", "2000-01-01 11:07"),
    ] {
        let bounds = ui.cx.debug_bounds(selector).unwrap();
        ui.cx.simulate_click(bounds.center(), Default::default());
        ui.step(|d, w, cx| {
            let form = d.schedules.as_ref().unwrap().form.as_ref().unwrap();
            assert!(form.time.read(cx).focus.is_focused(w));
            if selector == "schedule-frequency-2" {
                assert_eq!(form.time.read(cx).text, value);
            } else {
                form.time.update(cx, |f, cx| f.set(value.into(), cx));
            }
        });
    }
    for (index, input) in ["Task", "Instructions", ""].into_iter().enumerate() {
        let save = ui.cx.debug_bounds("schedule-save").unwrap();
        ui.cx.simulate_click(save.center(), Default::default());
        ui.step(|d, w, cx| {
            let panel = d.schedules.as_ref().unwrap();
            let form = panel.form.as_ref().unwrap();
            assert!(panel.error.is_some());
            assert!(
                [&form.name, &form.prompt, &form.time][index]
                    .read(cx)
                    .focus
                    .is_focused(w)
            );
        });
        if !input.is_empty() {
            ui.cx.simulate_input(" ");
            ui.step(|d, _, _| assert!(d.schedules.as_ref().unwrap().error.is_some()));
            ui.cx.simulate_input(input);
            ui.step(|d, _, _| assert!(d.schedules.as_ref().unwrap().error.is_none()));
        }
    }
    for (selector, expected) in [
        ("schedule-frequency-0", "07:15"),
        ("schedule-frequency-1", "15"),
    ] {
        let bounds = ui.cx.debug_bounds(selector).unwrap();
        ui.cx.simulate_click(bounds.center(), Default::default());
        ui.step(|d, _, cx| {
            let panel = d.schedules.as_ref().unwrap();
            assert!(panel.error.is_none());
            assert_eq!(panel.form.as_ref().unwrap().time.read(cx).text, expected);
        });
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn schedules_open_above_workspaces_and_keep_the_active_draft(cx: &mut TestAppContext) {
    use crate::desktop::schedules::Frequency;
    use crate::runtime::preferences::{Appearance, General};
    let mut ui = Ui::new(cx);
    ui.cx.simulate_input("keep this draft");
    let nav = ui.cx.debug_bounds("schedules-nav").unwrap();
    let title = ui.cx.debug_bounds("workspaces-title").unwrap();
    assert!(nav.bottom() <= title.top());
    ui.cx.simulate_click(nav.center(), Default::default());
    ui.step(|d, _, _| assert!(d.schedules.is_some() && !d.menus_available()));
    let new = ui.cx.debug_bounds("schedule-new").unwrap();
    ui.cx.simulate_click(new.center(), Default::default());
    ui.step(|d, w, cx| {
        let form = d.schedules.as_ref().unwrap().form.as_ref().unwrap();
        assert_eq!(form.root, d.active_session().unwrap().root);
        assert!(form.name.read(cx).focus.is_focused(w));
    });
    ui.cx.simulate_input("Report");
    ui.cx.simulate_keystrokes("tab");
    ui.cx.simulate_input("Review my changes");
    ui.cx.simulate_keystrokes("tab");
    ui.cx.simulate_input("07:15");
    ui.step(|d, _, cx| {
        let form = d.schedules.as_ref().unwrap().form.as_ref().unwrap();
        assert_eq!(form.time.read(cx).text, "07:15");
    });
    let interval = ui.cx.debug_bounds("schedule-frequency-1").unwrap();
    ui.cx.simulate_click(interval.center(), Default::default());
    ui.cx.simulate_input("15");
    ui.step(|d, w, cx| {
        let form = d.schedules.as_ref().unwrap().form.as_ref().unwrap();
        assert!(form.frequency == Frequency::Minutes);
        assert_eq!(form.time.read(cx).text, "15");
        assert!(form.time.read(cx).focus.is_focused(w));
        assert_eq!(form.name.read(cx).text, "Report");
        assert_eq!(form.prompt.read(cx).text, "Review my changes");
        form.time.update(cx, |f, cx| f.set("0".into(), cx));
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
            ui.cx.update(|w, cx| w.simulate_next_frame(cx));
            let dialog = ui.cx.debug_bounds("schedules-dialog").unwrap();
            let save = ui.cx.debug_bounds("schedule-save").unwrap();
            assert!(dialog.size.width <= size.width && dialog.size.height <= size.height);
            assert!(save.bottom() <= dialog.bottom() && save.top() > dialog.top());
        }
    }
    let save = ui.cx.debug_bounds("schedule-save").unwrap();
    ui.cx.simulate_click(save.center(), Default::default());
    ui.step(|d, _, _| assert!(d.schedules.as_ref().unwrap().error.is_some()));
    ui.cx.simulate_keystrokes("escape escape");
    ui.step(|d, w, cx| {
        assert!(d.schedules.is_none());
        let draft = d.active_session().unwrap().composer.draft.read(cx);
        assert!(draft.focus.is_focused(w));
        assert_eq!(draft.text, "keep this draft");
    });
}
