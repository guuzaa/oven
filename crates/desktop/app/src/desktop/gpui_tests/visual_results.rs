use super::{Block, BlockKind, TestAppContext, Ui, fixture, px, runtime};
use crate::desktop::{
    Tool,
    commands::ThemeChoice,
    workbench::{DocumentAction, Report},
};
use crate::model::Projection;
use oven_app::{AppPhase, HistoryEntry, TurnId};
use oven_llm::{ContentBlock, Message};
use runtime::preferences::Appearance;
use std::{path::Path, sync::Arc};

fn click(ui: &mut Ui, selector: &'static str) {
    let pos = ui
        .cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"))
        .center();
    ui.cx.simulate_click(pos, Default::default());
    ui.cx.run_until_parked();
}

#[gpui::test]
fn table_gallery_loads_only_the_selected_image_and_wraps_within_a_row(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let root = tempfile::tempdir().unwrap();
    let light = oven_app::images::from_rgba(32, 18, vec![255; 32 * 18 * 4]).unwrap();
    let dark = oven_app::images::from_rgba(48, 36, vec![80; 48 * 36 * 4]).unwrap();
    std::fs::write(root.path().join("light 1.png"), light.read().unwrap()).unwrap();
    ui.session(|session, _, cx| {
        session.root = root.path().into();
        let mut frame = session.frame.clone();
        frame.live = vec![Arc::new(Block::new(BlockKind::Assistant,
            "|场景|浅色|深色|\n|---|---|---|\n|Toast|![浅色](light%201.png)|![](dark.png)|\n|另一行|[查看](absent.png)|说明|"))];
        session.update(frame, cx);
    });
    for appearance in [Appearance::Light, Appearance::Dark] {
        ui.cx.dispatch_action(ThemeChoice(appearance));
        for size in [crate::minimum_size(), gpui::size(px(1080.), px(760.))] {
            ui.cx.simulate_resize(size);
            ui.cx.run_until_parked();
            let a = ui.cx.debug_bounds("row-image-0-0-4").unwrap();
            let b = ui.cx.debug_bounds("row-image-0-0-5").unwrap();
            assert_eq!(a.top(), b.top());
            assert!(a.right() < b.left());
            assert!(ui.cx.debug_bounds("row-image-0-0-7").unwrap().top() > b.bottom());
            assert!(ui.cx.debug_bounds("answer-image-0-4").is_none());
        }
    }
    click(&mut ui, "row-image-0-0-4");
    ui.step(|d, _, _| assert_eq!(d.preview.as_ref().and_then(|p| p.current()), Some(&light)));
    // The second file did not exist when the first preview opened.
    std::fs::write(root.path().join("dark.png"), dark.read().unwrap()).unwrap();
    ui.cx.simulate_keystrokes("right");
    ui.cx.run_until_parked();
    ui.step(|d, _, _| assert_eq!(d.preview.as_ref().and_then(|p| p.current()), Some(&dark)));
    click(&mut ui, "next-image");
    ui.step(|d, _, _| assert_eq!(d.preview.as_ref().and_then(|p| p.current()), Some(&light)));
    click(&mut ui, "previous-image");
    ui.step(|d, _, _| assert_eq!(d.preview.as_ref().and_then(|p| p.current()), Some(&dark)));
    ui.cx.simulate_keystrokes("escape");
    click(&mut ui, "row-image-0-0-5");
    ui.step(|d, _, _| assert_eq!(d.preview.as_ref().and_then(|p| p.current()), Some(&dark)));
    ui.cx.simulate_keystrokes("left");
    ui.cx.run_until_parked();
    ui.step(|d, _, _| assert_eq!(d.preview.as_ref().and_then(|p| p.current()), Some(&light)));
    ui.cx.simulate_keystrokes("escape");
    click(&mut ui, "row-image-0-0-7");
    assert!(ui.cx.debug_bounds("next-image").is_none());
    std::fs::write(root.path().join("absent.png"), dark.read().unwrap()).unwrap();
    click(&mut ui, "load-row-image");
    ui.step(|d, _, _| assert_eq!(d.preview.as_ref().and_then(|p| p.current()), Some(&dark)));
    click(&mut ui, "close-image-preview");
    ui.step(|d, _, _| assert!(d.preview.is_none()));
}

#[gpui::test]
fn table_gallery_preserves_mixed_text_and_does_not_fetch_remote_neighbors(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("local.png"),
        include_bytes!("../../../tests/scenarios/button.png"),
    )
    .unwrap();
    ui.session(|session, _, cx| {
        session.root = root.path().into();
        let mut frame = session.frame.clone();
        frame.levels.permissions.settings.profile = oven_app::PermissionProfile::Legacy;
        frame.live = vec![Arc::new(Block::new(BlockKind::Assistant,
            "|场景|图片|\n|---|---|\n|按钮|前 **文** ![本地](local.png) ![网络](https://example.invalid/a.png) 后文|"))];
        session.update(frame, cx);
    });
    ui.cx.run_until_parked();
    assert!(ui.cx.debug_bounds("text-0-0-3").is_some());
    click(&mut ui, "row-image-0-0-3");
    assert!(ui.cx.debug_bounds("image-preview-content").is_some());
    ui.cx.simulate_keystrokes("right");
    assert!(ui.cx.debug_bounds("load-row-image").is_some());
    assert!(ui.cx.debug_bounds("image-preview-content").is_none());
    ui.cx.simulate_keystrokes("escape");
    ui.session(|session, _, cx| {
        let mut frame = session.frame.clone();
        frame.levels.permissions.settings.profile = oven_app::PermissionProfile::ReadOnly;
        session.update(frame, cx);
    });
    click(&mut ui, "row-image-0-0-3");
    ui.cx.simulate_keystrokes("right");
    ui.cx.run_until_parked();
    assert!(ui.cx.debug_bounds("row-image-blocked").is_some());
    assert!(ui.cx.debug_bounds("load-row-image").is_none());
    ui.cx.simulate_keystrokes("left escape");
    ui.cx.run_until_parked();
    ui.step(|d, _, _| assert!(d.preview.is_none()));
}

#[gpui::test]
fn tool_images_and_a_table_share_the_same_session_assets(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let a = oven_app::images::from_rgba(4, 3, vec![255; 48]).unwrap();
    let b = oven_app::images::from_rgba(5, 3, vec![100; 60]).unwrap();
    let mut state = fixture::state();
    state.history = [
        Message::user_text("compare"),
        Message::assistant(vec![ContentBlock::tool_use(
            "x",
            "chart",
            serde_json::json!({}),
        )]),
        Message::tool_result_with_images("x", "ready", false, vec![a.clone(), b.clone()]),
        Message::assistant(vec![ContentBlock::text(format!(
            "|A|B|\n|---|---|\n|![a](asset:{})|![b](asset:{})|",
            a.id, b.id
        ))]),
    ]
    .map(|message| HistoryEntry {
        message: Arc::new(message),
        timestamp: 1,
        model: None,
        thinking_ms: None,
    })
    .into();
    ui.session(|s, _, cx| s.update(Projection::new(state, None).snapshot(), cx));
    ui.cx.run_until_parked();
    click(&mut ui, "tool-images-1");
    ui.step(|d, _, _| assert_eq!(d.preview.as_ref().and_then(|p| p.current()), Some(&a)));
    ui.cx.simulate_keystrokes("right");
    ui.step(|d, _, _| assert_eq!(d.preview.as_ref().and_then(|p| p.current()), Some(&b)));
    ui.cx.simulate_keystrokes("escape");
    click(&mut ui, "row-image-2-0-3");
    ui.step(|d, _, _| assert_eq!(d.preview.as_ref().and_then(|p| p.current()), Some(&b)));
    ui.cx.simulate_keystrokes("right");
    ui.cx.run_until_parked();
    ui.step(|d, _, _| assert_eq!(d.preview.as_ref().and_then(|p| p.current()), Some(&a)));
}

const FILE: &str = "report a.HTML";

#[gpui::test]
fn row_preview_waits_for_the_tools_committed_attachment(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let image = oven_app::images::from_rgba(3, 2, vec![90; 24]).unwrap();
    let reference = format!("![chart](asset:{})", image.id);
    let table = format!("| Chart |\n| --- |\n| {reference} |");
    ui.session(|s, _, cx| {
        let mut frame = s.frame.clone();
        frame.levels.phase = AppPhase::Running {
            turn_id: TurnId::next(),
        };
        frame.live = vec![
            Arc::new(Block::new(BlockKind::Tool("chart".into()), &reference)),
            Arc::new(Block {
                running: true,
                ..Block::new(BlockKind::Assistant, &table)
            }),
        ];
        s.update(frame, cx);
    });
    ui.cx.run_until_parked();
    click(&mut ui, "row-image-1-0-1");
    let retry_before_commit = ui.cx.debug_bounds("load-row-image").is_some();
    ui.session(|s, _, cx| {
        let mut frame = s.frame.clone();
        frame.levels.phase = AppPhase::Idle;
        let tool = Arc::make_mut(&mut frame.live[0]);
        tool.images.push(image.clone());
        Arc::make_mut(&mut frame.live[1]).running = false;
        Arc::make_mut(&mut frame.history).blocks = std::mem::take(&mut frame.live);
        s.update(frame, cx);
    });
    ui.cx.run_until_parked();
    ui.step(|d, _, _| assert_eq!(d.preview.as_ref().and_then(|p| p.current()), Some(&image)));
    assert!(!retry_before_commit);
}

fn report_message(ui: &mut Ui, root: &Path, running: bool) {
    ui.session(|s,_,cx| {
        cx.set_reduce_motion(true);
        s.root = root.to_owned();
        let mut frame = s.frame.clone();
        let mut row = Block::new(BlockKind::Assistant,
            "[详情](report%20a.HTML) · [同一文件](report%20a.HTML) · [数据](data.csv) · [网页](https://example.invalid/x.html)");
        row.running = running;
        frame.live = vec![Arc::new(row)];
        s.update(frame,cx);
    });
    ui.cx.run_until_parked();
}

#[gpui::test]
fn report_is_opt_in_refreshes_on_click_and_preserves_source_edits(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    std::fs::write(&path, "<main>First</main>").unwrap();
    report_message(&mut ui, dir.path(), true);
    assert!(ui.cx.debug_bounds("report-preview-0-0-0").is_none());
    report_message(&mut ui, dir.path(), false);
    assert!(ui.cx.debug_bounds("report-preview-0-0-1").is_none());
    ui.session(|s, _, _| assert!(s.dock.report.is_none() && s.dock.docs.is_empty()));
    click(&mut ui, "report-source-0-0-0");
    ui.session(|s, _, _| {
        assert!(s.dock.report.is_none());
        assert_eq!(
            s.dock.docs[Path::new(FILE)].original.as_deref(),
            Some("<main>First</main>")
        );
    });
    std::fs::write(&path, "<details>changed</details>").unwrap();
    click(&mut ui, "report-preview");
    ui.session(|s, _, _| {
        assert!(matches!(s.dock.report, Some(Report::TestPage)));
        assert_eq!(
            s.dock.docs[Path::new(FILE)].original.as_deref(),
            Some("<details>changed</details>")
        );
        assert_eq!(s.dock.tabs.len(), 1);
    });
    assert!(ui.cx.debug_bounds("report-panel").is_some());
    ui.cx.simulate_keystrokes("escape");
    ui.session(|s, _, _| assert!(!s.dock.open && s.dock.report.is_none()));
    click(&mut ui, "report-preview-0-0-0");
    click(&mut ui, "report-source");
    ui.cx.simulate_keystrokes("secondary-a x");
    click(&mut ui, "report-preview");
    ui.session(|s, _, cx| {
        assert!(s.dock.report.is_none());
        let doc = &s.dock.docs[Path::new(FILE)];
        assert!(doc.dirty(cx));
        assert_eq!(doc.field.read(cx).text, "x");
    });
}

#[gpui::test]
fn report_does_not_cover_an_undo_applied_during_the_initial_read(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(FILE), "<p>after</p>").unwrap();
    report_message(&mut ui, dir.path(), false);
    ui.step(|s, w, cx| {
        let edits = vec![("before".into(), "after".into())].into();
        s.open_result(FILE.into(), DocumentAction::Undo(vec![edits], None), w, cx);
        s.preview_report(FILE.into(), w, cx);
    });
    ui.cx.run_until_parked();
    ui.session(|s, _, cx| {
        let doc = &s.dock.docs[Path::new(FILE)];
        assert!(doc.dirty(cx));
        assert_eq!(doc.field.read(cx).text, "<p>before</p>");
        assert!(s.dock.report.is_none());
    });
}

#[gpui::test]
fn report_rejects_untrusted_or_missing_files_and_cannot_outlive_its_tab(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    report_message(&mut ui, dir.path(), false);
    click(&mut ui, "report-preview-0-0-0");
    assert!(ui.cx.debug_bounds("retry-file").is_some());
    let preview = |ui: &mut Ui| {
        ui.step(|s, w, cx| s.preview_report(FILE.into(), w, cx));
        ui.cx.run_until_parked();
    };
    for data in [vec![255], vec![b' '; crate::runtime::files::TEXT_LIMIT + 1]] {
        std::fs::write(&path, data).unwrap();
        preview(&mut ui);
        assert!(ui.cx.debug_bounds("retry-file").is_some());
    }
    std::fs::write(&path, "<script>bad()</script>").unwrap();
    preview(&mut ui);
    assert!(ui.cx.debug_bounds("report-error").is_some());
    click(&mut ui, "report-source");
    ui.session(|s, _, cx| {
        assert_eq!(
            s.dock.docs[Path::new(FILE)].field.read(cx).text,
            "<script>bad()</script>"
        )
    });
    std::fs::write(&path, "<p>ready</p>").unwrap();
    ui.step(|s, w, cx| {
        s.preview_report(FILE.into(), w, cx);
        s.select_tool(Some(Tool::Tasks), w, cx);
    });
    ui.cx.run_until_parked();
    ui.session(|s, _, _| assert!(s.dock.report.is_none() && s.dock.active == Some(Tool::Tasks)));
    preview(&mut ui);
    let previous = ui.step(|d, _, cx| {
        let id = d.active.unwrap();
        assert!(matches!(
            d.sessions[&id].dock.report,
            Some(Report::TestPage)
        ));
        d.set_active(None, cx);
        fixture::add_session(d, cx);
        id
    });
    ui.cx.run_until_parked();
    ui.step(|d, _, _| assert!(d.sessions[&previous].dock.report.is_none()));
}

#[cfg(unix)]
#[gpui::test]
fn report_never_follows_a_workspace_symlink(cx: &mut TestAppContext) {
    let mut ui = Ui::new(cx);
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join(FILE);
    std::fs::write(&target, "<p>outside</p>").unwrap();
    std::os::unix::fs::symlink(target, dir.path().join(FILE)).unwrap();
    report_message(&mut ui, dir.path(), false);
    click(&mut ui, "report-preview-0-0-0");
    ui.session(|s, _, _| {
        assert!(s.dock.report.is_none());
        let doc = &s.dock.docs[Path::new(FILE)];
        assert!(doc.error.is_some() && doc.original.is_none());
    });
}

#[gpui::test]
fn table_gallery_continuation_skips_repeated_headers_and_keeps_same_cell_order(
    cx: &mut TestAppContext,
) {
    let mut ui = Ui::new(cx);
    let dir = tempfile::tempdir().unwrap();
    let images =
        [8, 16, 32].map(|value| oven_app::images::from_rgba(2, 2, vec![value; 16]).unwrap());
    for (i, image) in images.iter().enumerate() {
        std::fs::write(dir.path().join(format!("{i}.png")), image.read().unwrap()).unwrap();
    }
    let mut table = String::from("| ![header](never.png) | Compare |\n|:---:|---:|\n");
    table.push_str(
        &"| ![previous row](absent-left.png) | ![previous row](absent-right.png) |\n".repeat(16),
    );
    let offset = table.len();
    table.push_str("| ![a](0.png) ![b](1.png) | ![c](2.png) |");
    ui.session(|s, _, cx| {
        s.root = dir.path().to_owned();
        let mut frame = s.frame.clone();
        frame.live = vec![Arc::new(Block::new(BlockKind::Assistant, table))];
        s.update(frame, cx);
        assert!(s.activity.len() >= 3);
        s.list.scroll_to(gpui::ListOffset {
            item_ix: s.activity.len() - 1,
            offset_in_item: px(0.),
        });
    });
    ui.cx.run_until_parked();
    let selector =
        |column: usize| -> &'static str { format!("row-image-0-{offset}-{column}").leak() };
    assert!(ui.cx.debug_bounds(selector(0)).is_none());
    click(&mut ui, selector(3));
    for (key, expected) in [
        ("", 2),
        ("right", 0),
        ("right", 1),
        ("left left", 2),
        ("left", 1),
    ] {
        if !key.is_empty() {
            ui.cx.simulate_keystrokes(key);
            ui.cx.run_until_parked();
        }
        ui.step(|d, _, _| {
            assert_eq!(
                d.preview.as_ref().and_then(|p| p.current()),
                Some(&images[expected])
            )
        });
    }
    ui.cx.simulate_keystrokes("escape");
    click(&mut ui, selector(2));
    ui.step(|d, _, _| {
        assert_eq!(
            d.preview.as_ref().and_then(|p| p.current()),
            Some(&images[0])
        )
    });
}
