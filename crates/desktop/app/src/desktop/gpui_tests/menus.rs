use super::*;
use crate::desktop::{commands, sessions::Target};
use oven_app::AgentMode;
use runtime::preferences::{Appearance, General};

#[gpui::test]
fn header_and_sidebar_agree_on_the_pinned_session(cx: &mut TestAppContext) {
    Ui::new(cx).step(|d, _, cx| {
        let id = d.active.unwrap();
        let chat = d.chats.get_mut(&id).unwrap();
        chat.frame.levels.session.id = Some("saved".into());
        chat.frame.levels.session.persisted = true;
        chat.frame.levels.session.title = Some("Custom title".into());
        d.sidebar.activate(&chat.root);
        d.toggle_pin(&Target::Live(id), cx);
        let row = d.groups(cx)[0].chats[0].clone();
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
fn composer_pickers_always_show_their_arrow(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    for (id, down, up) in [
        ("mode", "mode-down", "mode-up"),
        ("model", "model-down", "model-up"),
    ] {
        let button = ui.cx.debug_bounds(id).unwrap();
        let arrow = ui.cx.debug_bounds(down).unwrap();
        assert!(button.contains(&arrow.center()));
        ui.cx
            .simulate_mouse_move(button.center(), None, Default::default());
        ui.advance_frame(500);
        assert_eq!(ui.cx.debug_bounds(down), Some(arrow));
        ui.cx.simulate_click(arrow.center(), Default::default());
        ui.advance_frame(160);
        assert_eq!(ui.cx.debug_bounds(up), Some(arrow));
        assert_eq!(ui.cx.debug_bounds(id), Some(button));
        ui.cx.simulate_keystrokes("escape");
        ui.advance_frame(160);
        assert_eq!(ui.cx.debug_bounds(down), Some(arrow));
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn project_actions_stay_visible_across_the_header(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, _, cx| {
        let chat = d.chats.get_mut(&d.active.unwrap()).unwrap();
        chat.frame.levels.session.id = Some("saved".into());
        chat.frame.levels.session.persisted = true;
        d.sidebar.activate(&chat.root);
        cx.notify();
    });
    let folder = ui.cx.debug_bounds("project-icon").unwrap();
    assert!(ui.cx.debug_bounds("project-actions").is_none());
    ui.cx
        .simulate_mouse_move(folder.center(), None, Default::default());
    ui.advance_frame(200);
    assert_eq!(ui.cx.debug_bounds("project-down"), Some(folder));
    let actions = ui.cx.debug_bounds("project-actions").unwrap();
    ui.cx
        .simulate_mouse_move(actions.center(), None, Default::default());
    ui.advance_frame(1000);
    assert_eq!(ui.cx.debug_bounds("project-actions"), Some(actions));
    ui.cx
        .simulate_mouse_move(point(px(1.), px(1.)), None, Default::default());
    ui.advance_frame(60);
    assert!(ui.cx.debug_bounds("project-actions").is_some());
    ui.advance_frame(60);
    assert!(ui.cx.debug_bounds("project-actions").is_none());
    ui.cx
        .simulate_mouse_move(folder.center(), None, Default::default());
    ui.advance_frame(200);
    ui.cx.simulate_click(folder.center(), Default::default());
    ui.advance_frame(200);
    assert_eq!(ui.cx.debug_bounds("project-right"), Some(folder));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn title_arrow_tracks_hover_and_menu_without_moving_the_label(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.chat(|chat, _, _| {
        chat.frame.levels.session.id = Some("saved".into());
        chat.frame.levels.session.persisted = true;
        chat.frame.levels.session.title = Some("评审工作区改动".into());
    });
    ui.advance_frame(0);
    let label = ui.cx.debug_bounds("chat-title-label").unwrap();
    let icon = ui.cx.debug_bounds("chat-title-down").unwrap();
    assert!(icon.left() >= label.right());
    assert!(ui.cx.debug_bounds("chat-title-up").is_none());
    ui.cx
        .simulate_mouse_move(label.center(), None, Default::default());
    ui.advance_frame(160);
    assert_eq!(ui.cx.debug_bounds("chat-title-down"), Some(icon));
    assert_eq!(ui.cx.debug_bounds("chat-title-label"), Some(label));
    ui.advance_frame(1000);
    assert!(ui.cx.debug_bounds("hint").is_none());
    ui.cx.simulate_click(icon.center(), Default::default());
    ui.advance_frame(40);
    assert_eq!(ui.cx.debug_bounds("chat-title-turning"), Some(icon));
    let popup = ui.cx.debug_bounds("session-menu").unwrap();
    ui.cx
        .simulate_mouse_move(popup.center(), None, Default::default());
    ui.advance_frame(160);
    assert_eq!(ui.cx.debug_bounds("chat-title-up"), Some(icon));
    assert_eq!(ui.cx.debug_bounds("chat-title-label"), Some(label));
    ui.cx.simulate_keystrokes("escape");
    ui.advance_frame(160);
    assert_eq!(ui.cx.debug_bounds("chat-title-down"), Some(icon));
    assert!(ui.cx.debug_bounds("chat-title-up").is_none());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn title_menu_tracks_the_active_chat(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(crate::minimum_size());
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    let header = ui.cx.debug_bounds("chat-header").unwrap();
    let workspace = ui.cx.debug_bounds("toggle-workspace").unwrap();
    assert!(workspace.is_contained_within(&header));
    assert_eq!(header.right(), crate::minimum_size().width);
    assert!(header.right() - workspace.right() <= px(16.));
    assert!(ui.cx.debug_bounds("chat-title").is_none());
    ui.chat(|chat, _, cx| {
        let mut frame = chat.frame.clone();
        Arc::make_mut(&mut frame.history).rows = vec![Arc::new(Row::new(RowKind::User, "Hello"))];
        chat.update(frame, cx);
    });
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    let title = ui.cx.debug_bounds("chat-title").unwrap();
    assert_eq!(ui.cx.debug_bounds("toggle-workspace"), Some(workspace));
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
    ui.step(|d, _, _| assert_eq!(d.menu.as_ref().unwrap().selected, Some(Key::UnpinChat)));
    ui.cx.simulate_keystrokes("escape");
    ui.step(|d, _, _| assert!(d.menu.is_none()));

    ui.chat(|c, _, _| {
        c.frame.levels.session.id = Some("saved".into());
        c.frame.levels.session.persisted = true;
        c.frame.levels.session.title = Some("Long conversation title ".repeat(20));
    });
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    let title = ui.cx.debug_bounds("chat-title").unwrap();
    let toggle = ui.cx.debug_bounds("toggle-workspace").unwrap();
    assert!(title.right() <= toggle.left());
    ui.cx
        .simulate_mouse_move(title.center(), None, Default::default());
    ui.advance_frame(1000);
    assert!(ui.cx.debug_bounds("hint").is_some());
    ui.cx.simulate_click(title.center(), Default::default());
    ui.advance_frame(160);
    assert!(ui.cx.debug_bounds("hint").is_none());
    ui.cx.simulate_keystrokes("down down enter");
    ui.step(|d, _, _| assert!(d.editor.is_some()));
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
    for toggle in ["toggle-workspace", "hide-workspace"] {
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
    ui.chat(|chat, _, _| {
        chat.frame.levels.session.id = Some("saved".into());
        chat.frame.levels.session.persisted = true;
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
                let title = ui.cx.debug_bounds("chat-title").unwrap();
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
    assert!(cx.debug_bounds("toggle-sidebar").is_none());
    let back = cx.debug_bounds("settings-back").unwrap();
    cx.simulate_click(back.center(), Default::default());
    desktop.read_with(&cx, |d, _| assert!(!d.in_settings()));
    assert!(cx.debug_bounds("settings-nav").is_some());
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
fn menus_follow_language_and_project_availability(cx: &mut TestAppContext) {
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
            assert!(!w.is_action_available(&commands::NewChat, cx));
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
    let button = ui.cx.debug_bounds("search-button").unwrap();
    ui.cx.simulate_click(button.center(), Default::default());
    let panel = ui.cx.debug_bounds("search-dialog").unwrap();
    ui.step(|d, w, cx| {
        let field = d.sidebar.search.read(cx);
        assert!(field.focus.is_focused(w));
        assert!(field.bounds().size.width > button.size.width);
        assert!(panel.contains(&field.bounds().center()));
    });
    let chats = ui.cx.debug_bounds("search-scope-1").unwrap();
    ui.cx.simulate_click(chats.center(), Default::default());
    ui.step(|d, w, cx| {
        assert!(d.search_actions(cx).is_empty());
        assert!(d.sidebar.search.read(cx).focus.is_focused(w));
    });
    ui.cx
        .simulate_click(panel.origin - point(px(4.), px(4.)), Default::default());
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
        assert!(w.is_action_available(&commands::NewChat, cx));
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
    ui.chat(|c, _, _| assert!(c.model_menu));
    ui.cx.simulate_keystrokes("escape secondary-shift-u");
    ui.step(|d, w, cx| {
        assert!(d.usage.is_some());
        assert!(!w.is_action_available(&commands::NewChat, cx));
    });
    ui.cx.simulate_keystrokes("escape");
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    ui.chat(|c, _, _| c.tx = tx);
    ui.cx.dispatch_action(commands::Mode(AgentMode::Plan));
    assert!(matches!(
        rx.try_recv(),
        Ok(Command::SetMode {
            mode: AgentMode::Plan
        })
    ));
}

#[gpui::test]
fn read_only_chat_keeps_drafts_and_retries_on_return(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    ui.chat(|c, _, _| {
        c.frame.levels.session.id = Some("shared".into());
        c.frame.levels.session.read_only = true;
        c.retry_writer = Some(Default::default());
        c.tx = tx;
    });
    ui.step(|d, _, cx| d.activate(d.active.unwrap(), cx));
    ui.cx.simulate_input("keep my draft");
    ui.step(|d, w, cx| {
        let chat = &d.chats[&d.active.unwrap()];
        assert!(!chat.can_submit_message(cx));
        assert!(!d.can_branch(chat));
        assert!(!w.is_action_available(&commands::Model, cx));
        assert!(w.is_action_available(&commands::Attach, cx));
        assert!(w.is_action_available(&commands::NewChat, cx));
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
    ui.chat(|c, _, cx| {
        assert_eq!(c.composer.draft.read(cx).text, "keep my draft");
        assert!(!c.model_menu);
        assert!(!c.command(Command::Rewind));
    });
    ui.step(|d, _, cx| {
        let id = d.active.unwrap();
        let signal = d.chats[&id].retry_writer.clone().unwrap();
        let mut notified = std::pin::pin!(signal.notified());
        assert!(!notified.as_mut().enable());
        fixture::add_chat(d, cx);
        d.select_session(Target::Live(id), cx);
        assert!(notified.as_mut().enable());
        assert_eq!(d.chats[&id].composer.draft.read(cx).text, "keep my draft");
    });
    ui.chat(|c, _, _| c.frame.levels.session.read_only = false);
    ui.chat(|c, _, cx| {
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
    ui.chat(|c, _, _| {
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
        let chat = &d.chats[&d.active.unwrap()];
        assert_ne!(chat.default_title(d.lang), "my title");
    });
}

#[gpui::test]
fn window_menu_navigates_back_and_dispatches_to_the_focused_chat(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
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
        assert_eq!(shortcut(&commands::NewChat, w, cx), "Ctrl+N");
        assert_eq!(shortcut(&commands::Reveal, w, cx), "Ctrl+Shift+R");
        assert_eq!(shortcut(&commands::FullScreen, w, cx), "F11");
        assert_eq!(shortcut(&commands::Terminal, w, cx), "");
    });
}

#[cfg(all(windows, debug_assertions))]
#[gpui::test]
fn windows_settings_keeps_menus_beside_back_button(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, _, cx| d.show_settings(cx));
    let back = ui.cx.debug_bounds("settings-back").unwrap();
    assert!(back.right() <= ui.cx.debug_bounds("window-menu-0").unwrap().left());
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
    let appearance = ui.cx.debug_bounds("app-menu-1-4").unwrap();
    ui.cx
        .simulate_mouse_move(appearance.center(), None, Default::default());
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    assert_eq!(ui.cx.debug_bounds("app-menu-1-4"), Some(appearance));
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
fn recent_projects_with_the_same_name_are_distinguishable(cx: &mut TestAppContext) {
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
fn dismissing_search_preserves_the_project_tree_scroll_position(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|s, _, _| {
        s.sidebar
            .merge_recent((0..40).map(|i| format!("project-{i}").into()).collect())
    });
    ui.step(|s, _, _| s.sidebar.tree_scroll.set_offset(point(px(0.), px(-200.))));
    let before = ui.step(|s, _, _| s.sidebar.tree_scroll.offset());
    assert!(before.y < px(0.));
    ui.cx.simulate_keystrokes("secondary-f p r o escape");
    ui.step(|s, _, _| assert_eq!(s.sidebar.tree_scroll.offset(), before));
}
