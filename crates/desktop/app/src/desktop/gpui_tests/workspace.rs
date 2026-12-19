use super::*;
use crate::desktop::Tool;

#[cfg(debug_assertions)]
fn click(ui: &mut Ui, selector: &'static str) {
    ui.cx.update(|w, cx| w.simulate_next_frame(cx));
    let bounds = ui
        .cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    ui.cx.simulate_click(bounds.center(), Default::default());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn workspace_focus_tabs_resize_and_restore(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(gpui::size(px(1440.), px(860.)));
    ui.chat(|chat, _, cx| {
        chat.composer
            .draft
            .update(cx, |f, cx| f.set("keep me".into(), cx))
    });
    click(&mut ui, "toggle-workspace");
    ui.chat(|c, w, _| assert!(c.dock.focus.is_focused(w)));
    let dock = ui.cx.debug_bounds("workspace").unwrap();
    let first = ui.cx.debug_bounds("workspace-tool-0").unwrap();
    assert_eq!(dock.size.width, px(400.));
    assert!((first.center().x - dock.center().x).abs() < px(2.));
    assert_eq!(first.size.height, px(36.));
    let handle = ui.cx.debug_bounds("resize-workspace").unwrap().center();
    let end = handle - point(px(72.), px(0.));
    let button = gpui::MouseButton::Left;
    ui.cx
        .simulate_mouse_down(handle, button, Default::default());
    ui.cx.simulate_mouse_move(end, button, Default::default());
    ui.cx.simulate_mouse_up(end, button, Default::default());
    ui.chat(|c, _, _| assert!(c.dock.width > px(460.)));
    ui.cx.simulate_keystrokes("d");
    ui.chat(|c, _, _| assert_eq!(c.dock.active, Some(Tool::Changes)));
    click(&mut ui, "workspace-add");
    ui.cx.simulate_keystrokes("k");
    click(&mut ui, "workspace-tab-0");
    ui.chat(|c, _, _| {
        assert_eq!(c.dock.active, Some(Tool::Changes));
        assert_eq!(c.dock.tabs, [Tool::Changes, Tool::Tasks]);
    });
    ui.cx.simulate_keystrokes("ctrl-tab");
    ui.chat(|c, _, _| assert_eq!(c.dock.active, Some(Tool::Tasks)));
    ui.cx.simulate_keystrokes("ctrl-shift-tab");
    ui.chat(|c, _, _| assert_eq!(c.dock.active, Some(Tool::Changes)));
    click(&mut ui, "workspace-max");
    ui.chat(|c, _, _| assert!(c.dock.maximized));
    assert!(ui.cx.debug_bounds("workspace").unwrap().size.width > px(1000.));
    click(&mut ui, "workspace-max");
    click(&mut ui, "workspace-close-0");
    ui.chat(|c, _, _| assert_eq!(c.dock.active, Some(Tool::Tasks)));
    click(&mut ui, "workspace-close-0");
    ui.chat(|c, _, _| assert!(c.dock.tabs.is_empty() && c.dock.active.is_none()));
    click(&mut ui, "hide-workspace");
    ui.chat(|c, w, cx| {
        assert!(!c.dock.open);
        assert!(c.composer.draft.read(cx).focus.is_focused(w));
        assert_eq!(c.composer.draft.read(cx).text, "keep me");
    });
}

#[gpui::test]
fn workspace_keeps_the_reader_and_does_not_capture_chat_text(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.chat(|c, _, cx| crate::desktop::sample_history::populate(c, cx));
    ui.cx
        .simulate_keystrokes("secondary-shift-b down down enter");
    ui.chat(|c, w, cx| {
        assert_eq!(c.panel(), Panel::Chat);
        assert_eq!(c.dock.active, Some(Tool::Changes));
        assert_eq!(c.list.logical_scroll_top().item_ix, 400);
        c.composer.draft.read(cx).focus.clone().focus(w, cx);
    });
    ui.cx.simulate_keystrokes("b d t");
    ui.chat(|c, _, cx| {
        assert_eq!(c.composer.draft.read(cx).text, "bdt");
        assert_eq!(c.dock.active, Some(Tool::Changes));
    });
    ui.step(|s, _, cx| {
        let original = s.active.unwrap();
        fixture::add_chat(s, cx);
        assert!(!s.chats[&s.active.unwrap()].dock.open);
        assert_eq!(s.chats[&original].dock.active, Some(Tool::Changes));
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn plugin_panel_is_live_only_while_registered_and_never_submits(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(gpui::size(px(1440.), px(860.)));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    ui.chat(|c, _, cx| {
        c.tx = tx;
        let mut frame = c.frame.clone();
        frame.plugins = Arc::new(vec![oven_app::PluginInfo {
            id: "sample".into(),
            generation: Some(1),
            panels: vec![("verify".into(), "Review".into())],
            commands: vec![("verify".into(), "Check project".into())],
            ..Default::default()
        }]);
        c.update(frame, cx);
    });
    ui.cx.simulate_keystrokes("secondary-shift-b");
    click(&mut ui, "workspace-tool-6");
    click(&mut ui, "insert-workspace-command");
    ui.chat(|c, _, cx| {
        assert_eq!(c.composer.draft.read(cx).text, "/verify ");
        assert!(rx.try_recv().is_err());
        let mut frame = c.frame.clone();
        frame.plugins = Arc::default();
        c.update(frame, cx);
        assert!(c.dock.tabs.is_empty());
        assert!(c.dock.active.is_none());
    });
}

#[gpui::test]
fn workspace_document_shortcuts_and_close_guard(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = std::path::PathBuf::from("a.txt");
    std::fs::write(dir.path().join(&path), "start").unwrap();
    ui.step(|s, w, cx| {
        s.chats.get_mut(&s.active.unwrap()).unwrap().root = dir.path().to_owned();
        s.select_tool(Some(Tool::Document(path.clone())), w, cx);
    });
    let wait = |ui: &mut Ui| {
        ui.cx.run_until_parked();
        ui.chat(|c, _, _| {
            let doc = &c.dock.docs[&path];
            assert!(doc.error.is_none(), "{:?}", doc.error);
            assert!(doc.original.is_some() && !doc.saving)
        });
    };
    wait(&mut ui);
    ui.chat(|c, w, cx| {
        let f = &c.dock.docs[&path].field;
        assert_eq!(f.read(cx).text, "start");
        assert!(f.read(cx).focus.is_focused(w));
    });
    ui.cx
        .simulate_keystrokes("secondary-a h i enter x secondary-s");
    wait(&mut ui);
    assert_eq!(
        std::fs::read_to_string(dir.path().join(&path)).unwrap(),
        "hi\nx"
    );
    ui.cx.simulate_keystrokes("z");
    let tool = Tool::Document(path.clone());
    ui.step(|s, w, cx| {
        s.close_tool(tool.clone(), false, w, cx);
        let c = &s.chats[&s.active.unwrap()];
        assert!(c.dock.docs[&path].confirm);
        assert!(!c.can_evict(cx));
        assert!(c.composer.draft.read(cx).text.is_empty());
    });
    ui.cx.dispatch_action(crate::desktop::commands::Close);
    assert!(ui.cx.has_pending_prompt());
    ui.cx.simulate_prompt_answer("Cancel");
    ui.step(|s, w, cx| s.close_tool(tool, true, w, cx));
    ui.chat(|c, _, _| assert!(c.dock.docs.is_empty()));
}

#[gpui::test]
fn workspace_inspects_recorded_actions_without_replaying_them(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    ui.chat(|c, _, cx| {
        c.tx = tx;
        let mut frame = c.frame.clone();
        let mut file = crate::model::FileChange {
            path: "test.rs".into(),
            ..Default::default()
        };
        file.append("- a\n+ b", false);
        let mut edit = Row::new(RowKind::Tool("Edit test.rs".into()), "done");
        edit.file = Some((file.path.clone(), true));
        let run = Row::new(RowKind::Tool("Run tests".into()), "tests passed");
        let history = Arc::make_mut(&mut frame.history);
        history.files = Arc::new(vec![file]);
        history.rows = vec![Arc::new(edit), Arc::new(run)];
        c.update(frame, cx);
    });
    ui.step(|s, w, cx| s.inspect_tool(0, w, cx));
    ui.chat(|c, _, _| {
        assert_eq!(c.dock.active, Some(Tool::Changes));
        assert_eq!(c.files.state.item_count(), 2);
    });
    ui.step(|s, w, cx| s.inspect_tool(1, w, cx));
    ui.chat(|c, _, _| {
        assert_eq!(c.dock.active, Some(Tool::Output));
        assert_eq!(c.dock.output.as_ref().unwrap().1.as_ref(), "tests passed");
        assert!(rx.try_recv().is_err());
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn browser_divider_stays_clear_of_webview_and_resizes_live(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(gpui::size(px(1440.), px(860.)));
    ui.cx.simulate_keystrokes("secondary-shift-b b");
    ui.chat(|c, _, _| assert_eq!(c.dock.active, Some(Tool::Browser)));
    for (offset, delta) in [(3., -85.), (-3., 60.)] {
        let handle = ui.cx.debug_bounds("resize-workspace").unwrap();
        let panel = ui.cx.debug_bounds("workspace").unwrap();
        let page = ui.cx.debug_bounds("browser-viewport").unwrap();
        assert!(handle.left() < panel.left() && handle.right() > panel.left());
        assert!(handle.right() <= page.left());
        assert_eq!(page.right(), panel.right());
        let start = point(panel.left() + px(offset), page.center().y);
        let end = start + point(px(delta), px(0.));
        let button = gpui::MouseButton::Left;
        ui.cx.simulate_mouse_down(start, button, Default::default());
        ui.cx.simulate_mouse_move(end, button, Default::default());
        let resized = ui.cx.debug_bounds("browser-viewport").unwrap();
        assert_eq!(resized.left(), page.left() + px(delta));
        assert_eq!(resized.right(), page.right());
        ui.cx.simulate_mouse_up(end, button, Default::default());
        assert_eq!(ui.cx.debug_bounds("browser-viewport"), Some(resized));
    }
    click(&mut ui, "workspace-max");
    assert!(ui.cx.debug_bounds("resize-workspace").is_none());
    let page = ui.cx.debug_bounds("browser-viewport").unwrap();
    assert_eq!(
        page.left(),
        ui.cx.debug_bounds("workspace").unwrap().left() + px(1.)
    );
}
