use super::{Arc, Block, BlockKind, Key, Locale, TestAppContext, Ui, fixture, px};

#[gpui::test]
fn a_failed_step_keeps_its_accessible_status_after_retry_or_final_error(cx: &mut TestAppContext) {
    for recovered in [true, false] {
        let mut ui = Ui::with_size(cx, gpui::size(px(1080.), px(820.)));
        ui.cx.simulate_accessibility_activation();
        ui.update_frame(|frame| {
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
                rows.push(Block::assistant("Recovered"));
            } else {
                frame.error = Some(Arc::new("Final request failed".to_owned().into()));
            }
            Arc::make_mut(&mut frame.history).blocks = rows;
        });
        assert!(ui.visible("process-title-Worked for 2.1s"));
        let toggle = ui.bounds("process-toggle");
        ui.cx.simulate_click(toggle.center(), Default::default());
        let tree = fixture::a11y_tree(&mut ui.cx);
        let labels = fixture::a11y_labels(&tree);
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
        assert_eq!(ui.visible("dismiss-error"), !recovered);
        assert_eq!(ui.visible("text-3-0-0"), recovered);
        ui.cx.simulate_click(toggle.center(), Default::default());
        ui.advance_frame(200);
        assert!(ui.visible("branch-right"));
        assert_eq!(ui.visible("dismiss-error"), !recovered);
    }
}
