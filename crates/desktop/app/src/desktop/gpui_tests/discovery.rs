use super::{Key, Panel, TestAppContext, Ui, VisualTestContext, desktop, fixture, key, runtime};
use crate::desktop::{onboarding::Step, sessions::Target, sidebar::SearchTarget};
use gpui::{EntityInputHandler, ExternalPaths, FileDropEvent};
use runtime::preferences::Onboarding;
use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

#[gpui::test]
fn welcome_recent_folders_have_distinct_paths_and_keyboard_targets(cx: &mut TestAppContext) {
    cx.dispatcher.allow_parking();
    let (view, mut window) = desktop(cx);
    window.simulate_accessibility_activation();
    let dir = tempfile::tempdir().unwrap();
    let roots =
        ["alpha", "beta", "gamma", "delta"].map(|name| dir.path().join(name).join("studio"));
    for root in &roots {
        std::fs::create_dir_all(root).unwrap();
    }
    view.update(&mut window, |s, cx| {
        s.sidebar.merge_recent(roots.to_vec());
        cx.notify();
    });
    let tree = fixture::a11y_tree(&mut window);
    let labels = fixture::a11y_labels(&tree);
    for root in &roots[..3] {
        assert!(labels.contains(&oven_host::display_path(root).as_str()));
    }
    assert!(window.debug_bounds("recent-workspace-3").is_none());
    window.simulate_keystrokes("shift-tab");
    view.read_with(&window, |s, _| {
        assert_eq!(s.sidebar.recent_cursor.as_ref(), Some(&roots[2]));
    });
    window.simulate_keystrokes("down enter");
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|_| None);
    window.run_until_parked();
    window.simulate_keystrokes("down tab");
    view.read_with(&window, |s, _| {
        assert_eq!(s.sidebar.recent_cursor.as_ref(), Some(&roots[1]))
    });
    window.simulate_keystrokes("enter");
    view.read_with(&window, |s, _| {
        assert!(s.active.is_none());
        assert!(s.navigation.loading() || s.project_review.is_some());
    });
}

#[gpui::test]
fn welcome_drop_after_skip_requires_one_folder_and_respects_overlays(cx: &mut TestAppContext) {
    cx.dispatcher.allow_parking();
    let (view, mut window) = desktop(cx);
    view.update(&mut window, |s, cx| {
        s.start_onboarding(Onboarding::Welcome, cx);
        s.skip_guide(cx);
    });
    window.update(|w, cx| w.simulate_next_frame(cx));
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().to_path_buf();
    let file = folder.join("readme.txt");
    std::fs::write(&file, "test").unwrap();
    let position = window.debug_bounds("workspace-chooser").unwrap().center();
    let drop_paths = |window: &mut VisualTestContext, paths: Vec<PathBuf>| {
        window.simulate_event(FileDropEvent::Entered {
            position,
            paths: ExternalPaths(paths.into()),
        });
        window.simulate_event(FileDropEvent::Pending { position });
        window.simulate_event(FileDropEvent::Submit { position });
        window.simulate_event(FileDropEvent::Ended);
        window.run_until_parked();
    };
    window.simulate_keystrokes("secondary-f");
    drop_paths(&mut window, vec![folder.clone()]);
    view.read_with(&window, |s, _| {
        assert!(s.sidebar.filtering && s.error.is_none() && !s.navigation.loading());
    });
    window.simulate_keystrokes("escape");
    window.update(|w, cx| w.simulate_next_frame(cx));
    view.read_with(&window, |s, _| assert!(!s.sidebar.filtering));
    for paths in [vec![file.clone()], vec![file, folder.clone()]] {
        drop_paths(&mut window, paths);
        view.read_with(&window, |s, _| {
            assert!(
                s.error
                    .as_ref()
                    .is_some_and(|e| e.message == Key::DropFolder.into())
            );
            assert!(!s.navigation.loading() && s.active.is_none());
        });
    }
    drop_paths(&mut window, vec![folder]);
    view.read_with(&window, |s, _| {
        assert!(s.error.is_none() && s.active.is_none());
        assert!(s.navigation.loading() || s.project_review.is_some());
    });
}

fn session_search(cx: &mut TestAppContext) -> Ui {
    let mut ui = Ui::new(cx);
    ui.step(|d, _, cx| {
        let session = d.active_session().unwrap();
        session.set_draft("keep this draft", cx);
        let root = session.root.clone();
        for (i, title) in ["Check JSON 编码", "Add JSON 导出", "Other"]
            .into_iter()
            .enumerate()
        {
            d.sidebar.remember(
                root.clone(),
                i.to_string(),
                fixture::saved(
                    title,
                    SystemTime::UNIX_EPOCH + Duration::from_secs(i as u64),
                ),
            );
        }
    });
    ui.press_and_settle("secondary-f");
    ui
}

#[gpui::test]
fn search_combines_words_across_workspace_and_title_and_preserves_draft(cx: &mut TestAppContext) {
    let mut ui = session_search(cx);
    ui.cx.simulate_input("  编码   FIXture json");
    ui.step(|d, _, cx| {
        let groups = d.sidebar.results(&d.sessions, d.lang, cx);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].sessions.len(), 1);
        let target = Target::Saved("fixture".into(), "0".into());
        assert!(d.sidebar.search_target == Some(SearchTarget::Session(target)));
    });
    ui.press_and_settle("tab enter");
    assert!(ui.visible("search-empty"));
    ui.step(|d, w, cx| {
        assert!(d.sidebar.filtering && d.sidebar.scope == Key::MenuSession);
        assert!(d.sidebar.search.read(cx).focus.is_focused(w));
        assert!(d.sidebar.search_target.is_none());
    });
    ui.press_and_settle("shift-tab shift-tab");
    ui.step(|d, _, _| assert_eq!(d.sidebar.scope, Key::Attention));
    ui.press_and_settle("tab");
    ui.step(|d, _, cx| {
        assert_eq!(d.sidebar.scope, Key::NoteAll);
        assert_eq!(d.sidebar.search.read(cx).text, "  编码   FIXture json");
    });
    ui.click("search-clear");
    ui.step(|d, w, cx| {
        let query = d.sidebar.search.read(cx);
        assert!(query.focus.is_focused(w) && query.text.is_empty());
        assert!(d.sidebar.search_target.is_none());
    });
    ui.press_and_settle("enter");
    assert!(ui.visible("search-dialog"));
    ui.press_and_settle("escape");
    ui.session(|s, w, cx| {
        assert!(s.draft(cx).focus.is_focused(w));
        assert_eq!(s.draft(cx).text, "keep this draft");
    });
}

#[gpui::test]
fn search_holds_selection_through_caret_motion_and_background_changes(cx: &mut TestAppContext) {
    let mut ui = session_search(cx);
    ui.cx.simulate_input("json");
    let target = |id: &str| {
        Some(SearchTarget::Session(Target::Saved(
            "fixture".into(),
            id.into(),
        )))
    };
    ui.step(|d, _, _| {
        assert!(d.sidebar.search_target == target("1"));
        d.sidebar.remember(
            "fixture".into(),
            "new".into(),
            fixture::saved("Newest JSON", SystemTime::now()),
        );
    });
    ui.press_and_settle("left");
    ui.step(|d, _, _| {
        assert!(d.sidebar.search_target == target("1"));
        d.sidebar.forget(Path::new("fixture"), "1");
    });
    ui.press_and_settle("enter");
    ui.step(|d, _, _| {
        assert!(d.sidebar.filtering && !d.navigation.loading());
        assert!(d.sidebar.search_target == target("1"));
    });
    ui.press_and_settle("down secondary-a");
    ui.step(|d, _, _| assert!(d.sidebar.search_target == target("new")));
    ui.cx.simulate_input("编码");
    ui.step(|d, _, _| assert!(d.sidebar.search_target == target("0")));
}

#[gpui::test]
fn search_waits_for_ime_commit_before_highlighting_an_action(cx: &mut TestAppContext) {
    let mut ui = session_search(cx);
    ui.step(|d, w, cx| {
        d.sidebar.search.update(cx, |field, cx| {
            field.replace_and_mark_text_in_range(None, "open", None, w, cx);
        })
    });
    ui.step(|d, w, cx| {
        for stroke in ["tab", "enter"] {
            d.key(&key(stroke), w, cx);
        }
        assert!(d.sidebar.filtering && d.sidebar.scope == Key::NoteAll);
        assert!(d.sidebar.search_target.is_none());
        d.sidebar
            .search
            .update(cx, |field, cx| field.unmark_text(w, cx));
    });
    ui.step(|d, _, _| assert!(d.sidebar.search_target == Some(SearchTarget::Action(Key::Open))));
    ui.press_and_settle("enter");
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|_| None);
    ui.cx.run_until_parked();
    ui.session(|s, _, cx| assert_eq!(s.draft(cx).text, "keep this draft"));
}

#[gpui::test]
fn provider_search_can_recover_from_no_matches_without_discarding_a_draft(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    ui.step(|d, _, cx| {
        d.observe_composer(d.active.unwrap(), cx);
    });
    ui.cx.simulate_input("first message");
    ui.click("send");
    ui.click("plan-connections");
    ui.cx.simulate_input("no-such-plan");
    ui.press_and_settle("enter");
    ui.session(|s, _, _| assert_eq!(s.panel(), Panel::Providers));
    ui.click("clear-provider-filters");
    ui.session(|s, w, cx| {
        assert!(s.provider_picker.query.read(cx).focus.is_focused(w));
        assert!(!s.provider_picker.filtered(cx));
    });
    ui.cx.simulate_input("智谱");
    ui.click("metered-connections");
    ui.press_and_settle("enter");
    ui.session(|s, _, cx| assert_eq!(s.setup.provider.read(cx).text, "zhipu"));
    ui.press_and_settle("escape escape");
    ui.session(|s, w, cx| {
        assert!(s.draft(cx).focus.is_focused(w));
        assert_eq!(s.draft(cx).text, "first message");
    });
}

#[gpui::test]
fn guide_does_not_choose_a_custom_endpoint_on_an_unmatched_search(cx: &mut TestAppContext) {
    let (view, mut window) = desktop(cx);
    view.update(&mut window, |s, cx| {
        s.start_onboarding(Onboarding::Welcome, cx);
        s.guide_step(Step::Providers, cx);
    });
    let click = |window: &mut VisualTestContext, selector| {
        window.update(|w, cx| w.simulate_next_frame(cx));
        let bounds = window.debug_bounds(selector).unwrap();
        window.simulate_click(bounds.center(), Default::default());
    };
    window.simulate_input("智谱");
    click(&mut window, "plan-connections");
    window.simulate_keystrokes("enter");
    view.read_with(&window, |d, cx| {
        let g = d.guide.as_ref().unwrap();
        assert!(g.step == Step::Setup);
        assert_eq!(g.form.provider.read(cx).text, "zhipu-coding");
    });
    window.simulate_keystrokes("escape secondary-a");
    window.simulate_input("unknown-vendor-123");
    window.simulate_keystrokes("enter");
    view.read_with(&window, |d, _| {
        let g = d.guide.as_ref().unwrap();
        assert!(g.step == Step::Providers);
        assert_eq!(g.picker.billing, Some(oven_models::Billing::CodingPlan));
    });
    click(&mut window, "clear-provider-filters");
    window.update(|w, cx| {
        view.read_with(cx, |d, cx| {
            let picker = &d.guide.as_ref().unwrap().picker;
            assert!(!picker.filtered(cx) && picker.query.read(cx).focus.is_focused(w));
        });
    });
    window.simulate_input("unknown-vendor-123");
    window.simulate_keystrokes("down enter");
    view.read_with(&window, |d, _| {
        let g = d.guide.as_ref().unwrap();
        assert!(g.step == Step::Setup && g.form.preset.is_none());
    });
}
