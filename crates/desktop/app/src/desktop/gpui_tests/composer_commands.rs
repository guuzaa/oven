use super::{Arc, Command, Locale, Section, TestAppContext, Ui, key, px};
use crate::desktop::Tool;
use crate::runtime::preferences::{Appearance, General};
use gpui::size;
use oven_app::{AppPhase, Input, PluginProgress, TurnId, WatchEvent, WatchInfo};
use tokio::sync::mpsc;

fn click(ui: &mut Ui, selector: &'static str) {
    let bounds = ui
        .cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    ui.cx.simulate_click(bounds.center(), Default::default());
}

fn set_draft(ui: &mut Ui, text: &str) {
    ui.session(|s, w, cx| {
        s.composer.draft.update(cx, |field, cx| {
            field.set(text.to_owned(), cx);
            field.focus.focus(w, cx);
        });
    });
    ui.advance_frame(16);
}

#[gpui::test]
fn command_picker_opens_native_destinations_without_sending_text(cx: &mut TestAppContext) {
    for command in ["model", "mode", "permissions", "trace", "agents", "plugins"] {
        let mut ui = Ui::new(cx);
        let (tx, mut rx) = mpsc::unbounded_channel();
        ui.session(|s, _, _| s.tx = tx);
        set_draft(&mut ui, &format!("/{command}"));
        assert!(ui.cx.debug_bounds("command-list").is_some(), "{command}");
        if command == "plugins" {
            click(&mut ui, "command-0");
        } else {
            ui.step(|d, w, cx| d.mention_key(&key("enter"), w, cx));
        }
        ui.step(|d, _, cx| {
            let s = &d.sessions[&d.active.unwrap()];
            assert_eq!(s.composer.draft.read(cx).text, "", "{command}");
            match command {
                "model" => assert!(s.model_menu),
                "mode" => assert!(s.mode_cursor.is_some()),
                "permissions" => assert!(s.permission_menu.is_some()),
                "trace" => assert!(s.dock.active == Some(Tool::Trace) && s.dock.open),
                "agents" => assert!(s.dock.active == Some(Tool::Subagents) && s.dock.open),
                "plugins" => {
                    assert!(d.preferences.open && d.preferences.section == Some(Section::Plugins))
                }
                _ => unreachable!(),
            }
        });
        assert!(rx.try_recv().is_err(), "{command}");
    }
}

#[gpui::test]
fn removing_a_command_keeps_the_goal_and_supports_undo(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let (tx, mut rx) = mpsc::unbounded_channel();
    ui.session(|s, _, _| {
        s.tx = tx;
        s.frame.bundled_commands = Arc::new(vec![("loop".into(), "Cycle".into())]);
    });
    set_draft(&mut ui, "/lo");
    click(&mut ui, "command-0");
    ui.session(|s, _, cx| assert_eq!(s.composer.draft.read(cx).text, "/loop "));
    ui.cx.simulate_input("修复退出提示");
    ui.advance_frame(16);
    click(&mut ui, "remove-command");
    ui.session(|s, w, cx| {
        assert_eq!(s.composer.draft.read(cx).text, "修复退出提示");
        s.composer
            .draft
            .update(cx, |f, cx| f.key(&key(super::UNDO), w, cx));
        assert_eq!(s.composer.draft.read(cx).text, "/loop 修复退出提示");
    });
    assert!(rx.try_recv().is_err());
}

#[gpui::test]
fn watches_and_workflow_progress_are_bounded_and_stop_preserves_the_draft(cx: &mut TestAppContext) {
    for window in [crate::minimum_size(), size(px(1080.), px(760.))] {
        for appearance in [Appearance::Light, Appearance::Dark] {
            let mut ui = Ui::new(cx);
            let (tx, mut rx) = mpsc::unbounded_channel();
            ui.step(|_, _, cx| cx.global_mut::<General>().appearance = appearance);
            ui.cx.simulate_resize(window);
            ui.session(|s, _, cx| {
                s.tx = tx;
                let mut frame = s.frame.clone();
                frame.levels.watches = Arc::new(vec![WatchInfo {
                    id: 42,
                    ready: true,
                    event: WatchEvent::Create,
                    deadline_ms: 5000,
                    path: Some("输出目录/".repeat(50) + "test.log"),
                }]);
                frame.plugin_status = Arc::new([("review".into(), "Review 3".into())].into());
                frame.plugin_progress = Arc::new(
                    [(
                        "review".into(),
                        PluginProgress {
                            current: 2,
                            total: 2,
                            detail: Some("checking ".repeat(14)),
                        },
                    )]
                    .into(),
                );
                s.update(frame, cx);
                assert!(!s.frame.can_detach());
                assert!(s.controls_unfinished_work());
            });
            set_draft(&mut ui, "unfinished draft");
            for lang in Locale::ALL {
                ui.step(|desktop, _, cx| {
                    desktop.lang = lang;
                    cx.set_global(lang);
                });
                ui.advance_frame(16);
                let stop = ui.cx.debug_bounds("watch-stop-42").unwrap();
                let meter = ui.cx.debug_bounds("workflow-meter-0").unwrap();
                assert!(ui.cx.debug_bounds("loop-active").is_none());
                let editor = ui.cx.debug_bounds("composer").unwrap();
                assert!(stop.top() >= px(0.) && stop.right() <= window.width);
                assert!(meter.size.width > px(0.) && meter.right() <= window.width);
                assert!(stop.bottom() <= meter.top() && meter.bottom() <= editor.top());
                assert!(editor.bottom() <= window.height);
            }
            click(&mut ui, "watch-stop-42");
            assert!(
                matches!(rx.try_recv(), Ok(Command::Submit { input: Input::Slash { name, args } }) if name == "watch" && args == "stop 42")
            );
            ui.session(|s, _, cx| {
                assert_eq!(s.composer.draft.read(cx).text, "unfinished draft");
                let mut frame = s.frame.clone();
                frame.plugin_status = Default::default();
                frame.plugin_progress = Default::default();
                frame.levels.watches = Default::default();
                s.update(frame, cx);
            });
            ui.advance_frame(16);
            assert!(ui.cx.debug_bounds("watch-stop-42").is_none());
            assert!(ui.cx.debug_bounds("workflow-meter-0").is_none());
        }
    }
}

#[gpui::test]
fn loop_stages_follow_the_current_round_and_reset_on_retry(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    set_draft(&mut ui, "unfinished draft");
    let turn_id = TurnId::next();
    let mut layout = None;
    for (status, cycle_id, current) in [
        ("Implement 1", "loop-round-1", 1),
        ("Review 1", "loop-round-1", 2),
        ("Implement 2", "loop-round-2", 1),
    ] {
        ui.session(|s, _, cx| {
            let mut frame = s.frame.clone();
            frame.levels.phase = AppPhase::Running { turn_id };
            frame.plugin_status = Arc::new([("loop".into(), status.into())].into());
            frame.plugin_progress = Arc::new(
                [(
                    "loop".into(),
                    PluginProgress {
                        current,
                        total: 2,
                        detail: None,
                    },
                )]
                .into(),
            );
            s.update(frame, cx);
        });
        for reduced in [false, true] {
            ui.step(|_, _, cx| cx.set_reduce_motion(reduced));
            ui.advance_frame(16);
            let row = ui.cx.debug_bounds("workflow-0").unwrap();
            let cycle = ui.cx.debug_bounds(cycle_id).unwrap();
            let implement = ui.cx.debug_bounds("loop-implement").unwrap();
            let review = ui.cx.debug_bounds("loop-review").unwrap();
            let active = ui.cx.debug_bounds("loop-active").unwrap();
            let editor = ui.cx.debug_bounds("composer").unwrap();
            assert_eq!(*layout.get_or_insert((row, editor)), (row, editor));
            assert!(ui.cx.debug_bounds("workflow-meter-0").is_none());
            assert!(cycle.right() <= implement.left() && implement.right() < review.left());
            assert!(review.is_contained_within(&row) && row.bottom() <= editor.top());
            if current == 1 {
                assert!(active.is_contained_within(&implement));
                assert!(
                    ui.cx
                        .debug_bounds("loop-pending")
                        .unwrap()
                        .is_contained_within(&review)
                );
                assert!(ui.cx.debug_bounds("loop-done").is_none());
            } else {
                assert!(active.is_contained_within(&review));
                assert!(
                    ui.cx
                        .debug_bounds("loop-done")
                        .unwrap()
                        .is_contained_within(&implement)
                );
                assert!(ui.cx.debug_bounds("loop-pending").is_none());
            }
            ui.advance_frame(800);
            assert_eq!(ui.cx.debug_bounds("loop-active"), Some(active));
            assert_eq!(ui.cx.debug_bounds("composer"), Some(editor));
        }
    }
    ui.session(|s, _, cx| {
        let mut frame = s.frame.clone();
        frame.levels.phase = AppPhase::Idle;
        frame.plugin_status = Default::default();
        frame.plugin_progress = Default::default();
        s.update(frame, cx);
        assert_eq!(s.composer.draft.read(cx).text, "unfinished draft");
    });
    ui.advance_frame(16);
    assert!(ui.cx.debug_bounds("workflow-0").is_none());
}
