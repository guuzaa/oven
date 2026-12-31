//! Drive the real window against controlled in-memory snapshots. The isolated
//! first_session scenario also checks the worker-to-window path.
use super::observation::Recording;
use crate::{
    desktop::{
        Locale, Section, Session,
        gpui_tests::fixture::{self, Ui},
        sessions::Target,
    },
    model::{Block, BlockKind},
    runtime::preferences::{Appearance, General},
};
use gpui::{App, Bounds, Pixels, TestAppContext, VisualTestContext, px, size};
use std::{sync::Arc, time::Duration};

mod streaming;

pub(super) fn conversation(session: &mut Session, title: &str, cx: &mut App) {
    let mut frame = session.frame.clone();
    frame.levels.provider.has_api_key = true;
    Arc::make_mut(&mut frame.history).blocks = vec![Arc::new(Block::new(BlockKind::User, title))];
    session.update(frame, cx);
}

fn active(cx: &mut TestAppContext) -> Ui {
    let mut ui = Ui::new(cx);
    ui.session(|session, _, cx| conversation(session, "Review", cx));
    ui
}

fn bounds(cx: &mut VisualTestContext, name: &'static str) -> Bounds<Pixels> {
    let b = cx
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("missing {name}"));
    let window = cx.update(|w, _| w.viewport_size());
    assert!(
        b.size.width > px(0.)
            && b.size.height > px(0.)
            && b.left() >= px(0.)
            && b.top() >= px(0.)
            && b.right() <= window.width
            && b.bottom() <= window.height,
        "{name} {b:?} outside {window:?}"
    );
    b
}

fn toolbar(cx: &mut VisualTestContext, action: &'static str) {
    let card = bounds(cx, "composer");
    let header = bounds(cx, "session-header");
    let sidebar = bounds(cx, "sidebar");
    let title = bounds(cx, "session-title");
    assert!(sidebar.right() <= header.left() && header.bottom() <= card.top());
    assert!(title.is_contained_within(&header));
    composer_controls(cx, action);
}

fn composer_controls(cx: &mut VisualTestContext, action: &'static str) {
    let card = bounds(cx, "composer");
    let mode = bounds(cx, "mode");
    let model = bounds(cx, "model");
    let button = bounds(cx, action);
    for control in [mode, model, button] {
        assert!(
            control.is_contained_within(&card),
            "{control:?} outside {card:?}"
        );
        assert!((control.center().y - button.center().y).abs() <= px(1.));
    }
    assert!(
        mode.right() <= model.left() && model.right() <= button.left(),
        "overlapping controls: {mode:?} {model:?} {button:?}"
    );
}

fn observe(ui: &mut Ui) -> (Recording, Bounds<Pixels>) {
    let recording = Recording::start(&mut ui.cx);
    let baseline = recording.take("initial").pop().unwrap().draft.unwrap();
    assert!(baseline.size.height > px(0.));
    (recording, baseline)
}

#[gpui::test]
fn composer_stays_docked_across_first_message_and_wide_layout(cx: &mut TestAppContext) {
    for appearance in [Appearance::Light, Appearance::Dark] {
        for window in [
            crate::minimum_size(),
            size(px(1080.), px(760.)),
            size(px(1920.), px(1080.)),
        ] {
            let mut ui = Ui::new(cx);
            ui.cx.simulate_resize(window);
            ui.step(|_, _, cx| {
                cx.set_global(General {
                    appearance,
                    ..Default::default()
                })
            });
            ui.session(|session, _, _| session.root = "long-workspace-name-".repeat(10).into());
            let intro = bounds(&mut ui.cx, "intro");
            let card = bounds(&mut ui.cx, "composer");
            assert!(ui.cx.debug_bounds("session-left").is_none());
            assert!(ui.cx.debug_bounds("session-right").is_none());
            let sidebar = bounds(&mut ui.cx, "sidebar");
            assert!(sidebar.size.width <= px(260.));
            assert!(intro.bottom() < card.top());
            assert!((intro.center().x - card.center().x).abs() <= px(1.));
            assert!(window.height - card.bottom() <= px(44.));
            assert!(card.size.width <= px(crate::ui::READING_WIDTH));
            ui.session(|session, _, cx| conversation(session, "Review", cx));
            assert!(ui.cx.debug_bounds("intro").is_none());
            assert_eq!(bounds(&mut ui.cx, "composer"), card);
            if window.width > px(1600.) {
                let start = bounds(&mut ui.cx, "session-right").center();
                let end = start + gpui::point(px(150.), px(0.));
                let button = gpui::MouseButton::Left;
                ui.cx.simulate_mouse_down(start, button, Default::default());
                ui.cx.simulate_mouse_move(end, button, Default::default());
                ui.cx.simulate_mouse_up(end, button, Default::default());
                ui.step(|_, _, _| {});
                assert!(bounds(&mut ui.cx, "session-right").center().x > start.x);
                assert_eq!(
                    bounds(&mut ui.cx, "composer").size.width,
                    px(crate::ui::READING_WIDTH)
                );
                ui.step(|d, _, cx| fixture::add_session(d, cx));
                assert_eq!(bounds(&mut ui.cx, "composer"), card);
                assert!(ui.cx.debug_bounds("session-left").is_none());
                assert!(ui.cx.debug_bounds("session-right").is_none());
                ui.session(|session, _, cx| conversation(session, "Hello", cx));
                assert_eq!(bounds(&mut ui.cx, "session-right").center().x, end.x);
            }
        }
    }
}

#[gpui::test]
fn multiline_grows_up_and_clears(cx: &mut TestAppContext) {
    let mut ui = active(cx);
    let (recording, baseline) = observe(&mut ui);
    for text in ["a\nb\nc", ""] {
        ui.session(|c, _, cx| c.composer.draft.update(cx, |f, cx| f.set(text.into(), cx)));
        toolbar(&mut ui.cx, "send");
    }
    // Positive control: a final-state-only check misses this displacement.
    let samples = recording.take("grow and restore");
    assert!(
        samples
            .iter()
            .any(|s| s.draft.unwrap().top() < baseline.top()),
        "{samples:?}"
    );
    for sample in &samples {
        assert_eq!(
            sample.draft.unwrap().bottom(),
            baseline.bottom(),
            "{samples:?}"
        );
    }
    assert!(samples.last().unwrap().matches(baseline), "{samples:?}");
}

#[gpui::test]
fn model_picker(cx: &mut TestAppContext) {
    check_picker(active(cx));
}

#[gpui::test]
fn empty_session_model_picker(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|_, _, _| {});
    bounds(&mut ui.cx, "intro");
    check_picker(ui);
}

fn check_picker(mut ui: Ui) {
    let (recording, baseline) = observe(&mut ui);
    let model = bounds(&mut ui.cx, "model");
    ui.cx.simulate_click(model.center(), Default::default());
    ui.session(|session, w, cx| {
        let field = session.model.read(cx);
        assert!(field.focus.is_focused(w) && field.bounds().size.width >= px(80.));
    });
    assert!(bounds(&mut ui.cx, "model-menu").bottom() <= bounds(&mut ui.cx, "composer").top());
    recording.stable("open model picker", baseline);
    ui.cx.simulate_keystrokes("escape");
    assert!(ui.cx.debug_bounds("model-menu").is_none());
    ui.session(|session, w, cx| assert!(session.composer.draft.read(cx).focus.is_focused(w)));
    recording.stable("close model picker", baseline);
}

#[gpui::test]
fn slash_commands(cx: &mut TestAppContext) {
    let text = "/";
    let menu = "command-list";
    let mut ui = active(cx);
    let (recording, baseline) = observe(&mut ui);
    let transcript = ui.session(|c, _, _| c.list.viewport_bounds());
    ui.cx.simulate_input(text);
    let popup = bounds(&mut ui.cx, menu);
    assert!(popup.bottom() <= bounds(&mut ui.cx, "composer").top());
    assert!(bounds(&mut ui.cx, "command-0").is_contained_within(&popup));
    ui.session(|c, _, _| assert_eq!(c.list.viewport_bounds(), transcript));
    recording.stable("show suggestions", baseline);
    ui.cx.simulate_keystrokes("escape");
    assert!(ui.cx.debug_bounds(menu).is_none());
    ui.session(|c, w, cx| {
        let draft = c.composer.draft.read(cx);
        assert_eq!(draft.text, text);
        assert!(draft.focus.is_focused(w));
    });
    recording.stable("dismiss suggestions", baseline);
}

#[gpui::test]
fn slash_commands_scroll_and_complete(cx: &mut TestAppContext) {
    for appearance in [Appearance::Light, Appearance::Dark] {
        for window in [crate::minimum_size(), size(px(1080.), px(760.))] {
            let mut ui = Ui::new(cx);
            ui.cx.simulate_resize(window);
            ui.step(|d, _, cx| {
                cx.set_global(General {
                    appearance,
                    ..Default::default()
                });
                d.observe_composer(d.active.unwrap(), cx);
            });
            ui.session(|c, _, _| {
                c.frame.bundled_commands = Arc::new(
                    (1..=12)
                        .map(|i| {
                            (
                                format!("example-command-{i}"),
                                "Long description ".repeat(12),
                            )
                        })
                        .collect(),
                );
            });
            let card = bounds(&mut ui.cx, "composer");
            ui.cx.simulate_input("/");
            let popup = bounds(&mut ui.cx, "command-list");
            assert!(popup.bottom() <= card.top());
            assert!(popup.size.height <= window.height * 0.4);
            assert!(bounds(&mut ui.cx, "command-0").is_contained_within(&popup));
            ui.cx.simulate_keystrokes("up");
            ui.session(|c, _, cx| {
                let choices = c.command_suggestions(Locale::ALL[0], cx);
                let last = choices.len() - 1;
                assert_eq!(choices[last].0, "example-command-12");
                assert_eq!(c.composer.command_cursor, Some(last));
                assert_eq!(c.composer.suggestion_scroll.bottom_item(), last);
            });
            ui.cx.simulate_input("ex");
            ui.session(|c, _, _| {
                assert_eq!(c.composer.command_cursor, None);
                assert_eq!(c.composer.suggestion_scroll.top_item(), 0);
            });
            ui.cx.simulate_keystrokes("up");
            let last = bounds(&mut ui.cx, "command-11");
            assert!(last.is_contained_within(&bounds(&mut ui.cx, "command-list")));
            ui.cx.simulate_click(last.center(), Default::default());
            ui.session(|c, w, cx| {
                let draft = c.composer.draft.read(cx);
                assert_eq!(draft.text, "/example-command-12 ");
                assert!(draft.focus.is_focused(w));
            });
            assert!(ui.cx.debug_bounds("command-list").is_none());
            assert_eq!(bounds(&mut ui.cx, "composer"), card);
        }
    }
}

#[gpui::test]
fn file_mentions(cx: &mut TestAppContext) {
    super::isolated(cx, module_path!(), super::common::project, |run| {
        std::fs::write("example.rs", "fn main() {}")?;
        run.step("focus draft", |d, w, cx| {
            d.sessions[&d.active?]
                .composer
                .draft
                .read(cx)
                .focus
                .is_focused(w)
                .then_some(())
        })?;
        let recording = Recording::start(&mut run.app);
        let baseline = recording.take("initial").pop().unwrap().draft.unwrap();
        run.app.simulate_input("@example");
        run.step("file index", |d, _, _| {
            let m = &d.sessions[&d.active?].composer.mentions;
            if m.loading {
                return None;
            }
            assert!(m.open() && m.matches.iter().any(|p| p == "example.rs"));
            Some(())
        })?;
        assert!(bounds(&mut run.app, "mention-list").bottom() <= baseline.top());
        recording.stable("load file suggestions", baseline);
        run.app.simulate_keystrokes("escape");
        assert!(run.app.debug_bounds("mention-list").is_none());
        recording.stable("dismiss file suggestions", baseline);
        Ok(())
    });
}

#[gpui::test]
fn settings_page(cx: &mut TestAppContext) {
    let mut ui = active(cx);
    let (recording, baseline) = observe(&mut ui);
    let sidebar = bounds(&mut ui.cx, "sidebar");
    let settings = bounds(&mut ui.cx, "settings-nav");
    ui.cx.simulate_click(settings.center(), Default::default());
    let dialog = bounds(&mut ui.cx, "settings-page");
    assert_eq!(bounds(&mut ui.cx, "sidebar"), sidebar);
    assert!(ui.cx.debug_bounds("settings-nav").is_none());
    assert!(ui.cx.debug_bounds("composer").is_none());
    assert_eq!(
        dialog.size.width,
        ui.cx.update(|w, _| w.viewport_size().width)
    );
    assert!(bounds(&mut ui.cx, "settings-dropdown-Replies").is_contained_within(&dialog));
    ui.cx.simulate_keystrokes("down enter");
    ui.step(|d, _, _| assert_eq!(d.preferences.section, Some(Section::General)));
    assert_eq!(bounds(&mut ui.cx, "settings-page"), dialog);
    let back = bounds(&mut ui.cx, "settings-back");
    assert!(back.center().x < dialog.center().x && back.center().y < dialog.center().y);
    ui.cx.simulate_click(back.center(), Default::default());
    assert!(ui.cx.debug_bounds("settings-page").is_none());
    ui.cx.simulate_click(settings.center(), Default::default());
    ui.step(|d, _, cx| d.show_section(Section::About, cx));
    assert_eq!(bounds(&mut ui.cx, "settings-back"), back);
    ui.cx.simulate_click(back.center(), Default::default());
    assert!(ui.cx.debug_bounds("settings-page").is_none());
    assert_eq!(bounds(&mut ui.cx, "sidebar"), sidebar);
    assert!(
        recording
            .take("return from settings")
            .last()
            .unwrap()
            .matches(baseline)
    );
}

#[gpui::test]
fn general_dropdowns_align_and_open_clear_of_the_trigger(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_keystrokes("secondary-,");
    for (window, lang, enabled) in [
        (crate::minimum_size(), Locale::Zh, true),
        (size(px(1080.), px(760.)), Locale::En, false),
    ] {
        ui.cx.simulate_resize(window);
        ui.step(|d, _, cx| {
            d.lang = lang;
            cx.set_global(lang);
        });
        let restore = bounds(&mut ui.cx, "restore-window");
        ui.cx.simulate_click(restore.center(), Default::default());
        ui.step(|_, _, cx| assert_ne!(cx.global::<General>().restore_window, enabled));
        let language = bounds(&mut ui.cx, "settings-dropdown-Language");
        for selector in ["settings-dropdown-Steps", "settings-dropdown-Replies"] {
            let trigger = bounds(&mut ui.cx, selector);
            assert_eq!(trigger.left(), language.left());
            assert_eq!(trigger.size, language.size);
            ui.cx.simulate_click(trigger.center(), Default::default());
            let first = bounds(&mut ui.cx, "settings-choice-0");
            let last = bounds(&mut ui.cx, "settings-choice-1");
            assert!(first.top() >= trigger.bottom() || last.bottom() <= trigger.top());
            let option = if enabled { last } else { first };
            ui.cx.simulate_click(option.center(), Default::default());
            assert!(ui.cx.debug_bounds("settings-choice-0").is_none());
        }
        ui.step(|_, _, cx| {
            let general = cx.global::<General>();
            assert_eq!(general.expand_steps, enabled);
            assert_eq!(general.all_replies, enabled);
        });
    }
}

#[gpui::test]
fn rapid_session_switch(cx: &mut TestAppContext) {
    let mut ui = active(cx);
    let ids = ui.step(|d, _, cx| {
        let first = d.active.unwrap();
        let second = fixture::add_session(d, cx);
        conversation(d.sessions.get_mut(&second).unwrap(), "Second", cx);
        for (id, text) in [(first, "a"), (second, "b")] {
            d.sessions[&id]
                .composer
                .draft
                .update(cx, |f, cx| f.set(text.into(), cx));
        }
        [first, second]
    });
    let (recording, baseline) = observe(&mut ui);
    let header = bounds(&mut ui.cx, "session-header");
    for id in ids.into_iter().cycle().take(8) {
        ui.step(|d, _, cx| d.select_session(Target::Live(id), cx));
        assert_eq!(bounds(&mut ui.cx, "session-header"), header);
        ui.step(|d, w, cx| {
            assert_eq!(d.active, Some(id));
            let draft = d.sessions[&id].composer.draft.read(cx);
            assert_eq!(draft.text, if id == ids[0] { "a" } else { "b" });
            assert!(draft.focus.is_focused(w));
        });
        recording.stable("switch between live chats", baseline);
    }
}

#[gpui::test]
fn settings_keeps_navigation_aligned_and_restores_the_workspace(cx: &mut TestAppContext) {
    let mut ui = active(cx);
    for appearance in [Appearance::Light, Appearance::Dark] {
        for window in [
            crate::minimum_size(),
            size(px(1080.), px(760.)),
            size(px(1920.), px(1080.)),
        ] {
            ui.cx.simulate_resize(window);
            ui.step(|_, _, cx| {
                cx.set_global(General {
                    appearance,
                    ..Default::default()
                })
            });
            ui.advance_frame(0);
            let sidebar = bounds(&mut ui.cx, "sidebar");
            let toggle = bounds(&mut ui.cx, "toggle-sidebar");
            ui.cx.simulate_keystrokes("secondary-,");
            let nav = bounds(&mut ui.cx, "sidebar");
            assert_eq!(nav, sidebar);
            let header = bounds(&mut ui.cx, "settings-header");
            let back = bounds(&mut ui.cx, "settings-back");
            assert_eq!(nav.intersect(&back), back, "{nav:?}");
            assert!(back.bottom() < bounds(&mut ui.cx, "settings-search").top());
            assert!(nav.right() < header.left());
            assert!((header.center().x - (window.width + nav.right()) / 2.).abs() <= px(1.));
            assert!(ui.cx.debug_bounds("toggle-sidebar").is_none());
            let about = bounds(&mut ui.cx, "settings-section-About");
            assert_eq!(nav.intersect(&about), about);
            ui.cx.simulate_click(about.center(), Default::default());
            ui.cx.simulate_keystrokes("secondary-b");
            ui.advance_frame(300);
            assert_eq!(bounds(&mut ui.cx, "settings-section-About"), about);
            ui.step(|d, _, _| assert_eq!(d.preferences.section, Some(Section::About)));
            assert_eq!(bounds(&mut ui.cx, "settings-back"), back);
            assert_eq!(bounds(&mut ui.cx, "settings-header"), header);
            ui.cx.simulate_click(back.center(), Default::default());
            assert_eq!(bounds(&mut ui.cx, "sidebar"), sidebar);
            assert_eq!(bounds(&mut ui.cx, "toggle-sidebar"), toggle);
            assert!(ui.cx.debug_bounds("settings-back").is_none());
        }
    }
}

#[gpui::test]
fn sidebar_and_session_move_together_and_reverse(cx: &mut TestAppContext) {
    let mut ui = active(cx);
    let frame = |ui: &mut Ui, ms| {
        cx.executor().advance_clock(Duration::from_millis(ms));
        ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    };
    for window in [crate::minimum_size(), size(px(1080.), px(760.))] {
        ui.cx.simulate_resize(window);
        frame(&mut ui, 0);
        let side = bounds(&mut ui.cx, "sidebar");
        let card = bounds(&mut ui.cx, "composer");
        let toggle = bounds(&mut ui.cx, "toggle-sidebar");
        ui.cx.simulate_click(toggle.center(), Default::default());
        frame(&mut ui, 0);
        frame(&mut ui, 48);
        let sliding = ui.cx.debug_bounds("sidebar").unwrap();
        let moving = bounds(&mut ui.cx, "composer");
        assert_eq!(sliding.size.width, side.size.width);
        assert!(sliding.left() < px(0.) && sliding.right() > px(0.));
        assert!((sliding.right() - bounds(&mut ui.cx, "session-header").left()).abs() <= px(1.));
        assert!(moving.left() < card.left() && moving.center().x > window.width / 2.);
        assert!((moving.center().x - (window.width + sliding.right()) / 2.).abs() <= px(1.));
        let button = bounds(&mut ui.cx, "toggle-sidebar");
        let title = bounds(&mut ui.cx, "session-title");
        assert!(button.bottom() <= title.top() || button.right() <= title.left());
        ui.cx.simulate_keystrokes("secondary-b");
        frame(&mut ui, 0);
        assert_eq!(bounds(&mut ui.cx, "composer"), moving);
        frame(&mut ui, 80);
        assert!(bounds(&mut ui.cx, "composer").left() > moving.left());
        frame(&mut ui, 300);
        assert_eq!(bounds(&mut ui.cx, "composer"), card);
        assert_eq!(bounds(&mut ui.cx, "sidebar"), side);
        ui.cx.simulate_keystrokes("secondary-b");
        frame(&mut ui, 300);
        assert!(ui.cx.debug_bounds("sidebar").is_none());
        assert_eq!(bounds(&mut ui.cx, "composer").center().x, window.width / 2.);
        let button = bounds(&mut ui.cx, "toggle-sidebar");
        ui.cx.simulate_click(button.center(), Default::default());
        frame(&mut ui, 48);
        let opening = bounds(&mut ui.cx, "composer");
        assert!(opening.center().x > window.width / 2. && opening.center().x < card.center().x);
        frame(&mut ui, 300);
        assert_eq!(bounds(&mut ui.cx, "composer"), card);
    }
}

#[gpui::test]
fn sidebar_respects_reduced_motion_and_search_focus(cx: &mut TestAppContext) {
    let mut ui = active(cx);
    ui.step(|_, _, cx| cx.set_reduce_motion(true));
    ui.cx.simulate_keystrokes("secondary-b");
    assert!(ui.cx.debug_bounds("sidebar").is_none());
    assert_eq!(bounds(&mut ui.cx, "session-header").left(), px(0.));
    let button = bounds(&mut ui.cx, "toggle-sidebar");
    let title = bounds(&mut ui.cx, "session-title");
    assert!(button.bottom() <= title.top() || button.right() <= title.left());
    ui.cx.simulate_keystrokes("secondary-f");
    assert_eq!(bounds(&mut ui.cx, "sidebar").left(), px(0.));
    ui.step(|d, w, cx| assert!(d.sidebar.search.read(cx).focus.is_focused(w)));
    ui.cx.simulate_keystrokes("secondary-b");
    ui.session(|c, w, cx| assert!(c.composer.draft.read(cx).focus.is_focused(w)));
}

#[gpui::test]
fn resize_and_long_labels(cx: &mut TestAppContext) {
    let mut ui = active(cx);
    let title = "检查 Rust の 변경 사항 🦀 ".repeat(24);
    ui.session(|session, _, cx| {
        session.frame.levels.model = format!("provider/{}", title.repeat(3));
        conversation(session, &title, cx);
    });
    for lang in Locale::ALL {
        for appearance in [Appearance::Dark, Appearance::Light] {
            ui.step(|d, _, cx| {
                d.lang = lang;
                cx.set_global(lang);
                cx.set_global(General {
                    appearance,
                    ..Default::default()
                });
            });
            for window in [
                size(px(1440.), px(900.)),
                size(px(1080.), px(760.)),
                crate::minimum_size(),
            ] {
                ui.cx.simulate_resize(window);
                ui.cx.update(|w, cx| w.simulate_next_frame(cx));
                assert_eq!(ui.cx.update(|w, _| w.viewport_size()), window);
                let skills = bounds(&mut ui.cx, "skills-nav");
                let schedules = bounds(&mut ui.cx, "schedules-nav");
                assert_eq!(skills.size, schedules.size);
                assert!(schedules.bottom() <= skills.top());
                assert!(skills.bottom() <= bounds(&mut ui.cx, "workspaces-title").top());
                toolbar(&mut ui.cx, "send");
            }
        }
    }
}

#[gpui::test]
fn switching_panels_unmounts_then_restores_draft(cx: &mut TestAppContext) {
    use crate::desktop::Panel;
    let mut ui = active(cx);
    let (recording, baseline) = observe(&mut ui);
    for panel in [Panel::Files, Panel::Session] {
        ui.step(|d, _, cx| d.open_panel(panel, cx));
    }
    let samples = recording.take("switch panels at minimum size");
    assert!(samples.iter().any(|s| s.draft.is_none()), "{samples:?}");
    assert!(samples.last().unwrap().matches(baseline), "{samples:?}");
}

#[gpui::test]
fn composer_pickers_dismiss_on_outside_click_and_switch_in_place(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|c, _, cx| {
        c.frame.levels.provider.has_api_key = true;
        c.composer
            .draft
            .update(cx, |f, cx| f.set("draft".into(), cx));
    });
    let (recording, baseline) = observe(&mut ui);
    for name in ["mode", "model", "mode", "mode", "model", "model"] {
        let button = bounds(&mut ui.cx, name);
        let was_open = ui.session(|c, _, _| {
            if name == "mode" {
                c.permission_menu.is_some()
            } else {
                c.model_menu
            }
        });
        ui.cx.simulate_click(button.center(), Default::default());
        ui.session(|c, _, _| {
            assert_eq!(c.permission_menu.is_some(), name == "mode" && !was_open);
            assert_eq!(c.model_menu, name == "model" && !was_open);
        });
    }
    for name in ["mode", "model"] {
        let button = bounds(&mut ui.cx, name);
        ui.cx.simulate_click(button.center(), Default::default());
        ui.cx
            .simulate_click(gpui::point(px(250.), px(80.)), Default::default());
        ui.session(|c, w, cx| {
            assert!(!c.model_menu && c.mode_cursor.is_none() && c.permission_menu.is_none());
            let draft = c.composer.draft.read(cx);
            assert!(draft.focus.is_focused(w));
            assert_eq!(draft.text, "draft");
        });
    }
    recording.stable("toggle pickers", baseline);
}

#[gpui::test]
fn model_menu_clears_multiline_draft_and_attachments(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|c, _, cx| {
        c.frame.levels.mode = oven_app::AgentMode::try_from("m".repeat(32)).unwrap();
        c.frame.levels.model = "provider/long-name".repeat(12);
        c.frame.levels.provider.has_api_key = true;
        c.composer
            .draft
            .update(cx, |f, cx| f.set("line\n".repeat(8), cx));
        c.composer.draft.update(cx, |f, cx| {
            f.insert_item(
                crate::ui::input::inline::Item::Image(
                    oven_app::images::from_bytes(include_bytes!("button.png")).unwrap(),
                ),
                cx,
            )
        });
    });
    ui.step(|_, _, _| {});
    assert!(ui.cx.debug_bounds("session-title").is_none());
    composer_controls(&mut ui.cx, "send");
    let model = bounds(&mut ui.cx, "model");
    ui.cx.simulate_click(model.center(), Default::default());
    let menu = bounds(&mut ui.cx, "model-menu");
    assert!(menu.bottom() <= bounds(&mut ui.cx, "composer").top());
    ui.session(|c, _, cx| assert!(c.model.read(cx).bounds().top() >= px(0.)));
    ui.cx.simulate_keystrokes("escape");
    let remove = bounds(&mut ui.cx, "remove-image-0");
    assert!(remove.is_contained_within(&bounds(&mut ui.cx, "composer")));
    ui.cx.simulate_click(remove.center(), Default::default());
    ui.step(|s, _, cx| {
        let composer = &s.sessions[&s.active.unwrap()].composer;
        assert!(composer.draft.read(cx).images().next().is_none() && s.preview.is_none());
        assert_eq!(composer.draft.read(cx).text, "line\n".repeat(8));
    });
}

#[gpui::test]
fn single_turn_outline_only_appears_when_there_is_room_to_scroll(cx: &mut TestAppContext) {
    let mut ui = active(cx);
    ui.step(|_, _, _| {});
    assert!(ui.cx.debug_bounds("turn-marker-0").is_none());
    ui.session(|session, _, cx| {
        let mut frame = session.frame.clone();
        Arc::make_mut(&mut frame.history)
            .blocks
            .push(Arc::new(Block::new(
                BlockKind::Assistant,
                "Long reply.\n\n".repeat(80),
            )));
        session.update(frame, cx);
    });
    ui.step(|_, _, _| {});
    ui.step(|_, _, _| {});
    let marker = bounds(&mut ui.cx, "turn-marker-0");
    ui.cx.simulate_click(marker.center(), Default::default());
    ui.session(|session, _, _| assert_eq!(session.list.logical_scroll_top().item_ix, 0));
}

#[gpui::test]
fn attachment_cards_fit_and_file_only_messages_restore_after_failure(cx: &mut TestAppContext) {
    use oven_app::{Command, Input};
    let mut ui = Ui::new(cx);
    let dir = tempfile::tempdir().unwrap();
    let name = format!("{}.pdf", "测试文件 ".repeat(12));
    let pdf = dir.path().join(&name);
    let png = dir.path().join("button.png");
    std::fs::write(&pdf, b"%PDF-1.7").unwrap();
    std::fs::write(&png, include_bytes!("button.png")).unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    ui.session(|session, _, _| {
        session.tx = tx;
        session.root = dir.path().to_owned();
        session.frame.levels.provider.has_api_key = true;
    });
    ui.step(|d, _, cx| d.attach_paths(vec![pdf.clone(), png], cx));
    ui.cx.run_until_parked();
    for appearance in [Appearance::Dark, Appearance::Light] {
        ui.step(|_, _, cx| {
            cx.set_global(General {
                appearance,
                ..Default::default()
            })
        });
        for window in [crate::minimum_size(), size(px(1080.), px(760.))] {
            ui.cx.simulate_resize(window);
            ui.step(|_, _, _| {});
            let composer = bounds(&mut ui.cx, "composer");
            let file = bounds(&mut ui.cx, "attachment-file-0");
            assert!(file.is_contained_within(&composer));
            assert!(file.size.width <= px(204.));
            let close = bounds(&mut ui.cx, "remove-file-0");
            assert!(close.is_contained_within(&composer));
            assert!(
                file.right() + px(3.) <= close.left(),
                "file label {file:?} and × {close:?}"
            );
            let image = bounds(&mut ui.cx, "preview-image-0");
            assert!(image.right() + px(3.) <= bounds(&mut ui.cx, "remove-image-0").left());
            assert!(image.left() >= close.right());
        }
    }
    let file = bounds(&mut ui.cx, "attachment-file-0");
    ui.cx.simulate_click(file.center(), Default::default());
    assert_eq!(cx.opened_path(), Some(pdf));
    let remove = bounds(&mut ui.cx, "remove-image-0");
    ui.cx.simulate_click(remove.center(), Default::default());
    ui.session(|session, _, cx| {
        assert!(!session.can_drop_local_state(cx));
        assert!(session.can_submit_message(cx));
        session.send(cx);
        assert!(session.composer.draft.read(cx).items.is_empty());
        assert!(matches!(rx.try_recv(), Ok(Command::Submit {input: Input::Chat(text)}) if text == format!("@\"{name}\"")));
        let mut frame = session.frame.clone();
        frame.commands_processed += 1;
        frame.error = Some(Arc::new("refused".to_owned().into()));
        session.update(frame, cx);
        assert_eq!(session.composer.draft.read(cx).items.len(), 1);
        assert_eq!(session.composer.draft.read(cx).text,crate::ui::input::inline::OBJECT);
    });
    ui.step(|_, _, _| {});
    let remove = bounds(&mut ui.cx, "remove-file-0");
    ui.cx.simulate_click(remove.center(), Default::default());
    ui.session(|session, _, cx| {
        assert!(session.composer.draft.read(cx).items.is_empty());
        assert!(!session.can_submit_message(cx));
    });
}

#[gpui::test]
fn toast_does_not_move_the_conversation(cx: &mut TestAppContext) {
    let mut ui = active(cx);
    ui.step(|_, _, _| {});
    let composer = bounds(&mut ui.cx, "composer");
    let title = bounds(&mut ui.cx, "session-title");
    ui.session(|session, _, _| {
        session.frame.notice = Some(("saved".into(), std::time::Instant::now()))
    });
    ui.step(|_, _, _| {});
    assert!(bounds(&mut ui.cx, "global-toast").top() >= title.bottom());
    assert_eq!(bounds(&mut ui.cx, "session-title"), title);
    ui.session(|session, _, _| session.local_error("test failure".to_owned()));
    ui.step(|_, _, _| {});
    assert!(bounds(&mut ui.cx, "global-toast").bottom() < composer.top());
    assert_eq!(bounds(&mut ui.cx, "composer"), composer);
}

#[gpui::test]
fn loading_surfaces_follow_navigation_and_do_not_delay_ready_sessions(cx: &mut TestAppContext) {
    let mut ui = active(cx);
    let title = bounds(&mut ui.cx, "session-title-label");
    let startup = ui.step(|d, _, cx| {
        cx.set_reduce_motion(true);
        d.navigation.begin_startup()
    });
    ui.step(|_, _, _| {});
    let logo = bounds(&mut ui.cx, "startup-logo");
    let window = ui.cx.update(|w, _| w.viewport_size());
    assert_eq!(logo.center().x, window.width / 2.);
    assert!((logo.center().y - window.height / 2.).abs() <= px(20.));
    let next = ui.step(|d, _, _| {
        assert!(d.navigation.finish(startup, None));
        d.navigation.begin(Some("next")).unwrap()
    });
    ui.step(|_, _, _| {});
    assert!(ui.cx.debug_bounds("startup-logo").is_none());
    bounds(&mut ui.cx, "session-skeleton");
    let placeholder = bounds(&mut ui.cx, "loading-title");
    assert_eq!(placeholder.left(), title.left());
    assert!((placeholder.center().y - title.center().y).abs() <= px(1.));
    ui.step(|d, _, _| assert!(d.navigation.finish(next, Some("next"))));
    ui.step(|_, _, _| {});
    assert!(ui.cx.debug_bounds("session-skeleton").is_none());
    bounds(&mut ui.cx, "composer");
}

#[gpui::test]
fn expanded_composer_reverses_in_place_with_resized_session_and_workbench(cx: &mut TestAppContext) {
    let mut ui = active(cx);
    ui.cx.simulate_resize(size(px(1680.), px(900.)));
    ui.cx.simulate_keystrokes("secondary-shift-b k");
    ui.advance_frame(320);
    let dock = bounds(&mut ui.cx, "workbench");
    let sidebar = bounds(&mut ui.cx, "sidebar");
    let initial = bounds(&mut ui.cx, "composer");
    let handle = bounds(&mut ui.cx, "session-right").center();
    let end = handle - gpui::point(px(120.), px(0.));
    let left = gpui::MouseButton::Left;
    ui.cx.simulate_mouse_down(handle, left, Default::default());
    ui.cx.simulate_mouse_move(end, left, Default::default());
    ui.cx.simulate_mouse_up(end, left, Default::default());
    ui.session(|c, w, cx| c.composer.draft.read(cx).focus.clone().focus(w, cx));
    ui.cx.simulate_input("需求\n第一行\n第二行");
    let compact = bounds(&mut ui.cx, "composer");
    assert!(compact.size.width < initial.size.width);
    assert!(compact.size.height > initial.size.height);
    let button = bounds(&mut ui.cx, "expand-composer");
    let toggle = bounds(&mut ui.cx, "expand-composer").center();
    ui.cx.simulate_click(toggle, Default::default());
    ui.advance_frame(48);
    let moving = bounds(&mut ui.cx, "composer");
    assert!(moving.top() < compact.top());
    ui.cx.simulate_keystrokes("escape");
    assert_eq!(bounds(&mut ui.cx, "composer"), moving);
    ui.advance_frame(80);
    let returning = bounds(&mut ui.cx, "composer");
    assert!(returning.top() > moving.top() && returning.top() < compact.top());
    let toggle = bounds(&mut ui.cx, "expand-composer").center();
    ui.cx.simulate_click(toggle, Default::default());
    assert_eq!(bounds(&mut ui.cx, "composer"), returning);
    ui.advance_frame(80);
    assert!(bounds(&mut ui.cx, "composer").top() < returning.top());
    let toggle = bounds(&mut ui.cx, "expand-composer").center();
    ui.cx.simulate_click(toggle, Default::default());
    ui.advance_frame(320);
    assert_eq!(bounds(&mut ui.cx, "composer"), compact);

    ui.step(|_, _, cx| cx.set_reduce_motion(true));
    let toggle = bounds(&mut ui.cx, "expand-composer").center();
    ui.cx.simulate_click(toggle, Default::default());
    let open = bounds(&mut ui.cx, "composer");
    let header = bounds(&mut ui.cx, "session-header");
    assert!(open.top() >= header.bottom() && open.top() < moving.top());
    for card in [moving, returning, open] {
        assert_eq!(card.left(), compact.left());
        assert_eq!(card.right(), compact.right());
        assert_eq!(card.bottom(), compact.bottom());
    }
    let restore = bounds(&mut ui.cx, "expand-composer");
    assert_eq!(restore.right(), button.right());
    assert_eq!(restore.top() - open.top(), button.top() - compact.top());
    assert!(restore.top() < open.top() + px(16.));
    assert_eq!(bounds(&mut ui.cx, "workbench"), dock);
    assert_eq!(bounds(&mut ui.cx, "sidebar"), sidebar);
    ui.advance_frame(32);
    assert_eq!(bounds(&mut ui.cx, "composer"), open);
    ui.cx.simulate_keystrokes("escape");
    assert_eq!(bounds(&mut ui.cx, "composer"), compact);
}
