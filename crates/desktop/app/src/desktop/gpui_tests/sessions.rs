use super::*;
use crate::desktop::sessions::{Item as SessionItem, Target};
use std::{
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};
use tokio::sync::{mpsc, watch};

#[cfg(debug_assertions)]
#[gpui::test]
fn panel_dividers_fade_and_keep_the_indicator_centered_while_dragging(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(gpui::size(px(1600.), px(860.)));
    ui.session(|c, _, cx| {
        cx.set_reduce_motion(true);
        c.dock.set_open(true);
    });
    ui.step(|_, _, cx| cx.set_reduce_motion(false));
    for (handle, indicator) in [
        ("resize-sidebar", "sidebar-width-indicator"),
        ("resize-workbench", "workbench-width-indicator"),
    ] {
        let start = ui.cx.debug_bounds(handle).unwrap().center();
        assert!(ui.cx.debug_bounds(indicator).is_none());
        ui.cx.simulate_mouse_move(start, None, Default::default());
        ui.advance_frame(120);
        let mark = ui.cx.debug_bounds(indicator).unwrap();
        assert_eq!(mark.size, gpui::size(px(2.), px(56.)));
        assert_eq!(mark.center(), start);
        let end = start + point(px(32.), px(0.));
        let button = gpui::MouseButton::Left;
        ui.cx.simulate_mouse_down(start, button, Default::default());
        ui.cx.simulate_mouse_move(end, button, Default::default());
        ui.advance_frame(200);
        assert_eq!(ui.cx.debug_bounds(indicator).unwrap().center(), end);
        ui.cx.simulate_mouse_up(end, button, Default::default());
        ui.advance_frame(200);
        assert_eq!(ui.cx.debug_bounds(indicator).unwrap().center(), end);
        ui.cx
            .simulate_mouse_move(point(px(1.), px(1.)), None, Default::default());
        ui.advance_frame(60);
        assert!(ui.cx.debug_bounds(indicator).is_some());
        ui.advance_frame(60);
        assert!(ui.cx.debug_bounds(indicator).is_none());
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn touching_sidebar_and_workbench_edges_can_resize_independently(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.session(|c, w, cx| {
        cx.set_reduce_motion(true);
        c.dock.width = w.viewport_size().width;
        c.dock.set_open(true);
        cx.notify();
    });
    for offset in [-3., 3.] {
        let sidebar = ui.cx.debug_bounds("sidebar").unwrap();
        let dock = ui.cx.debug_bounds("workbench").unwrap();
        assert_eq!(sidebar.right(), dock.left());
        let start = point(sidebar.right() + px(offset), sidebar.center().y);
        let end = start + point(px(32.), px(0.));
        let button = gpui::MouseButton::Left;
        ui.cx.simulate_mouse_down(start, button, Default::default());
        ui.cx.simulate_mouse_move(end, button, Default::default());
        ui.cx.simulate_mouse_up(end, button, Default::default());
        let delta = if offset < 0. { px(32.) } else { px(0.) };
        assert_eq!(
            ui.cx.debug_bounds("sidebar").unwrap().right(),
            sidebar.right() + delta
        );
        assert_eq!(
            ui.cx.debug_bounds("workbench").unwrap().left(),
            dock.left() + px(32.)
        );
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn sidebar_divider_tracks_the_pointer_and_keeps_the_preferred_width(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|_, _, cx| cx.set_reduce_motion(true));
    let wide = gpui::size(px(1440.), px(860.));
    ui.cx.simulate_resize(wide);
    let width = |cx: &mut VisualTestContext| cx.debug_bounds("sidebar").unwrap().size.width;
    assert_eq!(width(&mut ui.cx), px(260.));
    for (offset, delta, expected) in [(-3., -120., 208.), (3., 144., 352.)] {
        let handle = ui.cx.debug_bounds("resize-sidebar").unwrap();
        assert_eq!(handle.center().x, width(&mut ui.cx));
        let start = handle.center() + point(px(offset), px(0.));
        let end = start + point(px(delta), px(0.));
        let button = gpui::MouseButton::Left;
        ui.cx.simulate_mouse_down(start, button, Default::default());
        ui.cx.simulate_mouse_move(end, button, Default::default());
        assert_eq!(width(&mut ui.cx), px(expected));
        ui.cx.simulate_mouse_up(end, button, Default::default());
        assert_eq!(width(&mut ui.cx), px(expected));
    }
    ui.cx.simulate_keystrokes("secondary-b");
    assert!(ui.cx.debug_bounds("resize-sidebar").is_none());
    ui.cx.simulate_keystrokes("secondary-b");
    assert_eq!(width(&mut ui.cx), px(352.));
    ui.cx.simulate_resize(crate::minimum_size());
    assert_eq!(width(&mut ui.cx), crate::minimum_size().width - px(504.));
    ui.cx.simulate_resize(wide);
    assert_eq!(width(&mut ui.cx), px(352.));
}

#[gpui::test]
fn workspace_order_uses_latest_session_even_when_collapsed_or_filtered(cx: &mut TestAppContext) {
    let (desktop, mut cx) = desktop(cx);
    desktop.update(&mut cx, |d, cx| {
        let row = |title: &str, seconds| runtime::SavedSession {
            title: title.into(),
            custom_title: None,
            modified: SystemTime::UNIX_EPOCH + Duration::from_secs(seconds),
        };
        let mut sidebar = super::super::sidebar::Sidebar::new(Default::default(), cx);
        sidebar.merge_recent(vec!["empty".into(), "b".into(), "c".into(), "a".into()]);
        sidebar.activate(&"b".into());
        assert!(sidebar.groups(&d.sessions, d.lang, cx).is_empty());
        sidebar
            .finish_startup_history(Ok([
                ("a".into(), [("1".into(), row("match", 2))].into()),
                ("b".into(), [("2".into(), row("match", 2))].into()),
                (
                    "c".into(),
                    [
                        ("3".into(), row("latest", 3)),
                        ("4".into(), row("match", 1)),
                    ]
                    .into(),
                ),
                ("empty".into(), Default::default()),
            ]
            .into()))
            .unwrap();
        let names = |groups: &[super::super::sessions::Group]| {
            groups
                .iter()
                .map(|g| g.name.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(sidebar.groups(&d.sessions, d.lang, cx)),
            ["c", "a", "b", "empty"]
        );
        sidebar.toggle_pin(&Target::Saved("c".into(), "4".into()), &d.sessions);
        sidebar.search.update(cx, |f, cx| f.set("match".into(), cx));
        assert_eq!(
            names(sidebar.results(&d.sessions, d.lang, cx)),
            ["c", "a", "b"]
        );
        sidebar.begin_delete("3".into());
        assert_eq!(
            names(sidebar.groups(&d.sessions, d.lang, cx)),
            ["a", "b", "c", "empty"]
        );
        sidebar.restore("3");
        assert_eq!(
            names(sidebar.groups(&d.sessions, d.lang, cx)),
            ["c", "a", "b", "empty"]
        );
    });
}

#[gpui::test]
fn workspace_moves_on_new_messages_but_not_drafts_or_resume(cx: &mut TestAppContext) {
    Ui::new(cx).step(|d, _, cx| {
        let id = d.active.unwrap();
        let root = d.sessions[&id].root.clone();
        let other = std::path::PathBuf::from("other");
        d.sidebar.merge_recent(vec![other.clone()]);
        d.sidebar.remember(
            other.clone(),
            "newer".into(),
            runtime::SavedSession {
                title: "newer".into(),
                custom_title: None,
                modified: SystemTime::UNIX_EPOCH + Duration::from_secs(2),
            },
        );
        d.sessions.get_mut(&id).unwrap().modified = Some(SystemTime::now());
        d.sidebar.activate(&root);
        assert_eq!(d.groups(cx)[0].root, other);

        let session = d.sessions.get_mut(&id).unwrap();
        session.frame.levels.session.id = Some("older".into());
        session.frame.levels.session.persisted = true;
        session.modified = Some(SystemTime::UNIX_EPOCH);
        let mut frame = session.frame.clone();
        d.sidebar.activate(&root);
        assert_eq!(d.groups(cx)[0].root, other);
        Arc::make_mut(&mut frame.history)
            .blocks
            .push(Arc::new(Block::new(BlockKind::User, "hello")));
        d.apply_frame(id, frame, cx);
        assert_eq!(d.groups(cx)[0].root, root);
    });
}

#[gpui::test]
fn only_the_selected_session_has_a_selection_background(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, _, _| {
        let session = d.sessions.get_mut(&d.active.unwrap()).unwrap();
        session.frame.levels.session.id = Some("saved".into());
        session.frame.levels.session.persisted = true;
        d.sidebar.activate(&session.root);
    });
    let (selected, scale, quads, tree) = ui.step(|d, w, _| {
        (
            gpui::Background::from(gpui::rgb(d.theme.selected)),
            w.scale_factor(),
            w.painted_quads(),
            d.sidebar.tree_scroll.bounds(),
        )
    });
    let mut highlighted = |selector, row: f32| {
        let center = if cfg!(debug_assertions) {
            ui.cx.debug_bounds(selector).unwrap().center()
        } else {
            point(tree.center().x, tree.top() + px(16. + 32. * row))
        }
        .scale(scale);
        quads
            .iter()
            .any(|quad| quad.background == selected && quad.bounds.contains(&center))
    };
    assert!(highlighted("session-row-0", 1.));
    assert!(!highlighted("workspace-row-0", 0.));
    if cfg!(debug_assertions) {
        assert!(ui.cx.debug_bounds("session-branch-0").is_some());
        assert!(ui.cx.debug_bounds("toggle-side-chats-0").is_none());
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn regular_session_tree_ends_at_the_last_visible_session_after_loading_more(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::new(cx);
    ui.step(|d, _, _| {
        let root = d.active_session().unwrap().root.clone();
        d.sidebar.activate(&root);
        for i in 0..7 {
            d.sidebar.remember(
                root.clone(),
                i.to_string(),
                runtime::SavedSession {
                    title: format!("Chat {i}"),
                    custom_title: None,
                    modified: SystemTime::UNIX_EPOCH,
                },
            );
        }
    });
    let check_end = |ui: &mut Ui, selector| {
        ui.cx.update(|w, cx| w.simulate_next_frame(cx));
        let row = ui.cx.debug_bounds(selector).unwrap();
        assert_eq!(row.size.height, px(32.));
        let end = ui.cx.debug_bounds("session-tree-end").unwrap();
        assert_eq!(end.top(), row.top());
        assert_eq!(end.bottom(), row.center().y);
        assert_eq!(
            end.left(),
            ui.cx.debug_bounds("session-branch-0").unwrap().left()
        );
        assert!(ui.cx.debug_bounds("toggle-side-chats-0").is_none());
        assert!(ui.cx.debug_bounds("new-chat").is_some());
    };
    check_end(&mut ui, "session-row-5");
    let more = ui.cx.debug_bounds("more-sessions").unwrap();
    ui.cx.simulate_click(more.center(), Default::default());
    check_end(&mut ui, "session-row-6");
    assert!(ui.cx.debug_bounds("more-sessions").is_none());
    ui.step(|d, _, _| {
        let root = d.active_session().unwrap().root.clone();
        assert!(!d.sidebar.toggle_folder(&root));
        assert!(d.sidebar.toggle_folder(&root));
    });
    check_end(&mut ui, "session-row-6");
}

#[cfg(debug_assertions)]
#[gpui::test]
fn pinned_session_tree_continues_past_side_chats_but_search_stays_flat(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, _, _| {
        let c = d.active_session_mut().unwrap();
        c.frame.levels.session.id = Some("aside".into());
        c.frame.levels.session.persisted = true;
        c.modified = Some(SystemTime::now());
        c.frame.levels.subagents = Arc::new(vec![tree_node(c.frame.levels.agent_id)]);
        let root = c.root.clone();
        for id in ["parent", "next"] {
            d.sidebar.remember(
                root.clone(),
                id.into(),
                runtime::SavedSession {
                    title: id.into(),
                    custom_title: None,
                    modified: SystemTime::UNIX_EPOCH,
                },
            );
        }
        d.sidebar.parents.insert("aside".into(), "parent".into());
        d.sidebar
            .toggle_pin(&Target::Saved(root.clone(), "parent".into()), &d.sessions);
        d.sidebar.activate(&root);
    });
    let parent = ui.cx.debug_bounds("session-branch-0").unwrap();
    let trunk = ui.cx.debug_bounds("session-trunk-1").unwrap();
    let side = ui.cx.debug_bounds("side-tree-end").unwrap();
    let toggle = ui.cx.debug_bounds("toggle-side-chats-0").unwrap();
    let end = ui.cx.debug_bounds("session-tree-end").unwrap();
    assert_eq!(parent.left(), trunk.left());
    assert_eq!(trunk.left(), end.left());
    assert!(parent.left() < side.left());
    assert_eq!(side.left(), toggle.center().x);
    assert_eq!(parent.bottom(), trunk.top());
    assert_eq!(trunk.bottom(), end.top());
    assert!(ui.cx.debug_bounds("subagent-row-42").is_none());
    assert!(ui.cx.debug_bounds("toggle-side-chats-1").is_none());
    ui.cx.simulate_click(toggle.center(), Default::default());
    assert!(ui.cx.debug_bounds("side-chat-count-0").is_some());
    assert!(ui.cx.debug_bounds("side-chat-row-1").is_none());
    assert_eq!(
        ui.cx.debug_bounds("session-tree-end").unwrap().top(),
        parent.bottom()
    );
    ui.step(|d, _, _| {
        let root = d.active_session().unwrap().root.clone();
        assert!(!d.sidebar.toggle_folder(&root));
    });
    ui.cx.simulate_keystrokes("secondary-f");
    ui.step(|_, _, _| {});
    assert!(ui.cx.debug_bounds("session-row-1").is_some());
    assert!(ui.cx.debug_bounds("session-branch-1").is_none());
    assert!(ui.cx.debug_bounds("side-tree-end").is_none());
    assert!(ui.cx.debug_bounds("toggle-side-chats-0").is_none());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn side_chats_share_their_parent_page_and_remain_searchable_when_folded(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_resize(gpui::size(px(1080.), px(760.)));
    ui.step(|d, _, _| {
        let root = d.active_session().unwrap().root.clone();
        d.sidebar.activate(&root);
        for id in ["aside-new", "aside-old"] {
            d.sidebar.parents.insert(id.into(), "parent".into());
        }
        let ids = [
            "aside-new",
            "parent",
            "b",
            "c",
            "d",
            "e",
            "f",
            "g",
            "h",
            "aside-old",
        ];
        for (i, id) in ids.into_iter().rev().enumerate() {
            d.sidebar.remember(
                root.clone(),
                id.into(),
                runtime::SavedSession {
                    title: id.into(),
                    custom_title: None,
                    modified: SystemTime::UNIX_EPOCH + Duration::from_secs(i as u64),
                },
            );
        }
    });
    assert!(ui.cx.debug_bounds("side-chat-row-0").is_some());
    assert!(ui.cx.debug_bounds("side-chat-row-8").is_some());
    assert!(ui.cx.debug_bounds("session-row-6").is_some());
    assert!(ui.cx.debug_bounds("session-row-7").is_none());
    let toggle = ui.cx.debug_bounds("toggle-side-chats-1").unwrap();
    ui.cx.simulate_click(toggle.center(), Default::default());
    assert!(ui.cx.debug_bounds("side-chat-count-1").is_some());
    assert!(ui.cx.debug_bounds("side-chat-row-0").is_none());
    let more = ui.cx.debug_bounds("more-sessions").unwrap();
    ui.cx.simulate_click(more.center(), Default::default());
    assert!(ui.cx.debug_bounds("session-row-8").is_some());
    assert!(ui.cx.debug_bounds("side-chat-row-9").is_none());
    assert!(ui.cx.debug_bounds("more-sessions").is_none());

    ui.cx.simulate_keystrokes("secondary-f a s i d e");
    ui.step(|d, _, cx| {
        let groups = d.sidebar.results(&d.sessions, d.lang, cx);
        let titles: Vec<_> = groups[0]
            .sessions
            .iter()
            .map(|i| i.title.as_ref())
            .collect();
        assert_eq!(titles, ["aside-new", "aside-old"]);
    });
    ui.cx.simulate_keystrokes("escape");
    let toggle = ui.cx.debug_bounds("toggle-side-chats-1").unwrap();
    ui.cx.simulate_click(toggle.center(), Default::default());
    assert!(ui.cx.debug_bounds("side-chat-row-9").is_some());
    assert!(ui.cx.debug_bounds("side-chat-count-1").is_none());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn session_search_matches_titles_across_pages_and_returns_from_rename(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.cx.simulate_accessibility_activation();
    ui.step(|d, _, _| {
        let root = d.active_session().unwrap().root.clone();
        for i in 0..14 {
            d.sidebar.remember(
                root.clone(),
                i.to_string(),
                runtime::SavedSession {
                    title: if i == 0 {
                        "Fixture notes".into()
                    } else {
                        format!("Chat {i}")
                    },
                    custom_title: None,
                    modified: SystemTime::UNIX_EPOCH + Duration::from_secs(i),
                },
            );
        }
    });
    ui.cx.simulate_keystrokes("secondary-f");
    let count = |ui: &mut Ui| {
        ui.step(|d, _, cx| {
            d.sidebar
                .results(&d.sessions, d.lang, cx)
                .iter()
                .map(|g| g.sessions.len())
                .sum::<usize>()
        })
    };
    assert_eq!(count(&mut ui), 14);
    ui.cx.simulate_keystrokes("f i x");
    assert_eq!(count(&mut ui), 14);
    let scope = ui.cx.debug_bounds("search-scope-1").unwrap();
    ui.cx.simulate_click(scope.center(), Default::default());
    assert_eq!(count(&mut ui), 1);
    ui.cx.simulate_keystrokes("down");
    ui.step(|d, w, cx| d.open_editor("0".into(), "Fixture notes".into(), w, cx));
    ui.cx.simulate_keystrokes("escape");
    ui.step(|d, w, cx| {
        assert!(d.editor.is_none() && d.sidebar.filtering);
        assert!(d.sidebar.search.read(cx).focus.is_focused(w));
        assert_eq!(d.sidebar.search.read(cx).text, "fix");
    });
    ui.cx.simulate_keystrokes("z");
    assert_eq!(count(&mut ui), 0);
}

#[gpui::test]
fn resuming_an_older_session_preserves_order_until_a_message_arrives(cx: &mut TestAppContext) {
    Ui::new(cx).step(|d, _, cx| {
        let older = d.active.unwrap();
        let newer = fixture::add_session(d, cx);
        for (id, name, seconds) in [(older, "older", 1), (newer, "newer", 2)] {
            let session = d.sessions.get_mut(&id).unwrap();
            session.frame.levels.session.id = Some(name.into());
            session.frame.levels.session.persisted = true;
            let mut frame = session.frame.clone();
            Arc::make_mut(&mut frame.history)
                .blocks
                .push(Arc::new(Block::new(BlockKind::User, name)));
            d.apply_frame(id, frame, cx);
            d.sessions.get_mut(&id).unwrap().modified =
                Some(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds));
        }
        let (tx, _rx) = mpsc::unbounded_channel();
        d.sessions.get_mut(&older).unwrap().tx = tx;
        d.activate(older, cx);
        let mut frame = d.sessions[&older].frame.clone();
        // Resuming rebuilds both the history and its rows from the same messages.
        Arc::make_mut(&mut frame.history).blocks[0] =
            Arc::new(Block::new(BlockKind::User, "older"));
        let modified = d.sessions[&older].modified;
        d.apply_frame(older, frame.clone(), cx);
        assert_eq!(d.sessions[&older].modified, modified);
        let rows = &d.sidebar.groups(&d.sessions, d.lang, cx)[0].sessions;
        assert!(rows[0].target == Target::Live(newer));

        Arc::make_mut(&mut frame.history)
            .blocks
            .push(Arc::new(Block::new(BlockKind::Assistant, "reply")));
        d.apply_frame(older, frame, cx);
        assert!(d.sessions[&older].modified > modified);
        let rows = &d.sidebar.groups(&d.sessions, d.lang, cx)[0].sessions;
        assert!(rows[0].target == Target::Live(older));
    });
}

fn cached_session(cx: &mut TestAppContext) -> (Ui, LocalSessionId, std::path::PathBuf) {
    let root = std::env::current_dir().unwrap();
    let dir = oven_app::dirs::sessions_dir().unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("saved.jsonl");
    // Match the session writer, including verbatim Windows paths.
    let canonical = oven_app::session::canonical_root(&root);
    let meta = serde_json::json!({
        "type": "session_meta", "root": canonical, "working_dir": canonical,
        "created_at": 1, "format_version": 3, "title": "original"
    });
    let user = serde_json::json!({"type":"message","role":"user","timestamp":2,"content":[{"type":"text","text":"hi"}]});
    std::fs::write(&path, format!("{meta}\n{user}\n")).unwrap();
    let mut ui = Ui::new(cx);
    let id = ui.step(|d, _, cx| {
        d.workers = Arc::new(Workers::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        ));
        let id = d.active.unwrap();
        let session = d.sessions.get_mut(&id).unwrap();
        session.root = root;
        session.frame.levels.session.id = Some("saved".into());
        session.frame.levels.session.persisted = true;
        session.frame.levels.session.title = Some("original".into());
        session.visible = Some(watch::channel(false).0);
        fixture::add_session(d, cx);
        id
    });
    (ui, id, path)
}

fn wait_for(ui: &mut Ui, done: impl Fn(&Desktop) -> bool) {
    let start = Instant::now();
    // GPUI checks that its futures are awakened on the test thread.
    let workers = ui.step(|d, _, _| d.workers.clone());
    loop {
        workers.rt.block_on(tokio::task::yield_now());
        ui.cx.run_until_parked();
        if ui.step(|d, _, _| done(d)) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "worker did not reply"
        );
    }
}

#[gpui::test]
fn hidden_rename_obeys_writer_lock_and_updates_cached_title(cx: &mut TestAppContext) {
    if !runtime::tests::in_test_home(
        "desktop::gpui_tests::sessions::hidden_rename_obeys_writer_lock_and_updates_cached_title",
    ) {
        return;
    }
    let (mut ui, id, path) = cached_session(cx);
    let (sender, mut requests) = mpsc::unbounded_channel();
    let (visible, _visibility) = watch::channel(false);
    let lock = std::fs::File::create(path.with_extension("lock")).unwrap();
    lock.try_lock().unwrap();
    ui.step(|d, _, cx| {
        let session = d.sessions.get_mut(&id).unwrap();
        session.visible = Some(visible);
        session.rename = Some(sender);
        d.save_title("saved".into(), "denied".into(), cx);
    });
    assert!(
        requests.try_recv().is_err(),
        "rename sent to a sleeping worker"
    );
    wait_for(&mut ui, |d| d.error.is_some());
    assert!(std::fs::read_to_string(&path).unwrap().contains("original"));
    drop(lock);
    ui.step(|d, _, cx| {
        d.error = None;
        d.save_title("saved".into(), "new title".into(), cx);
    });
    wait_for(&mut ui, |d| d.sessions[&id].title(d.lang) == "new title");
    assert!(std::fs::read_to_string(path).unwrap().contains("new title"));
    ui.step(|d, _, _| {
        assert_ne!(d.active, Some(id));
        assert!(d.error.is_none());
    });
}

#[gpui::test]
fn reopening_closed_session_retries_after_failure_without_losing_draft(cx: &mut TestAppContext) {
    if !runtime::tests::in_test_home(
        "desktop::gpui_tests::sessions::reopening_closed_session_retries_after_failure_without_losing_draft",
    ) {
        return;
    }
    let (mut ui, id, _) = cached_session(cx);
    let root = std::env::current_dir().unwrap();
    ui.step(|d, _, cx| {
        let session = d.sessions.get_mut(&id).unwrap();
        session.root = root.join("missing");
        session.frame.levels.session.read_only = true;
        session
            .composer
            .draft
            .update(cx, |field, cx| field.set("keep me".into(), cx));
        d.activate(id, cx);
    });
    wait_for(&mut ui, |d| d.sessions[&id].error().is_some());
    let other = ui.step(|d, _, cx| {
        d.sessions.get_mut(&id).unwrap().root = root.clone();
        d.open(root, Some("saved".into()), cx);
        assert!(d.sessions[&id].reconnecting);
        d.activate(id, cx);
        assert!(!d.sessions[&id].idle());
        let other = *d.sessions.keys().find(|i| **i != id).unwrap();
        d.activate(other, cx);
        other
    });
    wait_for(&mut ui, |d| !d.sessions[&id].tx.is_closed());
    ui.step(|d, _, cx| {
        assert_eq!(d.active, Some(other));
        assert!(d.sessions[&id].detached());
        d.activate(id, cx);
        let session = &d.sessions[&id];
        assert!(!session.detached());
        assert_eq!(session.error(), None);
        assert!(!session.read_only());
        assert_eq!(session.frame.levels.session.id.as_deref(), Some("saved"));
        assert_eq!(session.composer.draft.read(cx).text, "keep me");
        assert_eq!(d.active, Some(id));
        assert_eq!(d.sessions.len(), 2);
    });
}

#[gpui::test]
fn hidden_session_can_be_deleted_after_remote_completion(cx: &mut TestAppContext) {
    if !runtime::tests::in_test_home(
        "desktop::gpui_tests::sessions::hidden_session_can_be_deleted_after_remote_completion",
    ) {
        return;
    }
    let (mut ui, id, path) = cached_session(cx);
    let current = ui.step(|d, _, _| d.active.unwrap());
    let (tx, _commands) = mpsc::unbounded_channel();
    let (visible, _visibility) = watch::channel(false);
    let mut summary = ui.step(|d, _, _| {
        let c = d.sessions.get_mut(&id).unwrap();
        c.tx = tx;
        c.visible = Some(visible);
        c.frame.levels.phase = AppPhase::Running {
            turn_id: TurnId::next(),
        };
        oven_client::Summary {
            end: None,
            message_count: 0,
            root: c.root.clone(),
            id: "saved".into(),
            title: None,
            active: true,
            waiting: false,
            persisted: true,
        }
    });
    for active in [true, false] {
        summary.active = active;
        ui.step(|d, w, cx| {
            d.apply_directory(vec![summary.clone()], cx);
            assert_eq!(d.sidebar.can_evict(&d.sessions[&id], cx), !active);
            d.confirm_delete(
                Rc::new(SessionItem {
                    target: Target::Live(id),
                    title: "original".into(),
                    pinned: false,
                    modified: None,
                }),
                w,
                cx,
            );
        });
        ui.cx
            .simulate_prompt_answer(Locale::En.get(Key::DeleteSession));
        ui.cx.run_until_parked();
        ui.step(|d, _, _| {
            assert_eq!(d.sessions.contains_key(&id), active);
            assert_eq!(d.error.is_some(), active);
            assert_eq!(d.active, Some(current));
            assert!(!d.navigation.loading());
        });
    }
    wait_for(&mut ui, |_| !path.exists());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn deleting_the_only_session_skips_the_welcome_screen_while_opening(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, w, cx| {
        d.confirm_delete(
            Rc::new(SessionItem {
                target: Target::Live(d.active.unwrap()),
                title: "draft".into(),
                pinned: false,
                modified: None,
            }),
            w,
            cx,
        );
    });
    ui.cx
        .simulate_prompt_answer(Locale::En.get(Key::DeleteSession));
    ui.cx.run_until_parked();
    ui.step(|d, _, _| {
        assert!(d.active.is_none());
        assert!(d.navigation.loading());
    });
    assert!(ui.cx.debug_bounds("open-workspace").is_none());
}

#[gpui::test]
fn workspace_plus_restores_hidden_text_and_images(cx: &mut TestAppContext) {
    Ui::new(cx).step(|d, _, cx| {
        let id = d.active.unwrap();
        let session = d.sessions.get_mut(&id).unwrap();
        let root = session.root.clone();
        session.composer.draft.update(cx, |f, cx| {
            f.insert_item(
                crate::ui::input::inline::Item::Image(oven_llm::ImageRef {
                    id: "screenshot".into(),
                    media_type: "image/png".into(),
                    width: 1,
                    height: 1,
                    bytes: 1,
                    reader: None,
                }),
                cx,
            )
        });
        d.sidebar.activate(&root);
        assert!(d.groups(cx)[0].sessions.is_empty());
        assert!(!d.groups(cx)[0].expanded);
        d.sidebar.toggle_folder(&root);
        d.sidebar.toggle_folder(&root);
        assert!(!d.groups(cx)[0].expanded);
        let other = fixture::add_session(d, cx);
        d.sessions.get_mut(&other).unwrap().root = "another".into();
        d.open(root.clone(), None, cx);
        assert_eq!(d.active, Some(id));
        d.sessions[&id].composer.draft.update(cx, |f, cx| {
            f.insert_fragment(
                0..0,
                crate::ui::input::inline::Fragment {
                    text: "unsent".into(),
                    ..Default::default()
                },
                cx,
            )
        });
        d.activate(other, cx);
        d.open(root.clone(), None, cx);
        d.open(root, None, cx);
        assert_eq!(d.active, Some(id));
        assert!(!d.navigation.loading());
        let session = &d.sessions[&id];
        assert_eq!(session.composer.draft.read(cx).text, "unsent\u{fffc}");
        assert_eq!(
            session.composer.draft.read(cx).images().next().unwrap().id,
            "screenshot"
        );
        assert!(d.groups(cx).iter().all(|group| group.sessions.is_empty()));
    });
}

#[gpui::test]
fn pinned_blank_session_survives_switch_with_runtime_id(cx: &mut TestAppContext) {
    Ui::new(cx).step(|d, _, cx| {
        let id = d.active.unwrap();
        let c = d.sessions.get_mut(&id).unwrap();
        c.frame.levels.session.id = Some("transient".into());
        let (visible, _visibility) = watch::channel(true);
        c.visible = Some(visible);
        let root = c.root.clone();
        d.sidebar.activate(&root);
        d.toggle_pin(&Target::Live(id), cx);
        d.apply_frame(id, d.sessions[&id].frame.clone(), cx);
        d.set_active(None, cx);
        fixture::add_session(d, cx);
        d.trim_sessions(cx);
        assert!(d.sessions.contains_key(&id));
        assert!(d.sidebar.draft_pinned(id));
        assert!(matches!(d.sidebar.saved_pins(), runtime::Preference::Pins(ids) if ids.is_empty()));
        let rows = &d.sidebar.groups(&d.sessions, d.lang, cx)[0].sessions;
        assert!(rows.is_empty());
        d.toggle_pin(&Target::Live(id), cx);
        assert!(!d.sessions.contains_key(&id));
    });
}

#[gpui::test]
fn hidden_session_waits_for_local_receipts_and_remote_work(cx: &mut TestAppContext) {
    Ui::new(cx).step(|d, _, cx| {
        let id = d.active.unwrap();
        let c = d.sessions.get_mut(&id).unwrap();
        let (tx, _commands) = mpsc::unbounded_channel();
        let (visible, _visibility) = watch::channel(true);
        c.tx = tx;
        c.visible = Some(visible);
        c.frame.levels.session.id = Some("shared".into());
        c.frame.levels.session.persisted = true;
        assert!(c.command(Command::Rewind));
        let root = c.root.clone();
        d.set_active(None, cx);
        assert!(!d.sessions[&id].detached());
        assert!(!d.sidebar.can_evict(&d.sessions[&id], cx));
        let mut frame = d.sessions[&id].frame.clone();
        frame.commands_processed += 1;
        d.apply_frame(id, frame, cx);
        assert!(d.sessions[&id].detached());
        d.apply_directory(
            vec![oven_client::Summary {
                end: None,
                message_count: 0,
                root,
                id: "shared".into(),
                title: None,
                persisted: true,
                active: true,
                waiting: true,
            }],
            cx,
        );
        assert!(!d.sidebar.can_evict(&d.sessions[&id], cx));
        d.apply_directory(vec![], cx);
        assert!(d.sidebar.can_evict(&d.sessions[&id], cx));
    });
}

#[gpui::test]
fn hiding_a_busy_reader_yields_control_but_preserves_remote_work(cx: &mut TestAppContext) {
    Ui::new(cx).step(|d, _, cx| {
        let id = d.active.unwrap();
        let session = d.sessions.get_mut(&id).unwrap();
        let (tx, _rx) = mpsc::unbounded_channel();
        let (visible, _visibility) = watch::channel(true);
        session.tx = tx;
        session.visible = Some(visible);
        session.frame.levels.session.id = Some("terminal".into());
        session.frame.levels.session.persisted = true;
        session.frame.levels.session.read_only = true;
        session.frame.levels.phase = AppPhase::Running {
            turn_id: TurnId::next(),
        };
        let root = session.root.clone();
        d.apply_directory(
            vec![oven_client::Summary {
                end: None,
                message_count: 0,
                root,
                id: "terminal".into(),
                title: None,
                persisted: true,
                active: true,
                waiting: false,
            }],
            cx,
        );
        assert!(!d.sidebar.can_evict(&d.sessions[&id], cx));
        d.set_active(None, cx);
        assert!(d.sessions[&id].detached());
        assert!(!d.sidebar.can_evict(&d.sessions[&id], cx));
        d.apply_directory(vec![], cx);
        assert!(d.sidebar.can_evict(&d.sessions[&id], cx));
    });
}

#[gpui::test]
fn switching_workspaces_keeps_pending_and_running_turns_attached(cx: &mut TestAppContext) {
    use oven_app::{InputId, QueuedInputView};
    let mut ui = Ui::new(cx);
    let (visible, watch) = watch::channel(true);
    let (tx, mut commands) = mpsc::unbounded_channel();
    let (a, b) = ui.step(|d, _, cx| {
        let b = d.active.unwrap();
        let a = fixture::add_session(d, cx);
        let session = d.sessions.get_mut(&a).unwrap();
        session.root = "other".into();
        session.tx = tx;
        session.visible = Some(visible);
        session.frame.levels.session.id = Some("working".into());
        session.frame.levels.session.persisted = true;
        let mut frame = session.frame.clone();
        frame.awaiting_turn = true;
        d.apply_frame(a, frame.clone(), cx);
        d.activate(b, cx);
        assert!(!d.sessions[&a].detached());
        frame.awaiting_turn = false;
        frame.queued_inputs = Arc::new(vec![QueuedInputView {
            id: InputId::next(),
            label: "next".into(),
            deferred: true,
            delivery: None,
        }]);
        d.apply_frame(a, frame.clone(), cx);
        assert!(!d.sessions[&a].detached());
        frame.queued_inputs = Arc::default();
        for phase in [
            AppPhase::Preparing,
            AppPhase::Compacting { id: TurnId::next() },
            AppPhase::Running {
                turn_id: TurnId::next(),
            },
        ] {
            frame.levels.phase = phase;
            d.apply_frame(a, frame.clone(), cx);
            d.activate(a, cx);
            d.activate(b, cx);
            assert!(!d.sessions[&a].detached());
            assert!(!d.sidebar.can_evict(&d.sessions[&a], cx));
        }
        (a, b)
    });
    let request = super::questions::request_approval(&mut ui, a);
    ui.step(|d, _, cx| {
        assert_eq!(d.active, Some(b));
        assert_eq!(
            d.sidebar.status(&Target::Live(a), &d.sessions),
            Some(Key::Waiting)
        );
        assert!(!watch.has_changed().unwrap());
        d.activate(a, cx);
        assert_eq!(d.sessions[&a].pending().unwrap().id, request);
        d.activate(b, cx);
        assert!(commands.try_recv().is_err());
        let mut frame = d.sessions[&a].frame.clone();
        frame.levels.phase = AppPhase::Idle;
        frame.pending = None;
        d.apply_frame(a, frame, cx);
        assert!(d.sessions[&a].detached());
        assert!(d.sidebar.can_evict(&d.sessions[&a], cx));
    });
}

#[gpui::test]
fn draft_pin_migrates_on_first_save_even_after_detach(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, w, cx| {
        let id = d.active.unwrap();
        let c = d.sessions.get_mut(&id).unwrap();
        let (visible, _visibility) = watch::channel(true);
        c.visible = Some(visible);
        c.frame.levels.session.id = Some("first".into());
        let root = c.root.clone();
        d.rename_session(w, cx);
        assert!(d.editor.is_none());
        d.toggle_pin(&Target::Live(id), cx);
        d.set_active(None, cx);
        fixture::add_session(d, cx);
        let mut summary = oven_client::Summary {
            end: None,
            message_count: 0,
            root,
            id: "first".into(),
            title: None,
            persisted: false,
            active: true,
            waiting: false,
        };
        d.apply_directory(vec![summary.clone()], cx);
        d.sync_saved_sessions(cx);
        assert!(d.sidebar.draft_pinned(id));
        summary.persisted = true;
        summary.active = false;
        d.apply_directory(vec![summary], cx);
        d.sync_saved_sessions(cx);
        assert!(!d.sidebar.draft_pinned(id));
        assert_eq!(d.sessions[&id].saved_id(), Some("first"));
        let runtime::Preference::Pins(ids) = d.sidebar.saved_pins() else {
            unreachable!()
        };
        assert_eq!(ids, ["first".to_owned()].into());
        d.apply_directory(vec![], cx);
        d.sync_saved_sessions(cx);
        assert!(d.sidebar.pinned(id, &d.sessions[&id]));
        d.toggle_pin(&Target::Live(id), cx);
        assert!(matches!(d.sidebar.saved_pins(), runtime::Preference::Pins(ids) if ids.is_empty()));
    });
}

#[gpui::test]
fn draft_pins_follow_saved_frames_and_history_after_a_short_turn(cx: &mut TestAppContext) {
    Ui::new(cx).step(|d, _, cx| {
        let first = d.active.unwrap();
        let session = d.sessions.get_mut(&first).unwrap();
        session.frame.levels.session.id = Some("first".into());
        let mut saved = session.frame.clone();
        d.toggle_pin(&Target::Live(first), cx);
        saved.levels.session.persisted = true;
        d.apply_frame(first, saved, cx);
        assert!(!d.sidebar.draft_pinned(first));
        assert!(d.sidebar.pinned(first, &d.sessions[&first]));

        let second = fixture::add_session(d, cx);
        let session = d.sessions.get_mut(&second).unwrap();
        let root = session.root.clone();
        session.visible = Some(watch::channel(true).0);
        session.frame.levels.session.id = Some("fast".into());
        d.toggle_pin(&Target::Live(second), cx);
        d.set_active(Some(first), cx);
        // The directory may coalesce the first save and runtime removal.
        d.apply_directory(vec![], cx);
        d.sync_saved_sessions(cx);
        assert!(d.sidebar.draft_pinned(second));
        d.sidebar.remember(
            root,
            "fast".into(),
            runtime::SavedSession {
                modified: SystemTime::now(),
                title: "done".into(),
                custom_title: None,
            },
        );
        d.sync_saved_sessions(cx);
        assert!(!d.sidebar.draft_pinned(second));
        let runtime::Preference::Pins(ids) = d.sidebar.saved_pins() else {
            unreachable!()
        };
        assert_eq!(ids, ["first".to_owned(), "fast".to_owned()].into());
    });
}

#[gpui::test]
fn new_session_title_uses_the_first_free_workspace_suffix(cx: &mut TestAppContext) {
    Ui::new(cx).step(|d, _, cx| {
        let i = d.active.unwrap();
        let session = d.sessions.get_mut(&i).unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        session.rename = Some(tx);
        let mut frame = session.frame.clone();
        frame.levels.session.id = Some("current".into());
        frame.levels.session.persisted = true;
        session.composer.last = "Review".into();
        d.sidebar.update_history(
            [(
                session.root.clone(),
                ["Review", "Review(1)", "Review(3)"]
                    .into_iter()
                    .map(|title| {
                        (
                            title.to_string(),
                            runtime::SavedSession {
                                title: title.into(),
                                custom_title: None,
                                modified: std::time::SystemTime::UNIX_EPOCH,
                            },
                        )
                    })
                    .collect(),
            )]
            .into(),
        );
        d.apply_frame(i, frame, cx);
        assert_eq!(rx.try_recv().unwrap().title.as_deref(), Some("Review(2)"));
        d.save_title("current".into(), "Review".into(), cx);
        assert_eq!(rx.try_recv().unwrap().title.as_deref(), Some("Review(2)"));
    });
}

#[gpui::test]
fn manual_watches_notify_once_in_the_background_without_previewing_paths(cx: &mut TestAppContext) {
    use oven_app::{WatchEvent, WatchInfo};
    let mut ui = Ui::new(cx);
    let (send, _commands) = mpsc::unbounded_channel();
    let path = "private-project/report.txt";
    let id = ui.step(|d, w, cx| {
        w.activate_window();
        let id = d.active.unwrap();
        let session = d.sessions.get_mut(&id).unwrap();
        session.tx = send;
        session.frame.levels.session.id = Some("watch-session".into());
        session.frame.levels.session.persisted = true;
        let mut frame = session.frame.clone();
        frame.levels.watches = Arc::new(vec![WatchInfo {
            id: 4,
            ready: true,
            event: WatchEvent::Create,
            deadline_ms: 5000,
            path: Some(path.into()),
        }]);
        d.apply_frame(id, frame, cx);
        assert_eq!(
            d.sidebar.session_status(&Target::Live(id), &d.sessions),
            Some(Key::Watching)
        );
        fixture::add_session(d, cx);
        id
    });
    let message = format!("Watch #4 · created · {path}");
    ui.step(|d, _, cx| {
        let mut frame = d.sessions[&id].frame.clone();
        frame.notice = Some((message.clone(), Instant::now() - Duration::from_secs(90)));
        d.apply_frame(id, frame.clone(), cx);
    });
    assert!(cx.shown_system_notifications().is_empty());
    ui.step(|d, _, cx| {
        let mut frame = d.sessions[&id].frame.clone();
        frame.levels.watches = Arc::default();
        frame.levels.last_manual_watch = Some(4);
        d.apply_frame(id, frame.clone(), cx);
        d.apply_frame(id, frame, cx);
        assert_eq!(
            d.sidebar.session_status(&Target::Live(id), &d.sessions),
            Some(Key::Unread)
        );
    });
    let notifications = cx.shown_system_notifications();
    assert_eq!(notifications.len(), 1);
    assert_eq!(notifications[0].title, Locale::En.get(Key::WatchFinished));
    assert!(!notifications[0].body.contains(path));
    cx.simulate_system_notification_response(gpui::SystemNotificationResponse {
        tag: notifications[0].tag.clone(),
        action_id: None,
    });
    ui.step(|d, _, _| {
        assert_eq!(d.active, Some(id));
        assert!(d.sidebar.unread(&Target::Live(id), &d.sessions).is_none());
        let session = d.sessions.get_mut(&id).unwrap();
        assert_eq!(session.notice(), Some(message.as_str()));
        session.dismiss_notice();
        assert!(session.notice().is_none());
    });
}

#[gpui::test]
fn reply_notifications_follow_window_focus_and_open_the_finished_session(cx: &mut TestAppContext) {
    use oven_client::TurnEnd;
    let mut ui = Ui::new(cx);
    let (send, _commands) = mpsc::unbounded_channel();
    let id = ui.step(|d, w, cx| {
        w.activate_window();
        let id = d.active.unwrap();
        let session = d.sessions.get_mut(&id).unwrap();
        session.tx = send;
        session.frame.levels.session.id = Some("test-session".into());
        session.frame.levels.session.persisted = true;
        let mut frame = session.frame.clone();
        frame.end = Some(TurnEnd::Completed(TurnId::next()));
        d.apply_frame(id, frame, cx);
        id
    });
    assert!(cx.shown_system_notifications().is_empty());
    ui.cx.deactivate_window();
    ui.step(|d, _, cx| {
        let mut frame = d.sessions[&id].frame.clone();
        frame.end = Some(TurnEnd::Cancelled(TurnId::next()));
        d.apply_frame(id, frame.clone(), cx);
        assert_eq!(d.sidebar.unread(&Target::Live(id), &d.sessions), None);
        frame.end = Some(TurnEnd::Completed(TurnId::next()));
        d.apply_frame(id, frame.clone(), cx);
        d.apply_frame(id, frame, cx);
        assert_eq!(
            d.sidebar.unread(&Target::Live(id), &d.sessions),
            Some(Key::Unread)
        );
        fixture::add_session(d, cx);
    });
    let notifications = cx.shown_system_notifications();
    assert_eq!(notifications.len(), 1);
    assert_eq!(notifications[0].title, Locale::En.get(Key::ReplyFinished));
    ui.step(|d, _, cx| d.show_schedules(cx));
    cx.simulate_system_notification_response(gpui::SystemNotificationResponse {
        tag: notifications[0].tag.clone(),
        action_id: None,
    });
    ui.step(|d, _, _| {
        assert_eq!(d.active, Some(id));
        assert!(d.schedules.is_none(), "task list still covers the reply");
        assert_eq!(d.sidebar.unread(&Target::Live(id), &d.sessions), None);
    });
    assert!(cx.delivered_system_notifications().is_empty());
}

#[gpui::test]
fn missed_scheduled_runs_restore_only_saved_background_badges(cx: &mut TestAppContext) {
    Ui::new(cx).step(|d, _, _| {
        let root = std::path::PathBuf::from("tasks");
        let rows = ["done", "error", "active"]
            .into_iter()
            .map(|id| {
                (
                    id.to_owned(),
                    runtime::SavedSession {
                        title: id.to_owned(),
                        custom_title: None,
                        modified: SystemTime::UNIX_EPOCH,
                    },
                )
            })
            .collect();
        d.sidebar
            .finish_startup_history(Ok([(root.clone(), rows)].into()))
            .unwrap();
        d.sidebar.restore_scheduled_results(
            vec![
                ("done".into(), false),
                ("error".into(), true),
                ("active".into(), false),
                ("missing".into(), true),
            ],
            Some("active"),
        );
        let badge = |id: &str| {
            d.sidebar
                .unread(&Target::Saved(root.clone(), id.into()), &d.sessions)
        };
        assert_eq!(badge("done"), Some(Key::Unread));
        assert_eq!(badge("error"), Some(Key::Failed));
        assert_eq!(badge("active"), None);
        assert_eq!(badge("missing"), None);
    });
    assert!(cx.shown_system_notifications().is_empty());
}

#[gpui::test]
fn skills_keeps_a_background_reply_unread_until_returning_to_chat(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let id = ui.step(|d, w, cx| {
        w.activate_window();
        let id = d.active.unwrap();
        let session = d.sessions.get_mut(&id).unwrap();
        session.frame.levels.session.id = Some("behind-skills".into());
        session.frame.levels.session.persisted = true;
        let mut frame = session.frame.clone();
        d.show_skills(cx);
        frame.end = Some(oven_client::TurnEnd::Completed(TurnId::next()));
        d.apply_frame(id, frame, cx);
        id
    });
    ui.step(|d, _, _| {
        assert!(d.skills.is_some());
        assert_eq!(
            d.sidebar.unread(&Target::Live(id), &d.sessions),
            Some(Key::Unread)
        );
    });
    assert_eq!(cx.delivered_system_notifications().len(), 1);
    ui.cx.simulate_keystrokes("escape");
    ui.step(|d, _, _| {
        assert!(d.skills.is_none());
        assert_eq!(d.sidebar.unread(&Target::Live(id), &d.sessions), None);
    });
}

#[gpui::test]
fn usage_keeps_covered_reply_unread_until_notification_opens_it(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let id = ui.step(|d, w, cx| {
        w.activate_window();
        let id = d.active.unwrap();
        let session = d.sessions.get_mut(&id).unwrap();
        session.frame.levels.session.id = Some("behind-usage".into());
        session.frame.levels.session.persisted = true;
        let mut frame = session.frame.clone();
        d.show_usage(cx);
        frame.end = Some(oven_client::TurnEnd::Completed(TurnId::next()));
        d.apply_frame(id, frame, cx);
        id
    });
    assert_eq!(cx.delivered_system_notifications().len(), 1);
    cx.simulate_system_notification_response(gpui::SystemNotificationResponse {
        tag: "behind-usage".into(),
        action_id: None,
    });
    ui.step(|d, _, _| {
        assert_eq!(d.active, Some(id));
        assert!(d.usage.is_none());
        assert_eq!(d.sidebar.unread(&Target::Live(id), &d.sessions), None);
    });
    assert!(cx.delivered_system_notifications().is_empty());
}

#[gpui::test]
fn notification_preserves_rename_draft_and_focus(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let id = ui.step(|d, w, cx| {
        w.activate_window();
        let id = d.active.unwrap();
        let session = d.sessions.get_mut(&id).unwrap();
        session.frame.levels.session.id = Some("reply".into());
        session.frame.levels.session.persisted = true;
        let mut frame = session.frame.clone();
        fixture::add_session(d, cx);
        d.open_editor("other".into(), "Draft title".into(), w, cx);
        frame.end = Some(oven_client::TurnEnd::Completed(TurnId::next()));
        d.apply_frame(id, frame, cx);
        id
    });
    cx.simulate_system_notification_response(gpui::SystemNotificationResponse {
        tag: "reply".into(),
        action_id: None,
    });
    ui.step(|d, w, cx| {
        assert_eq!(d.active, Some(id));
        let editor = d.editor.as_ref().unwrap();
        assert_eq!(editor.id, "other");
        assert_eq!(editor.field.read(cx).text, "Draft title");
        assert!(editor.field.read(cx).focus.is_focused(w));
        assert_eq!(
            d.sidebar.unread(&Target::Live(id), &d.sessions),
            Some(Key::Unread)
        );
    });
    ui.cx.simulate_keystrokes("escape");
    assert!(cx.delivered_system_notifications().is_empty());
}

#[gpui::test]
fn schedule_editor_keeps_covered_reply_unread_and_preserves_draft(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let id = ui.step(|d, w, cx| {
        w.activate_window();
        let id = d.active.unwrap();
        let session = d.sessions.get_mut(&id).unwrap();
        session.frame.levels.session.id = Some("covered".into());
        session.frame.levels.session.persisted = true;
        let mut frame = session.frame.clone();
        d.show_schedules(cx);
        d.edit_schedule(None, cx);
        let form = d.schedules.as_ref().unwrap().form.as_ref().unwrap();
        form.prompt.update(cx, |f, cx| f.set("Draft".into(), cx));
        frame.end = Some(oven_client::TurnEnd::Completed(TurnId::next()));
        d.apply_frame(id, frame, cx);
        id
    });
    ui.step(|d, _, _| {
        assert_eq!(
            d.sidebar.unread(&Target::Live(id), &d.sessions),
            Some(Key::Unread)
        );
    });
    let notifications = cx.shown_system_notifications();
    assert_eq!(notifications.len(), 1);
    cx.simulate_system_notification_response(gpui::SystemNotificationResponse {
        tag: notifications[0].tag.clone(),
        action_id: None,
    });
    ui.step(|d, _, cx| {
        let form = d.schedules.as_ref().unwrap().form.as_ref().unwrap();
        assert_eq!(form.prompt.read(cx).text, "Draft");
        assert_eq!(
            d.sidebar.unread(&Target::Live(id), &d.sessions),
            Some(Key::Unread)
        );
    });
}

#[gpui::test]
fn waiting_notification_and_collapsed_workspace_track_background_session(cx: &mut TestAppContext) {
    use oven_client::{Summary, TurnEnd};
    let mut ui = Ui::new(cx);
    let root = std::path::PathBuf::from("parallel");
    let mut entry = Summary {
        id: "session-9".into(),
        root: root.clone(),
        title: None,
        active: true,
        waiting: false,
        persisted: true,
        end: None,
        message_count: 1,
    };
    ui.step(|d, _, cx| {
        let history = (0..10)
            .map(|i| {
                let title = format!("session-{i}");
                (
                    title.clone(),
                    runtime::SavedSession {
                        title,
                        custom_title: None,
                        modified: SystemTime::UNIX_EPOCH,
                    },
                )
            })
            .collect();
        d.sidebar
            .finish_startup_history(Ok([(root.clone(), history)].into()))
            .unwrap();
        d.apply_directory(vec![entry.clone()], cx);
        assert_eq!(
            d.sidebar.workspace_status(&root, &d.sessions),
            Some(Key::Running)
        );
        entry.waiting = true;
        d.apply_directory(vec![entry.clone()], cx);
        d.apply_directory(vec![entry.clone()], cx);
        assert_eq!(
            d.sidebar.workspace_status(&root, &d.sessions),
            Some(Key::Waiting)
        );
    });
    let shown = cx.shown_system_notifications();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].title, Locale::En.get(Key::Waiting));
    ui.step(|d, _, cx| {
        entry.waiting = false;
        d.apply_directory(vec![entry.clone()], cx);
    });
    assert!(cx.delivered_system_notifications().is_empty());
    ui.step(|d, _, cx| {
        entry.active = false;
        entry.end = Some(TurnEnd::Completed(TurnId::next()));
        d.apply_directory(vec![entry.clone()], cx);
        assert_eq!(
            d.sidebar.workspace_status(&root, &d.sessions),
            Some(Key::Unread)
        );
        d.sidebar.activate(&root);
        let group = d
            .sidebar
            .groups(&d.sessions, d.lang, cx)
            .iter()
            .find(|g| g.root == root)
            .unwrap();
        assert_eq!(
            group
                .sessions
                .iter()
                .filter(|s| s.target == Target::Saved(root.clone(), entry.id.clone()))
                .count(),
            1
        );
    });
}

#[gpui::test]
fn late_directory_outcome_does_not_notify_after_viewing_reply(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, w, cx| {
        w.activate_window();
        let id = d.active.unwrap();
        let session = d.sessions.get_mut(&id).unwrap();
        session.frame.levels.session.id = Some("seen".into());
        session.frame.levels.session.persisted = true;
        let mut frame = session.frame.clone();
        let mut entry = oven_client::Summary {
            id: "seen".into(),
            root: session.root.clone(),
            title: None,
            active: true,
            waiting: false,
            persisted: true,
            end: None,
            message_count: 1,
        };
        d.apply_directory(vec![entry.clone()], cx);
        frame.end = Some(oven_client::TurnEnd::Completed(TurnId::next()));
        entry.end = frame.end;
        d.apply_frame(id, frame, cx);
        fixture::add_session(d, cx);
        entry.active = false;
        d.apply_directory(vec![entry], cx);
        assert_eq!(d.sidebar.unread(&Target::Live(id), &d.sessions), None);
    });
    assert!(cx.shown_system_notifications().is_empty());
}

#[gpui::test]
fn background_commands_do_not_repeat_the_previous_turn_notification(cx: &mut TestAppContext) {
    use oven_client::{Summary, TurnEnd};
    let mut ui = Ui::new(cx);
    ui.step(|d, _, cx| {
        let mut entry = Summary {
            id: "background".into(),
            root: "fixture".into(),
            title: None,
            active: false,
            waiting: false,
            persisted: true,
            end: Some(TurnEnd::Failed(TurnId::next())),
            message_count: 2,
        };
        let target = Target::Saved(entry.root.clone(), entry.id.clone());
        for active in [false, true, false] {
            entry.active = active;
            d.apply_directory(vec![entry.clone()], cx);
        }
        assert_eq!(d.sidebar.unread(&target, &d.sessions), None);
        entry.active = true;
        entry.end = Some(TurnEnd::Completed(TurnId::next()));
        d.apply_directory(vec![entry.clone()], cx);
        entry.active = false;
        d.apply_directory(vec![entry], cx);
        assert_eq!(d.sidebar.unread(&target, &d.sessions), Some(Key::Unread));
    });
    let notifications = cx.shown_system_notifications();
    assert_eq!(notifications.len(), 1);
    assert_eq!(notifications[0].title, Locale::En.get(Key::ReplyFinished));
}

#[gpui::test]
fn hidden_session_failure_and_unexpected_removal_stay_unread(cx: &mut TestAppContext) {
    use oven_client::{Summary, TurnEnd};
    let mut ui = Ui::new(cx);
    ui.step(|d, _, cx| {
        let mut entry = Summary {
            id: "background".into(),
            root: "fixture".into(),
            title: None,
            active: false,
            waiting: false,
            persisted: true,
            end: None,
            message_count: 0,
        };
        let target = Target::Saved(entry.root.clone(), entry.id.clone());
        d.apply_directory(vec![entry.clone()], cx);
        entry.end = Some(TurnEnd::Failed(TurnId::next()));
        d.apply_directory(vec![entry.clone()], cx);
        d.apply_directory(vec![entry.clone()], cx);
        assert_eq!(d.sidebar.unread(&target, &d.sessions), Some(Key::Failed));
        entry.active = true;
        d.apply_directory(vec![entry], cx);
        assert_eq!(d.sidebar.unread(&target, &d.sessions), None);
        d.apply_directory(vec![], cx);
        assert_eq!(d.sidebar.unread(&target, &d.sessions), Some(Key::Failed));
    });
    let notifications = cx.shown_system_notifications();
    assert_eq!(notifications.len(), 2);
    assert!(
        notifications
            .iter()
            .all(|n| n.title == Locale::En.get(Key::ReplyInterrupted))
    );
}

#[gpui::test]
fn page_replacement_anchors_markdown_and_preserves_live_prompt(cx: &mut TestAppContext) {
    use crate::model::Projection;
    use oven_app::HistoryEntry;
    use oven_llm::Message;
    let mut ui = Ui::new(cx);
    let mut state = fixture::state();
    state.history = (0..40)
        .map(|i| HistoryEntry {
            message: Arc::new(if i % 2 == 0 {
                Message::user_text(format!("user {i}"))
            } else {
                Message::assistant_text("preview")
            }),
            timestamp: i,
            model: None,
            thinking_ms: None,
        })
        .collect();
    state.deferred_history = Arc::from([1]);
    let mut projection = Projection::new(state.clone(), None);
    state.levels.phase = AppPhase::Running {
        turn_id: TurnId::next(),
    };
    projection.event(&oven_app::AppEventKind::InputStarted(
        oven_app::QueuedInput::new(oven_app::Input::Chat("pending".into())),
    ));
    projection.reconcile(&state);
    let original = projection.snapshot();
    ui.session(|session, _, cx| {
        session.update(original.clone(), cx);
        session.list.scroll_to(gpui::ListOffset {
            item_ix: 10,
            offset_in_item: px(5.),
        });
    });
    let body = "这是完整的回答，分成许多段。\n\n".repeat(120);
    Arc::make_mut(&mut state.history)[1].message = Arc::new(Message::assistant_text(&body));
    state.deferred_history = Arc::default();
    projection.reconcile(&state);
    let next = projection.snapshot();
    assert!(next.history.same_generation(&original.history));
    assert!(Arc::ptr_eq(
        &next.history.blocks[10],
        &original.history.blocks[10]
    ));
    assert_eq!(next.history.blocks[1].body, body);
    assert_eq!(next.history.blocks.len(), 41);
    assert_eq!(next.history.blocks[40].body, "pending");
    ui.session(|session, _, cx| {
        session.update(next, cx);
        let item = session.activity.turns[5].item;
        assert!(item > 10);
        assert_eq!(session.list.logical_scroll_top().item_ix, item);
        assert_eq!(session.frame.history.blocks[10].message_index, Some(10));
    });
    state.history = Arc::from([]);
    state.levels.phase = AppPhase::Idle;
    projection.reconcile(&state);
    assert!(
        !projection
            .snapshot()
            .history
            .same_generation(&original.history)
    );
}

#[cfg(debug_assertions)]
fn tree_node(parent: oven_app::AgentId) -> oven_app::NodeInfo {
    oven_app::NodeInfo {
        id: oven_app::AgentId(42),
        dialog: Default::default(),
        name: "explore#1".into(),
        role: "explore".into(),
        label: "long label ".repeat(16),
        background: true,
        parent,
        status: oven_app::NodeStatus::Completed,
        usage: Default::default(),
        tool_calls: 1,
        steps: 2,
        started_at: 0,
        finished_at: Some(1),
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn subagent_workbench_routes_follow_ups_and_preserves_the_driver_draft(cx: &mut TestAppContext) {
    use oven_app::AgentId;
    let mut ui = Ui::new(cx);
    let (sender, mut commands) = mpsc::unbounded_channel();
    let id = AgentId(42);
    ui.step(|d, _, cx| {
        cx.set_reduce_motion(true);
        let c = d.active_session_mut().unwrap();
        c.tx = sender;
        c.frame.levels.session.id = Some("parent".into());
        c.frame.levels.session.persisted = true;
        c.composer
            .draft
            .update(cx, |f, cx| f.set("driver draft".into(), cx));
        c.frame.levels.subagents = Arc::new(vec![tree_node(c.frame.levels.agent_id)]);
        let root = c.root.clone();
        d.sidebar.activate(&root);
    });
    let click = |ui: &mut Ui, selector| {
        ui.step(|_, _, _| {});
        let bounds = ui
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"));
        ui.cx.simulate_click(bounds.center(), Default::default());
    };
    assert!(ui.cx.debug_bounds("toggle-subagents-0").is_none());
    click(&mut ui, "open-subagents");
    click(&mut ui, "toggle-completed-subagents");
    ui.step(|_, _, _| {});
    assert!(ui.cx.debug_bounds("subagent-row-42").is_none());
    click(&mut ui, "toggle-completed-subagents");
    click(&mut ui, "subagent-row-42");
    ui.session(|c, w, cx| {
        assert_eq!(c.dock.active, Some(crate::desktop::Tool::Subagents));
        assert_eq!(c.selected_child().map(|node| node.id), Some(id));
        assert_eq!(c.composer_field().read(cx).text, "driver draft");
        let field = &c.dock.agents.views[&id].draft;
        assert!(field.read(cx).focus.is_focused(w));
        field.update(cx, |f, cx| f.set("one more".into(), cx));
    });
    use crate::runtime::preferences::{Appearance, General};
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
            let messages = ui.cx.debug_bounds("child-conversation").unwrap();
            let send = ui.cx.debug_bounds("child-send").unwrap();
            assert!(
                messages.size.height > px(0.)
                    && messages.bottom() <= send.top()
                    && send.bottom() <= size.height
            );
        }
    }
    ui.cx.simulate_keystrokes("enter");
    assert_eq!(
        commands.try_recv().unwrap(),
        Command::FollowUpSubagent {
            id,
            prompt: "one more".into(),
            interrupt: false
        }
    );
    ui.cx.simulate_keystrokes("escape");
    ui.session(|c, _, cx| {
        assert!(!c.dock.open);
        assert_eq!(c.composer_field().read(cx).text, "driver draft");
    });
    assert!(commands.try_recv().is_err());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn subagent_panel_shares_the_minimum_window_and_restores_the_sidebar(cx: &mut TestAppContext) {
    use oven_app::{AgentId, Input, NodeStatus};
    let mut ui = Ui::new(cx);
    let (tx, mut rx) = mpsc::unbounded_channel();
    ui.cx.simulate_resize(crate::minimum_size());
    ui.step(|d, _, cx| {
        cx.set_reduce_motion(true);
        assert!(d.sidebar.open);
        let c = d.active_session_mut().unwrap();
        c.frame.levels.provider.has_api_key = true;
        c.tx = tx;
        c.composer
            .draft
            .update(cx, |f, cx| f.set("main".into(), cx));
        let done = tree_node(c.frame.levels.agent_id);
        let mut failed = done.clone();
        failed.id = AgentId(43);
        failed.status = NodeStatus::Failed {
            error: "failed".to_owned(),
        };
        let mut running = done.clone();
        running.id = AgentId(44);
        running.status = NodeStatus::Running {
            turn_id: TurnId::next(),
        };
        c.frame.levels.subagents = Arc::new(vec![done, failed, running]);
    });
    ui.cx.simulate_keystrokes("secondary-shift-b a");
    ui.session(|c, _, _| assert_eq!(c.dock.agents.selected, Some(AgentId(44))));
    let get = |ui: &mut Ui, selector| {
        ui.cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"))
    };
    let dock = get(&mut ui, "workbench");
    assert_eq!(dock.left(), px(480.));
    assert!(get(&mut ui, "open-subagents").right() <= dock.left());
    let send = get(&mut ui, "send");
    assert!(send.right() <= dock.left());
    assert!(get(&mut ui, "subagent-row-44").top() < get(&mut ui, "subagent-row-43").top());
    assert!(get(&mut ui, "subagent-row-43").top() < get(&mut ui, "subagent-row-42").top());
    assert!(ui.cx.debug_bounds("sidebar").is_none());
    ui.cx.simulate_keystrokes("tab t shift-enter s");
    ui.step(|d, w, cx| {
        assert!(d.sidebar.open);
        assert!(!d.dock_overlay(w));
        let agents = &d.active_session().unwrap().dock.agents;
        assert_eq!(agents.selected, Some(AgentId(43)));
        assert_eq!(agents.current().unwrap().draft.read(cx).text, "t\ns");
    });
    ui.cx.simulate_click(send.center(), Default::default());
    assert_eq!(
        rx.try_recv().unwrap(),
        Command::Submit {
            input: Input::Chat("main".into())
        }
    );
    let side = get(&mut ui, "toggle-sidebar");
    ui.cx.simulate_click(side.center(), Default::default());
    ui.step(|d, _, _| {
        assert!(d.sidebar.open);
        assert!(!d.active_session().unwrap().dock.open);
    });
    assert!(ui.cx.debug_bounds("sidebar").is_some());
    assert!(rx.try_recv().is_err());
}

#[cfg(debug_assertions)]
#[gpui::test]
fn attention_shows_waiting_and_failed_sessions_across_collapsed_projects(cx: &mut TestAppContext) {
    use oven_client::Summary;
    let mut ui = Ui::new(cx);
    let root = std::path::PathBuf::from("parallel");
    let other = std::path::PathBuf::from("second");
    let summary = |root: &std::path::Path, id: &str, waiting| Summary {
        id: id.into(),
        root: root.into(),
        title: Some(id.into()),
        active: true,
        waiting,
        persisted: true,
        end: None,
        message_count: 1,
    };
    ui.step(|d, _, cx| {
        let history = (0..14)
            .map(|i| {
                let title = format!("session-{i}");
                (
                    title.clone(),
                    runtime::SavedSession {
                        title,
                        custom_title: None,
                        modified: SystemTime::UNIX_EPOCH,
                    },
                )
            })
            .collect();
        d.sidebar
            .finish_startup_history(Ok([(root.clone(), history)].into()))
            .unwrap();
        d.apply_directory(
            vec![
                summary(&root, "session-9", true),
                summary(&root, "session-7", false),
                summary(&other, "review", true),
            ],
            cx,
        );
        d.sidebar.restore_scheduled_results(
            vec![("session-12".into(), true), ("session-13".into(), false)],
            None,
        );
        let tasks = d.sidebar.attention(&d.sessions, d.lang);
        assert_eq!(tasks.len(), 2);
        let rows = &tasks.iter().find(|g| g.root == root).unwrap().sessions;
        assert_eq!(
            rows.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(),
            ["session-9", "session-12"]
        );
        assert_eq!(tasks.iter().map(|g| g.sessions.len()).sum::<usize>(), 3);
    });
    assert!(ui.cx.debug_bounds("status-waiting").is_some());
    let button = ui.cx.debug_bounds("attention-nav").unwrap();
    let skills = ui.cx.debug_bounds("skills-nav").unwrap();
    assert!(button.bottom() <= skills.top());
    assert!(skills.bottom() <= ui.cx.debug_bounds("workspaces-title").unwrap().top());
    ui.cx.simulate_click(button.center(), Default::default());
    ui.step(|d, w, cx| {
        assert_eq!(d.sidebar.scope, Key::Attention);
        assert!(d.sidebar.search.read(cx).focus.is_focused(w));
        assert!(d.search_actions(cx).is_empty());
    });
    assert!(ui.cx.debug_bounds("status-failed").is_some());
    ui.cx.simulate_keystrokes("p a r a");
    ui.step(|d, _, cx| {
        let groups = d.sidebar.results(&d.sessions, d.lang, cx);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].sessions.len(), 2);
        assert_eq!(groups[0].root, root);
    });
    ui.cx.simulate_keystrokes("secondary-a 1 2");
    ui.step(|d, _, cx| {
        let groups = d.sidebar.results(&d.sessions, d.lang, cx);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].sessions.len(), 1);
        assert_eq!(groups[0].sessions[0].title.as_str(), "session-12");
    });
    ui.cx.simulate_keystrokes("escape secondary-f");
    ui.step(|d, _, cx| {
        assert_eq!(d.sidebar.scope, Key::NoteAll);
        assert!(d.sidebar.search.read(cx).text.is_empty());
        assert!(!d.search_actions(cx).is_empty());
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
fn attention_updates_without_selecting_a_replacement_or_sending_an_answer(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (first, second) = ui.step(|d, _, cx| {
        let ask = |d: &mut Desktop, name: &str, cx: &mut Context<Desktop>| {
            let c = d.active_session_mut().unwrap();
            c.tx = tx.clone();
            c.frame.levels.session.id = Some(name.into());
            c.frame.levels.session.persisted = true;
            c.frame.levels.session.title = Some(format!("review {name}"));
            super::questions::ask_question(d, cx);
        };
        let first = d.active.unwrap();
        ask(d, "one", cx);
        let second = fixture::add_session(d, cx);
        ask(d, "two", cx);
        let c = &d.sessions[&first];
        d.apply_directory(
            vec![oven_client::Summary {
                root: c.root.clone(),
                id: c.saved_id().unwrap().into(),
                title: None,
                active: true,
                waiting: true,
                persisted: true,
                end: None,
                message_count: 1,
            }],
            cx,
        );
        assert_eq!(
            d.sidebar.attention(&d.sessions, d.lang)[0].sessions.len(),
            2
        );
        (first, second)
    });
    ui.cx.simulate_keystrokes("secondary-f");
    let scope = ui.cx.debug_bounds("search-scope-3").unwrap();
    ui.cx.simulate_click(scope.center(), Default::default());
    ui.cx.simulate_keystrokes("r e v down");
    let remaining = ui.step(|d, _, cx| {
        let Some(crate::desktop::sidebar::SearchTarget::Session(Target::Live(selected))) =
            d.sidebar.search_target
        else {
            panic!("expected selection")
        };
        let mut frame = d.sessions[&selected].frame.clone();
        frame.pending = None;
        frame.levels.phase = AppPhase::Running {
            turn_id: TurnId::next(),
        };
        d.apply_frame(selected, frame, cx);
        assert_eq!(
            d.sidebar.results(&d.sessions, d.lang, cx)[0].sessions.len(),
            1
        );
        if selected == first { second } else { first }
    });
    ui.cx.simulate_keystrokes("enter");
    ui.step(|d, _, _| assert!(d.sidebar.filtering));
    ui.cx.simulate_keystrokes("down enter");
    ui.step(|d, w, cx| {
        assert_eq!(d.active, Some(remaining));
        assert!(!d.sidebar.filtering);
        assert!(
            d.sessions[&remaining]
                .prompt
                .answer
                .read(cx)
                .focus
                .is_focused(w)
        );
    });
    assert!(rx.try_recv().is_err());
    ui.cx.simulate_keystrokes("down enter");
    assert!(matches!(rx.try_recv(), Ok(Command::Respond { .. })));
    ui.step(|d, _, _| {
        assert!(d.sidebar.attention(&d.sessions, d.lang).is_empty());
        // The directory still reports the first session as waiting.
        assert_eq!(
            d.sidebar
                .workspace_status(&d.sessions[&remaining].root, &d.sessions),
            Some(Key::Running)
        );
    });
    assert!(ui.cx.debug_bounds("attention-nav").is_none());
}
