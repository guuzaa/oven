use super::{Arc, Block, BlockKind, Key, Locale, TestAppContext, Ui, px};
use serde_json::Value;

#[gpui::test]
fn a_failed_step_keeps_its_accessible_status_after_retry_or_final_error(cx: &mut TestAppContext) {
    for recovered in [true, false] {
        let mut ui = Ui::new(cx);
        ui.cx.simulate_resize(gpui::size(px(1080.), px(820.)));
        ui.cx.simulate_accessibility_activation();
        ui.session(|s, _, cx| {
            let mut frame = s.frame.clone();
            let mut user = Block::new(BlockKind::User, "Read the project");
            user.timestamp_ms = Some(1000);
            let mut first = Block::new(BlockKind::Tool("first read".into()), "file missing");
            first.failed = true;
            first.timestamp_ms = Some(1100);
            let mut retry = Block::new(BlockKind::Tool("retry read".into()), "second result");
            retry.failed = !recovered;
            retry.timestamp_ms = Some(3100);
            let mut rows = vec![Arc::new(user), Arc::new(first), Arc::new(retry)];
            if recovered {
                rows.push(Arc::new(Block::new(BlockKind::Assistant, "Recovered")));
            } else {
                frame.error = Some(Arc::new("Final request failed".to_owned().into()));
            }
            Arc::make_mut(&mut frame.history).blocks = rows;
            s.update(frame, cx);
        });
        assert!(
            ui.cx
                .debug_bounds("process-title-Worked for 2.1s")
                .is_some()
        );
        let toggle = ui.cx.debug_bounds("process-toggle").unwrap();
        ui.cx.simulate_click(toggle.center(), Default::default());
        let tree: Value = ui.cx.update(|w, cx| {
            w.simulate_next_frame(cx);
            serde_json::from_str(&w.debug_a11y_tree_json().unwrap()).unwrap()
        });
        let labels = tree["nodes"]
            .as_object()
            .unwrap()
            .values()
            .filter_map(|node| node["aria"]["label"].as_str())
            .collect::<Vec<_>>();
        let failed = Locale::En.get(Key::Failed);
        assert!(
            labels.contains(&format!("{failed} · first read").as_str()),
            "{labels:?}"
        );
        let retry = if recovered {
            "retry read".to_owned()
        } else {
            format!("{failed} · retry read")
        };
        assert!(labels.contains(&retry.as_str()), "{labels:?}");
        assert_eq!(ui.cx.debug_bounds("dismiss-error").is_some(), !recovered);
        assert_eq!(ui.cx.debug_bounds("text-3-0-0").is_some(), recovered);
        ui.cx.simulate_click(toggle.center(), Default::default());
        ui.advance_frame(200);
        assert!(ui.cx.debug_bounds("branch-right").is_some());
        assert_eq!(ui.cx.debug_bounds("dismiss-error").is_some(), !recovered);
    }
}
